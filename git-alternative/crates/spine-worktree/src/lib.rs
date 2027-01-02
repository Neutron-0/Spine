//! # spine-worktree
//!
//! Working tree traversal, ignore rules evaluation, stat-cache diffing,
//! and staging mechanics for Spine repositories.

pub mod multi;
pub mod stash;

pub use multi::{
    add_worktree, get_checked_out_branches, list_worktrees, prune_worktrees, remove_worktree,
    resolve_worktree_context, WorktreeInfo, WorktreeMetadata,
};
pub use stash::{
    stash_apply, stash_clear, stash_drop, stash_pop, stash_push, StashEntry, StashList,
};

use rayon::prelude::*;
use spine_core::{FileMode, ObjectId, ObjectType, TreeEntry};
use spine_format::deserialize_tree;
use spine_index::{Index, IndexEntry, StageStatus};
use spine_object_store::{ObjectStore, ObjectStoreError};
use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum WorktreeError {
    #[error("Unsafe path traversal detected: {0}")]
    UnsafePath(String),
    #[error("File not found in worktree: {0}")]
    FileNotFound(String),
    #[error("Cannot add directory itself without files: {0}")]
    EmptyDirectory(String),
    #[error("Your local changes to the following files would be overwritten by switch:\n  {0}")]
    LocalChangesWouldBeOverwritten(String),
    #[error("The following untracked working tree files would be overwritten by switch:\n  {0}")]
    UntrackedWouldBeOverwritten(String),
    #[error("Object store error: {0}")]
    ObjectStore(#[from] ObjectStoreError),
    #[error("Index error: {0}")]
    Index(#[from] spine_index::IndexError),
    #[error("Format error: {0}")]
    Format(#[from] spine_format::FormatError),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Normalizes a path to a safe, relative UTF-8 string with forward slashes (`/`).
pub fn normalize_rel_path<P: AsRef<Path>>(path: P) -> Result<String, WorktreeError> {
    let p = path.as_ref();
    let mut parts = Vec::new();

    for comp in p.components() {
        match comp {
            Component::Normal(os_str) => {
                let s = os_str
                    .to_str()
                    .ok_or_else(|| WorktreeError::UnsafePath("Non-UTF8 path component".into()))?;
                if s.contains(':') || s.contains('\\') {
                    return Err(WorktreeError::UnsafePath(format!(
                        "Invalid characters in: {}",
                        s
                    )));
                }
                parts.push(s);
            }
            Component::CurDir => continue,
            Component::ParentDir => {
                return Err(WorktreeError::UnsafePath(
                    "Path traversal (..) not permitted".into(),
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(WorktreeError::UnsafePath(
                    "Absolute paths not permitted".into(),
                ));
            }
        }
    }

    if parts.is_empty() {
        return Ok(String::new());
    }

    Ok(parts.join("/"))
}

/// Simple pattern matcher for `.spineignore`
#[derive(Debug, Default, Clone)]
pub struct IgnoreRules {
    patterns: Vec<String>,
}

impl IgnoreRules {
    pub fn load_from_dir<P: AsRef<Path>>(root: P) -> Self {
        let mut rules = Self::default();
        // Mandatory internal ignores
        rules.patterns.push(".spine".into());
        rules.patterns.push(".spine/".into());
        rules.patterns.push(".git".into());
        rules.patterns.push(".git/".into());

        let ignore_file = root.as_ref().join(".spineignore");
        if ignore_file.exists() {
            if let Ok(content) = fs::read_to_string(ignore_file) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('#') {
                        rules.patterns.push(trimmed.replace('\\', "/"));
                    }
                }
            }
        }

        rules
    }

    pub fn is_ignored(&self, rel_path: &str) -> bool {
        for pattern in &self.patterns {
            if pattern.ends_with('/') {
                let prefix = pattern.trim_end_matches('/');
                if rel_path == prefix
                    || (rel_path.starts_with(prefix)
                        && rel_path.as_bytes().get(prefix.len()) == Some(&b'/'))
                {
                    return true;
                }
            } else if let Some(suffix) = pattern.strip_prefix('*') {
                if rel_path.ends_with(suffix) {
                    return true;
                }
            } else if rel_path == pattern
                || (rel_path.starts_with(pattern)
                    && rel_path.as_bytes().get(pattern.len()) == Some(&b'/'))
            {
                return true;
            }
        }
        false
    }
}

/// Worktree status summary.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub staged_new: Vec<String>,
    pub staged_modified: Vec<String>,
    pub staged_deleted: Vec<String>,
    pub unstaged_modified: Vec<String>,
    pub unstaged_deleted: Vec<String>,
    pub untracked: Vec<String>,
}

impl StatusReport {
    pub fn is_clean(&self) -> bool {
        self.staged_new.is_empty()
            && self.staged_modified.is_empty()
            && self.staged_deleted.is_empty()
            && self.unstaged_modified.is_empty()
            && self.unstaged_deleted.is_empty()
            && self.untracked.is_empty()
    }
}

/// Extracts file mode, size, and timestamp from filesystem metadata.
pub fn metadata_to_stat(meta: &Metadata) -> (FileMode, u64, i64, u32) {
    let size = meta.len();
    let mode = if meta.file_type().is_symlink() {
        FileMode::Symlink
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = meta.permissions().mode();
            if perms & 0o111 != 0 {
                FileMode::Executable
            } else {
                FileMode::Regular
            }
        }
        #[cfg(not(unix))]
        {
            FileMode::Regular
        }
    };

    let (mtime_secs, mtime_nanos) = match meta.modified() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(dur) => (dur.as_secs() as i64, dur.subsec_nanos()),
            Err(e) => (
                -(e.duration().as_secs() as i64),
                e.duration().subsec_nanos(),
            ),
        },
        Err(_) => (0, 0),
    };

    (mode, size, mtime_secs, mtime_nanos)
}

/// Recursively scans working directory files, ignoring matching paths.
pub fn scan_worktree<P: AsRef<Path>>(
    root: P,
    ignore: &IgnoreRules,
) -> Result<BTreeMap<String, PathBuf>, WorktreeError> {
    let mut files = BTreeMap::new();
    let root_path = root.as_ref();
    scan_dir_recursive(root_path, root_path, ignore, &mut files)?;
    Ok(files)
}

fn scan_worktree_with_meta(
    root: &Path,
    ignore: &IgnoreRules,
) -> Result<BTreeMap<String, (PathBuf, Option<Metadata>)>, WorktreeError> {
    scan_worktree_from_with_meta(root, root, ignore)
}

fn scan_worktree_from_with_meta(
    root: &Path,
    current: &Path,
    ignore: &IgnoreRules,
) -> Result<BTreeMap<String, (PathBuf, Option<Metadata>)>, WorktreeError> {
    let mut files = BTreeMap::new();
    scan_dir_recursive_meta(root, current, ignore, &mut files)?;
    Ok(files)
}

fn scan_dir_recursive(
    base: &Path,
    current: &Path,
    ignore: &IgnoreRules,
    files: &mut BTreeMap<String, PathBuf>,
) -> Result<(), WorktreeError> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .map_err(|_| WorktreeError::UnsafePath("Failed to strip prefix".into()))?;
        let norm = normalize_rel_path(rel)?;

        if norm.is_empty() || ignore.is_ignored(&norm) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_dir_recursive(base, &path, ignore, files)?;
        } else if file_type.is_file() || file_type.is_symlink() {
            files.insert(norm, path);
        }
    }
    Ok(())
}

fn scan_dir_recursive_meta(
    base: &Path,
    current: &Path,
    ignore: &IgnoreRules,
    files: &mut BTreeMap<String, (PathBuf, Option<Metadata>)>,
) -> Result<(), WorktreeError> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .map_err(|_| WorktreeError::UnsafePath("Failed to strip prefix".into()))?;
        let norm = normalize_rel_path(rel)?;

        if norm.is_empty() || ignore.is_ignored(&norm) {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            scan_dir_recursive_meta(base, &path, ignore, files)?;
        } else if file_type.is_file() || file_type.is_symlink() {
            let meta = fs::symlink_metadata(&path).ok();
            files.insert(norm, (path, meta));
        }
    }
    Ok(())
}

/// Reads the blob payload for a working tree path. For symlinks the blob content
/// is the link target path itself, matching Git/Spine object semantics.
pub(crate) fn read_worktree_blob(path: &Path, meta: &Metadata) -> io::Result<Vec<u8>> {
    if meta.file_type().is_symlink() {
        let target = fs::read_link(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Ok(target.as_os_str().as_bytes().to_vec())
        }
        #[cfg(not(unix))]
        {
            Ok(target.to_string_lossy().into_owned().into_bytes())
        }
    } else {
        fs::read(path)
    }
}

pub(crate) fn disk_mode_matches(expected: FileMode, disk: FileMode) -> bool {
    if expected == disk {
        return true;
    }
    // Windows has no executable permission bit and may check symlinks out as
    // regular files, so only compare mode differences on Unix filesystems.
    #[cfg(not(unix))]
    {
        matches!(
            expected,
            FileMode::Regular | FileMode::Executable | FileMode::Symlink
        ) && matches!(
            disk,
            FileMode::Regular | FileMode::Executable | FileMode::Symlink
        )
    }
    #[cfg(unix)]
    {
        false
    }
}

/// Computes the mode to record when staging a disk file. On filesystems that
/// cannot represent executable bits or symlinks as such, preserve the tracked
/// mode so merely re-staging a checked-out file does not drop its mode.
pub(crate) fn effective_stage_mode(existing: Option<FileMode>, disk: FileMode) -> FileMode {
    #[cfg(not(unix))]
    {
        if disk == FileMode::Regular {
            if let Some(prev @ (FileMode::Regular | FileMode::Executable | FileMode::Symlink)) =
                existing
            {
                return prev;
            }
        }
    }
    let _ = existing;
    disk
}

/// Flatten a committed tree structure recursively into a mapping of path -> ObjectId
pub fn flatten_tree<S: ObjectStore>(
    store: &S,
    tree_id: &ObjectId,
    prefix: &str,
    out: &mut BTreeMap<String, (FileMode, ObjectId)>,
) -> Result<(), WorktreeError> {
    let (_type, payload) = store.read_object(tree_id)?;
    let entries = deserialize_tree(&payload)?;

    for entry in entries {
        normalize_rel_path(&entry.name)?;
        let full_path = if prefix.is_empty() {
            entry.name.clone()
        } else {
            format!("{}/{}", prefix, entry.name)
        };
        normalize_rel_path(&full_path)?;

        if entry.mode == FileMode::Directory {
            flatten_tree(store, &entry.object_id, &full_path, out)?;
        } else {
            out.insert(full_path, (entry.mode, entry.object_id));
        }
    }

    Ok(())
}

/// Stages a path into the index and writes the object blob into the object store.
pub fn stage_path<P: AsRef<Path>, S: ObjectStore>(
    root: P,
    target: P,
    index: &mut Index,
    store: &S,
    ignore: &IgnoreRules,
) -> Result<usize, WorktreeError> {
    let root_path = root.as_ref();
    let abs_target = if target.as_ref().is_absolute() {
        target.as_ref().to_path_buf()
    } else {
        root_path.join(target.as_ref())
    };

    let rel_target = abs_target
        .strip_prefix(root_path)
        .map_err(|_| WorktreeError::UnsafePath("Path not within repository root".into()))?;
    let norm_target = normalize_rel_path(rel_target)?;

    if fs::symlink_metadata(&abs_target).is_err() {
        // Check if it was deleted from working copy but present in index
        let dir_prefix = if norm_target.is_empty() {
            String::new()
        } else {
            format!("{}/", norm_target)
        };
        let paths_to_remove: Vec<String> = index
            .iter()
            .filter(|e| {
                e.path == norm_target || (!dir_prefix.is_empty() && e.path.starts_with(&dir_prefix))
            })
            .map(|e| e.path.clone())
            .collect();
        if paths_to_remove.is_empty() {
            return Err(WorktreeError::FileNotFound(norm_target));
        }
        let removed = paths_to_remove.len();
        for path in paths_to_remove {
            index.remove(&path);
        }
        return Ok(removed);
    }

    let meta = fs::symlink_metadata(&abs_target)?;
    let mut staged_count = 0;

    if meta.is_dir() {
        // Paths in `files` are relative to the repository root so ignore
        // rules match the same way regardless of the directory being staged.
        let files = scan_worktree_from_with_meta(root_path, &abs_target, ignore)?;
        let entries_to_stage: Vec<(String, PathBuf, Option<Metadata>, Option<IndexEntry>)> = files
            .into_iter()
            .map(|(norm, (full_file_path, cached_meta))| {
                let existing = index.get(&norm).cloned();
                (norm, full_file_path, cached_meta, existing)
            })
            .collect();

        let results: Vec<Result<IndexEntry, WorktreeError>> = entries_to_stage
            .into_par_iter()
            .map(|(norm, full_file_path, cached_meta, existing)| {
                let meta = match cached_meta {
                    Some(m) => m,
                    None => fs::symlink_metadata(&full_file_path)?,
                };
                let (disk_mode, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
                let mode = effective_stage_mode(existing.as_ref().map(|e| e.mode), disk_mode);

                if let Some(prev) = existing {
                    if prev.file_size == size
                        && prev.mtime_secs == mtime_secs
                        && prev.mtime_nanos == mtime_nanos
                        && prev.mode == mode
                        && prev.stage_status == StageStatus::Staged
                        && store.has_object(&prev.object_id)
                    {
                        return Ok(prev);
                    }
                }

                let contents = read_worktree_blob(&full_file_path, &meta)?;
                let object_id = store.write_object(ObjectType::Blob, &contents)?;

                Ok(IndexEntry {
                    path: norm,
                    mode,
                    file_size: size,
                    mtime_secs,
                    mtime_nanos,
                    inode: 0,
                    object_id,
                    stage_status: StageStatus::Staged,
                })
            })
            .collect();

        let mut present_paths = std::collections::BTreeSet::new();
        for res in results {
            let entry = res?;
            present_paths.insert(entry.path.clone());
            index.add_or_update(entry);
            staged_count += 1;
        }

        // Remove tracked entries under the staged directory that no longer
        // exist on disk (deleted files or files replaced by directories).
        // Existing but ignored tracked files are left untouched.
        let dir_prefix = if norm_target.is_empty() {
            String::new()
        } else {
            format!("{}/", norm_target)
        };
        let missing_paths: Vec<String> = index
            .iter()
            .filter(|e| {
                (norm_target.is_empty() || e.path == norm_target || e.path.starts_with(&dir_prefix))
                    && !present_paths.contains(&e.path)
            })
            .filter(|e| {
                let abs = root_path.join(&e.path);
                !fs::symlink_metadata(abs).is_ok_and(|m| !m.is_dir())
            })
            .map(|e| e.path.clone())
            .collect();
        for path in missing_paths {
            index.remove(&path);
            staged_count += 1;
        }
    } else {
        staged_count += stage_single_file(root_path, &abs_target, index, store)?;
    }

    Ok(staged_count)
}

fn stage_single_file<S: ObjectStore>(
    root: &Path,
    file_path: &Path,
    index: &mut Index,
    store: &S,
) -> Result<usize, WorktreeError> {
    let rel = file_path
        .strip_prefix(root)
        .map_err(|_| WorktreeError::UnsafePath("File outside repo root".into()))?;
    let norm = normalize_rel_path(rel)?;

    let meta = fs::symlink_metadata(file_path)?;
    let (disk_mode, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
    let mode = effective_stage_mode(index.get(&norm).map(|e| e.mode), disk_mode);

    if let Some(prev) = index.get(&norm) {
        if prev.file_size == size
            && prev.mtime_secs == mtime_secs
            && prev.mtime_nanos == mtime_nanos
            && prev.mode == mode
            && prev.stage_status == StageStatus::Staged
            && store.has_object(&prev.object_id)
        {
            return Ok(1);
        }
    }

    let contents = read_worktree_blob(file_path, &meta)?;

    let object_id = store.write_object(ObjectType::Blob, &contents)?;

    index.add_or_update(IndexEntry {
        path: norm,
        mode,
        file_size: size,
        mtime_secs,
        mtime_nanos,
        inode: 0,
        object_id,
        stage_status: StageStatus::Staged,
    });

    Ok(1)
}

/// Computes the complete repository status by comparing working directory, index, and HEAD commit tree.
pub fn compute_status<P: AsRef<Path>, S: ObjectStore>(
    root: P,
    index: &Index,
    store: &S,
    head_tree_id: Option<&ObjectId>,
    ignore: &IgnoreRules,
) -> Result<StatusReport, WorktreeError> {
    let mut report = StatusReport::default();
    let root_path = root.as_ref();

    let disk_files = scan_worktree_with_meta(root_path, ignore)?;

    let mut head_files = BTreeMap::new();
    if let Some(tree_id) = head_tree_id {
        flatten_tree(store, tree_id, "", &mut head_files)?;
    }

    // 1. Evaluate Staged Changes (Index vs HEAD tree)
    for entry in index.iter() {
        match head_files.get(&entry.path) {
            Some((head_mode, head_oid)) => {
                if head_oid != &entry.object_id || head_mode != &entry.mode {
                    report.staged_modified.push(entry.path.clone());
                }
            }
            None => {
                report.staged_new.push(entry.path.clone());
            }
        }
    }

    for head_path in head_files.keys() {
        if index.get(head_path).is_none() {
            report.staged_deleted.push(head_path.clone());
        }
    }

    // 2. Evaluate Unstaged Changes (Disk vs Index)
    for entry in index.iter() {
        match disk_files.get(&entry.path) {
            Some((disk_abs_path, cached_meta)) => {
                let meta_opt = cached_meta
                    .as_ref()
                    .cloned()
                    .or_else(|| fs::metadata(disk_abs_path).ok());
                if let Some(meta) = meta_opt {
                    let (disk_mode, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
                    // Fast stat check plus mode comparison so permission-only
                    // (chmod +x/-x) and symlink/type changes are detected.
                    if size != entry.file_size
                        || mtime_secs != entry.mtime_secs
                        || mtime_nanos != entry.mtime_nanos
                        || !disk_mode_matches(entry.mode, disk_mode)
                    {
                        // File modified on disk compared to indexed version
                        report.unstaged_modified.push(entry.path.clone());
                    }
                }
            }
            None => {
                // File tracked in index but missing from disk
                report.unstaged_deleted.push(entry.path.clone());
            }
        }
    }

    // 3. Evaluate Untracked Files (Disk vs Index)
    for disk_rel_path in disk_files.keys() {
        if index.get(disk_rel_path).is_none() {
            report.untracked.push(disk_rel_path.clone());
        }
    }

    report.staged_new.sort();
    report.staged_modified.sort();
    report.staged_deleted.sort();
    report.unstaged_modified.sort();
    report.unstaged_deleted.sort();
    report.untracked.sort();

    Ok(report)
}

/// Builds a hierarchical Merkle Tree structure from index entries and writes them to the ObjectStore.
/// Returns the root tree's `ObjectId`.
pub fn write_index_to_tree<S: ObjectStore>(
    index: &Index,
    store: &S,
) -> Result<ObjectId, WorktreeError> {
    let mut tree_map: BTreeMap<String, Vec<TreeEntry>> = BTreeMap::new();

    // Map files to their parent directories
    for entry in index.iter() {
        let parts: Vec<&str> = entry.path.split('/').collect();
        if parts.len() == 1 {
            tree_map.entry("".into()).or_default().push(TreeEntry {
                mode: entry.mode,
                name: parts[0].to_string(),
                object_id: entry.object_id,
            });
        } else {
            // Nested path: e.g. "src/sub/mod.rs"
            let dir_parts = &parts[..parts.len() - 1];
            let dir = dir_parts.join("/");
            let filename = parts[parts.len() - 1];

            tree_map.entry(dir).or_default().push(TreeEntry {
                mode: entry.mode,
                name: filename.to_string(),
                object_id: entry.object_id,
            });

            // Ensure intermediate directories exist in tree_map
            for i in 0..dir_parts.len() {
                let parent_dir = if i == 0 {
                    "".to_string()
                } else {
                    dir_parts[..i].join("/")
                };
                tree_map.entry(parent_dir).or_default();
            }
        }
    }

    // Bottom-up traversal: process directories sorted descending by path length
    // (guarantees all subdirectories are processed before their parents)
    let mut dirs: Vec<String> = tree_map.keys().cloned().collect();
    dirs.sort_by_key(|b| std::cmp::Reverse(b.len()));

    let mut children_by_parent: std::collections::HashMap<String, Vec<TreeEntry>> =
        std::collections::HashMap::new();
    let mut root_oid: Option<ObjectId> = None;

    for dir in dirs {
        let mut entries = tree_map.remove(&dir).unwrap_or_default();
        if let Some(sub_entries) = children_by_parent.remove(&dir) {
            entries.extend(sub_entries);
        }

        let serialized = spine_format::serialize_tree(&entries);
        let tree_oid = store.write_object(ObjectType::Tree, &serialized)?;

        if dir.is_empty() {
            root_oid = Some(tree_oid);
        } else {
            let (parent_path, child_name) = match dir.rfind('/') {
                Some(idx) => (dir[..idx].to_string(), dir[idx + 1..].to_string()),
                None => (String::new(), dir.clone()),
            };
            children_by_parent
                .entry(parent_path)
                .or_default()
                .push(TreeEntry {
                    mode: FileMode::Directory,
                    name: child_name,
                    object_id: tree_oid,
                });
        }
    }

    let root_oid = match root_oid {
        Some(oid) => oid,
        None => {
            let empty_serialized = spine_format::serialize_tree(&[]);
            store.write_object(ObjectType::Tree, &empty_serialized)?
        }
    };

    Ok(root_oid)
}

/// Preflight safety check before switching the working tree.
/// Verifies that no uncommitted changes (staged or unstaged) or untracked files
/// would be overwritten by the files that differ between the current tree and target tree.
pub fn check_switch_safety<P: AsRef<Path>, S: ObjectStore>(
    root: P,
    index: &Index,
    store: &S,
    current_tree_id: Option<&ObjectId>,
    target_tree_id: &ObjectId,
    ignore: &IgnoreRules,
) -> Result<(), WorktreeError> {
    let root_path = root.as_ref();
    let status = compute_status(root_path, index, store, current_tree_id, ignore)?;

    let mut current_files = BTreeMap::new();
    if let Some(cur_id) = current_tree_id {
        flatten_tree(store, cur_id, "", &mut current_files)?;
    }

    let mut target_files = BTreeMap::new();
    flatten_tree(store, target_tree_id, "", &mut target_files)?;

    // Collect all paths that differ between current tree and target tree
    let mut touched_by_switch = std::collections::BTreeSet::new();
    for (path, (mode, oid)) in &target_files {
        match current_files.get(path) {
            Some((c_mode, c_oid)) => {
                if mode != c_mode || oid != c_oid {
                    touched_by_switch.insert(path.clone());
                }
            }
            None => {
                touched_by_switch.insert(path.clone());
            }
        }
    }
    for path in current_files.keys() {
        if !target_files.contains_key(path) {
            touched_by_switch.insert(path.clone());
        }
    }

    // Check untracked files:
    // If an untracked file would be overwritten by a file introduced or changed by target tree
    for untracked in &status.untracked {
        if target_files.contains_key(untracked) {
            return Err(WorktreeError::UntrackedWouldBeOverwritten(
                untracked.clone(),
            ));
        }
    }

    // Check uncommitted changes:
    let mut dirty_paths = std::collections::BTreeSet::new();
    dirty_paths.extend(status.staged_new);
    dirty_paths.extend(status.staged_modified);
    dirty_paths.extend(status.staged_deleted);
    dirty_paths.extend(status.unstaged_modified);
    dirty_paths.extend(status.unstaged_deleted);

    for dirty in dirty_paths {
        if touched_by_switch.contains(&dirty) {
            return Err(WorktreeError::LocalChangesWouldBeOverwritten(dirty));
        }
    }

    Ok(())
}

/// Executes the working tree switch: updates disk files, cleans deleted files & empty directories,
/// and updates the staging index to match the target commit tree.
pub fn execute_switch<P: AsRef<Path>, S: ObjectStore>(
    root: P,
    index: &mut Index,
    store: &S,
    current_tree_id: Option<&ObjectId>,
    target_tree_id: &ObjectId,
) -> Result<(), WorktreeError> {
    let root_path = root.as_ref();

    let mut current_files = BTreeMap::new();
    if let Some(cur_id) = current_tree_id {
        flatten_tree(store, cur_id, "", &mut current_files)?;
    }

    let mut target_files = BTreeMap::new();
    flatten_tree(store, target_tree_id, "", &mut target_files)?;

    // 1. Remove files in current that are not in target
    for path in current_files.keys() {
        let safe_path = normalize_rel_path(path)?;
        if !target_files.contains_key(path) {
            let file_path = root_path.join(safe_path);
            // Use symlink_metadata so broken symlinks are still removed.
            if fs::symlink_metadata(&file_path).is_ok() {
                remove_worktree_entry(&file_path)?;
                let _ = remove_empty_parent_dirs(root_path, path);
            }
            index.remove(path);
        }
    }

    // 2. Add or update files from target (parallelized blob reads + writes for changed files)
    let mut to_write: Vec<(&String, &FileMode, &ObjectId)> = Vec::new();
    for (path, (mode, oid)) in &target_files {
        let safe_path = normalize_rel_path(path)?;
        let needs_update = match current_files.get(path) {
            Some((c_mode, c_oid)) => c_mode != mode || c_oid != oid,
            None => true,
        };
        let file_path = root_path.join(safe_path);
        if needs_update || fs::symlink_metadata(&file_path).is_err() {
            to_write.push((path, mode, oid));
        }
    }

    let written_entries: Vec<Result<IndexEntry, WorktreeError>> = to_write
        .into_par_iter()
        .map(|(path, mode, oid)| {
            let safe_path = normalize_rel_path(path)?;
            let file_path = root_path.join(safe_path);
            let (_, content) = store.read_object(oid)?;
            write_checked_out_file(&file_path, *mode, &content)?;
            let meta = fs::symlink_metadata(&file_path)?;
            let (_, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
            Ok(IndexEntry {
                path: path.clone(),
                mode: *mode,
                file_size: size,
                mtime_secs,
                mtime_nanos,
                inode: 0,
                object_id: *oid,
                stage_status: StageStatus::Clean,
            })
        })
        .collect();

    for res in written_entries {
        index.add_or_update(res?);
    }

    // Ensure any unchanged file not yet marked Clean in index is synced
    for (path, (mode, oid)) in &target_files {
        let already_clean = index.get(path).is_some_and(|e| {
            e.object_id == *oid && e.mode == *mode && e.stage_status == StageStatus::Clean
        });
        if !already_clean {
            let safe_path = normalize_rel_path(path)?;
            let file_path = root_path.join(safe_path);
            let meta = fs::symlink_metadata(&file_path)?;
            let (_, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
            index.add_or_update(IndexEntry {
                path: path.clone(),
                mode: *mode,
                file_size: size,
                mtime_secs,
                mtime_nanos,
                inode: 0,
                object_id: *oid,
                stage_status: StageStatus::Clean,
            });
        }
    }

    Ok(())
}

pub(crate) fn remove_worktree_entry(path: &Path) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(_) => fs::remove_dir(path),
            };
        }
    }
    fs::remove_file(path)
}

/// Writes a checked-out target file while preserving its committed mode:
/// executable bits on Unix and symlinks whose content is the link target on Unix.
/// On platforms that cannot represent symlinks/exec bits the content is written
/// as a regular file while the index retains the committed tree mode.
pub(crate) fn write_checked_out_file(
    path: &Path,
    mode: FileMode,
    content: &[u8],
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    // Never write through an existing symlink: remove it first so a switch
    // cannot modify targets outside the working tree.
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        remove_worktree_entry(path)?;
    }

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;

        if mode == FileMode::Symlink {
            if fs::symlink_metadata(path).is_ok() {
                remove_worktree_entry(path)?;
            }
            return std::os::unix::fs::symlink(OsStr::from_bytes(content), path);
        }

        fs::write(path, content)?;
        let perms = if mode == FileMode::Executable {
            0o755
        } else {
            0o644
        };
        fs::set_permissions(path, fs::Permissions::from_mode(perms))?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        let _ = mode;
        fs::write(path, content)
    }
}

fn remove_empty_parent_dirs(root: &Path, rel_file_path: &str) -> io::Result<()> {
    let mut current = root.join(rel_file_path);
    while let Some(parent) = current.parent() {
        if parent == root || !parent.starts_with(root) {
            break;
        }
        match fs::read_dir(parent) {
            Ok(mut read) => {
                if read.next().is_none() {
                    let _ = fs::remove_dir(parent);
                } else {
                    break;
                }
            }
            Err(_) => break,
        }
        current = parent.to_path_buf();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spine_core::{Commit, HashAlgorithm};
    use spine_format::serialize_commit;
    use spine_object_store::MemoryObjectStore;
    use tempfile::tempdir;

    #[test]
    fn test_stash_push_and_pop_lifecycle() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        // Create base commit with file.txt = "base"
        let b0 = store.write_object(ObjectType::Blob, b"base").unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "file.txt".into(),
                    object_id: b0,
                }]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Initial".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();

        // Working tree has file.txt on disk
        fs::write(root.join("file.txt"), "modified on disk").unwrap();
        index.add_or_update(IndexEntry {
            path: "file.txt".into(),
            mode: FileMode::Regular,
            file_size: 4,
            mtime_secs: 100,
            mtime_nanos: 0,
            inode: 0,
            object_id: b0,
            stage_status: StageStatus::Clean,
        });

        // Untracked file
        fs::write(root.join("untracked.txt"), "hello untracked").unwrap();

        // Stash push with untracked
        let stashed = stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&c0_id),
            "main",
            None,
            true,
            &ignore,
        )
        .unwrap();

        assert!(stashed.is_some());
        // Verify working tree is restored to clean base
        let content_after = fs::read_to_string(root.join("file.txt")).unwrap();
        assert_eq!(content_after, "base");
        assert!(!root.join("untracked.txt").exists());

        // Stash pop
        let popped = stash_pop(&root, &spine_dir, &mut index, &store, 0, false).unwrap();
        assert_eq!(popped.commit_id, stashed.unwrap().commit_id);

        let content_popped = fs::read_to_string(root.join("file.txt")).unwrap();
        assert_eq!(content_popped, "modified on disk");
        assert!(root.join("untracked.txt").exists());
        assert_eq!(
            fs::read_to_string(root.join("untracked.txt")).unwrap(),
            "hello untracked"
        );
    }

    #[test]
    fn test_multi_worktree_lifecycle_and_branch_locking() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);

        // Commit C0
        let b0 = store.write_object(ObjectType::Blob, b"primary").unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "hello.txt".into(),
                    object_id: b0,
                }]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Initial".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();
        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            c0_id.to_hex(),
        )
        .unwrap();

        // 1. Cannot add worktree with branch 'main' because it's checked out in primary
        let wt_path = tmp.path().join("linked_feature");
        let conflict = add_worktree(&spine_dir, &wt_path, Some("main"), &c0_id, &store);
        assert!(conflict.is_err());
        assert!(conflict
            .unwrap_err()
            .to_string()
            .contains("already checked out"));

        // 2. Add worktree with branch 'feature'
        let wt = add_worktree(&spine_dir, &wt_path, Some("feature"), &c0_id, &store).unwrap();
        assert_eq!(wt.branch, Some("feature".into()));
        assert!(wt_path.join(".spine").is_file());
        assert!(wt_path.join("hello.txt").is_file());

        // 3. Resolve context inside linked worktree
        let (wt_root, eff_spine, prim_spine, is_linked) =
            resolve_worktree_context(&wt_path).unwrap();
        assert!(is_linked);
        assert_eq!(wt_root, wt.path);
        assert_eq!(
            prim_spine,
            multi::normalize_canonical_path(spine_dir.canonicalize().unwrap())
        );
        assert!(eff_spine.ends_with(&wt.id));

        // 4. List worktrees shows 2 entries (primary + feature)
        let list = list_worktrees(&spine_dir).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].is_primary);
        assert!(!list[1].is_primary);

        // 5. Remove worktree
        remove_worktree(&spine_dir, &wt.id, false).unwrap();
        let list_after = list_worktrees(&spine_dir).unwrap();
        assert_eq!(list_after.len(), 1);
        assert!(!wt_path.exists());
    }

    #[test]
    fn test_tree_traversal_rejection() {
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let blob_oid = store.write_object(ObjectType::Blob, b"malicious").unwrap();

        // Craft a tree with a path traversal entry "../escape.txt"
        let entry = spine_core::TreeEntry {
            mode: FileMode::Regular,
            name: "../escape.txt".to_string(),
            object_id: blob_oid,
        };
        let tree_bytes = spine_format::serialize_tree(&[entry]);
        let tree_oid = store.write_object(ObjectType::Tree, &tree_bytes).unwrap();

        let mut out = BTreeMap::new();
        let res = flatten_tree(&store, &tree_oid, "", &mut out);
        assert!(matches!(res, Err(WorktreeError::Format(_))));
        assert!(out.is_empty());
    }

    #[test]
    fn test_stash_apply_delta_preserves_unrelated_dirty_and_applies_deletes() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        // Base commit has keep.txt and drop.txt
        let b_keep = store.write_object(ObjectType::Blob, b"keep-v1").unwrap();
        let b_drop = store.write_object(ObjectType::Blob, b"drop-v1").unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "drop.txt".into(),
                        object_id: b_drop,
                    },
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "keep.txt".into(),
                        object_id: b_keep,
                    },
                ]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Base".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();

        // Write clean files to disk and index
        fs::write(root.join("keep.txt"), "keep-v1").unwrap();
        fs::write(root.join("drop.txt"), "drop-v1").unwrap();
        let m_keep = fs::metadata(root.join("keep.txt")).unwrap();
        let (_, s_k, ms_k, mn_k) = metadata_to_stat(&m_keep);
        index.add_or_update(IndexEntry {
            path: "keep.txt".into(),
            mode: FileMode::Regular,
            file_size: s_k,
            mtime_secs: ms_k,
            mtime_nanos: mn_k,
            inode: 0,
            object_id: b_keep,
            stage_status: StageStatus::Clean,
        });
        let m_drop = fs::metadata(root.join("drop.txt")).unwrap();
        let (_, s_d, ms_d, mn_d) = metadata_to_stat(&m_drop);
        index.add_or_update(IndexEntry {
            path: "drop.txt".into(),
            mode: FileMode::Regular,
            file_size: s_d,
            mtime_secs: ms_d,
            mtime_nanos: mn_d,
            inode: 0,
            object_id: b_drop,
            stage_status: StageStatus::Clean,
        });

        // Stash deletes drop.txt and adds new.txt
        fs::remove_file(root.join("drop.txt")).unwrap();
        fs::write(root.join("new.txt"), "stashed-new").unwrap();
        let b_new = store
            .write_object(ObjectType::Blob, b"stashed-new")
            .unwrap();
        index.add_or_update(IndexEntry {
            path: "new.txt".into(),
            mode: FileMode::Regular,
            file_size: 11,
            mtime_secs: 0,
            mtime_nanos: 0,
            inode: 0,
            object_id: b_new,
            stage_status: StageStatus::Staged,
        });
        let stashed = stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&c0_id),
            "main",
            Some("delete drop and add new"),
            false,
            &ignore,
        )
        .unwrap();
        assert!(stashed.is_some());
        assert!(root.join("drop.txt").exists());
        assert!(!root.join("new.txt").exists());

        // Now dirty keep.txt (unrelated to the stash delta!)
        fs::write(root.join("keep.txt"), "dirty-unrelated-keep").unwrap();

        // Applying stash should succeed, preserve keep.txt's dirty content, delete drop.txt, and create new.txt
        stash_apply(&root, &spine_dir, &mut index, &store, 0, false).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("keep.txt")).unwrap(),
            "dirty-unrelated-keep"
        );
        assert!(!root.join("drop.txt").exists());
        assert_eq!(
            fs::read_to_string(root.join("new.txt")).unwrap(),
            "stashed-new"
        );
    }

    #[test]
    fn test_stash_apply_3way_merges_non_overlapping_changes() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        // Base commit has doc.txt with 5 lines
        let base_text = "line1\nline2\nline3\nline4\nline5\n";
        let b_base = store
            .write_object(ObjectType::Blob, base_text.as_bytes())
            .unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "doc.txt".into(),
                    object_id: b_base,
                }]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Base".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();

        fs::write(root.join("doc.txt"), base_text).unwrap();
        let m0 = fs::metadata(root.join("doc.txt")).unwrap();
        let (_, s0, ms0, mn0) = metadata_to_stat(&m0);
        index.add_or_update(IndexEntry {
            path: "doc.txt".into(),
            mode: FileMode::Regular,
            file_size: s0,
            mtime_secs: ms0,
            mtime_nanos: mn0,
            inode: 0,
            object_id: b_base,
            stage_status: StageStatus::Clean,
        });

        // Stash edits line5
        let stash_text = "line1\nline2\nline3\nline4\nline5-stashed\n";
        fs::write(root.join("doc.txt"), stash_text).unwrap();
        stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&c0_id),
            "main",
            Some("edit line5"),
            false,
            &ignore,
        )
        .unwrap();

        // Target branch advances with non-overlapping edit to line1
        let target_text = "line1-target\nline2\nline3\nline4\nline5\n";
        let b_target = store
            .write_object(ObjectType::Blob, target_text.as_bytes())
            .unwrap();
        fs::write(root.join("doc.txt"), target_text).unwrap();
        let m1 = fs::metadata(root.join("doc.txt")).unwrap();
        let (_, s1, ms1, mn1) = metadata_to_stat(&m1);
        index.add_or_update(IndexEntry {
            path: "doc.txt".into(),
            mode: FileMode::Regular,
            file_size: s1,
            mtime_secs: ms1,
            mtime_nanos: mn1,
            inode: 0,
            object_id: b_target,
            stage_status: StageStatus::Clean,
        });

        // Apply stash -> should 3-way merge cleanly!
        stash_apply(&root, &spine_dir, &mut index, &store, 0, false).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("doc.txt")).unwrap(),
            "line1-target\nline2\nline3\nline4\nline5-stashed\n"
        );
    }

    #[test]
    fn test_stash_apply_reinstate_index_preserves_3way_merged_oid() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        let base_text = "line1\nline2\nline3\nline4\nline5\n";
        let b_base = store
            .write_object(ObjectType::Blob, base_text.as_bytes())
            .unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "doc.txt".into(),
                    object_id: b_base,
                }]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Base".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();

        fs::write(root.join("doc.txt"), base_text).unwrap();
        let m0 = fs::metadata(root.join("doc.txt")).unwrap();
        let (_, s0, ms0, mn0) = metadata_to_stat(&m0);
        index.add_or_update(IndexEntry {
            path: "doc.txt".into(),
            mode: FileMode::Regular,
            file_size: s0,
            mtime_secs: ms0,
            mtime_nanos: mn0,
            inode: 0,
            object_id: b_base,
            stage_status: StageStatus::Clean,
        });

        let stash_text = "line1\nline2\nline3\nline4\nline5-stashed\n";
        fs::write(root.join("doc.txt"), stash_text).unwrap();
        stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&c0_id),
            "main",
            Some("edit line5"),
            false,
            &ignore,
        )
        .unwrap();

        let target_text = "line1-target\nline2\nline3\nline4\nline5\n";
        let b_target = store
            .write_object(ObjectType::Blob, target_text.as_bytes())
            .unwrap();
        fs::write(root.join("doc.txt"), target_text).unwrap();
        let m1 = fs::metadata(root.join("doc.txt")).unwrap();
        let (_, s1, ms1, mn1) = metadata_to_stat(&m1);
        index.add_or_update(IndexEntry {
            path: "doc.txt".into(),
            mode: FileMode::Regular,
            file_size: s1,
            mtime_secs: ms1,
            mtime_nanos: mn1,
            inode: 0,
            object_id: b_target,
            stage_status: StageStatus::Clean,
        });

        stash_apply(&root, &spine_dir, &mut index, &store, 0, true).unwrap();
        let merged_on_disk = fs::read(root.join("doc.txt")).unwrap();
        let idx_entry = index.get("doc.txt").unwrap();
        let (_, idx_blob) = store.read_object(&idx_entry.object_id).unwrap();
        assert_eq!(idx_blob, merged_on_disk);
    }

    #[test]
    fn test_stash_apply_rejects_binary_nul_byte_3way_merge() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        let base_bytes = b"hdr\x00v1\n";
        let b_base = store.write_object(ObjectType::Blob, base_bytes).unwrap();
        let t0 = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "bin.dat".into(),
                    object_id: b_base,
                }]),
            )
            .unwrap();
        let c0 = Commit::new_simple(
            t0,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "Base".into(),
        );
        let c0_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&c0))
            .unwrap();

        fs::write(root.join("bin.dat"), base_bytes).unwrap();
        let m0 = fs::metadata(root.join("bin.dat")).unwrap();
        let (_, s0, ms0, mn0) = metadata_to_stat(&m0);
        index.add_or_update(IndexEntry {
            path: "bin.dat".into(),
            mode: FileMode::Regular,
            file_size: s0,
            mtime_secs: ms0,
            mtime_nanos: mn0,
            inode: 0,
            object_id: b_base,
            stage_status: StageStatus::Clean,
        });

        fs::write(root.join("bin.dat"), b"hdr\x00v2-stash\n").unwrap();
        stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&c0_id),
            "main",
            Some("bin stash"),
            false,
            &ignore,
        )
        .unwrap();

        let target_bytes = b"hdr-target\x00v1\n";
        let b_target = store.write_object(ObjectType::Blob, target_bytes).unwrap();
        fs::write(root.join("bin.dat"), target_bytes).unwrap();
        let m1 = fs::metadata(root.join("bin.dat")).unwrap();
        let (_, s1, ms1, mn1) = metadata_to_stat(&m1);
        index.add_or_update(IndexEntry {
            path: "bin.dat".into(),
            mode: FileMode::Regular,
            file_size: s1,
            mtime_secs: ms1,
            mtime_nanos: mn1,
            inode: 0,
            object_id: b_target,
            stage_status: StageStatus::Clean,
        });

        let err = stash_apply(&root, &spine_dir, &mut index, &store, 0, false).unwrap_err();
        assert!(matches!(
            err,
            WorktreeError::LocalChangesWouldBeOverwritten(ref p) if p == "bin.dat"
        ));
    }

    #[test]
    fn test_stage_directory_respects_root_relative_ignore_rules() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(root.join("src").join("ignored")).unwrap();
        fs::write(root.join(".spineignore"), "src/ignored/\n*.log\n").unwrap();
        fs::write(root.join("src").join("keep.txt"), "keep").unwrap();
        fs::write(root.join("src").join("ignored").join("skip.txt"), "skip").unwrap();
        fs::write(root.join("src").join("debug.log"), "log").unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::load_from_dir(&root);

        stage_path(&root, &root.join("src"), &mut index, &store, &ignore).unwrap();

        assert!(index.get("src/keep.txt").is_some());
        assert!(index.get("src/ignored/skip.txt").is_none());
        assert!(index.get("src/debug.log").is_none());
    }

    #[test]
    fn test_stage_directory_removes_deleted_tracked_entries_in_scope() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(root.join("dir").join("sub")).unwrap();
        fs::write(root.join("dir").join("keep.txt"), "keep").unwrap();
        fs::write(root.join("dir").join("sub").join("gone.txt"), "gone").unwrap();
        fs::write(root.join("outside.txt"), "outside").unwrap();

        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        stage_path(&root, &root, &mut index, &store, &ignore).unwrap();
        assert!(index.get("dir/keep.txt").is_some());
        assert!(index.get("dir/sub/gone.txt").is_some());
        assert!(index.get("outside.txt").is_some());

        fs::remove_file(root.join("dir").join("sub").join("gone.txt")).unwrap();
        stage_path(&root, &root.join("dir"), &mut index, &store, &ignore).unwrap();
        assert!(index.get("dir/keep.txt").is_some());
        assert!(index.get("dir/sub/gone.txt").is_none());
        assert!(index.get("outside.txt").is_some());

        fs::remove_dir_all(root.join("dir")).unwrap();
        let removed = stage_path(&root, &root.join("dir"), &mut index, &store, &ignore).unwrap();
        assert_eq!(removed, 1);
        assert!(index.get("dir/keep.txt").is_none());
        assert!(index.get("outside.txt").is_some());

        let err = stage_path(
            &root,
            &root.join("does-not-exist.txt"),
            &mut index,
            &store,
            &ignore,
        )
        .unwrap_err();
        assert!(matches!(err, WorktreeError::FileNotFound(ref p) if p == "does-not-exist.txt"));
    }

    #[test]
    fn test_execute_switch_preserves_executable_mode_and_status_clean() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let mut index = Index::new();
        let ignore = IgnoreRules::default();

        let blob = store
            .write_object(ObjectType::Blob, b"#!/bin/sh\necho hi\n")
            .unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Executable,
                    name: "tool.sh".into(),
                    object_id: blob,
                }]),
            )
            .unwrap();

        execute_switch(&root, &mut index, &store, None, &tree).unwrap();

        let entry = index.get("tool.sh").unwrap();
        assert_eq!(entry.mode, FileMode::Executable);
        assert_eq!(entry.object_id, blob);
        assert_eq!(entry.stage_status, StageStatus::Clean);
        assert!(root.join("tool.sh").is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::metadata(root.join("tool.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(perms & 0o111, 0);
        }

        let status = compute_status(&root, &index, &store, Some(&tree), &ignore).unwrap();
        assert!(
            status.is_clean(),
            "unexpected status after checkout: {:?}",
            status
        );
    }

    #[test]
    fn test_compute_status_detects_staged_mode_change() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let ignore = IgnoreRules::default();

        let blob = store.write_object(ObjectType::Blob, b"content").unwrap();
        let head_tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "script.sh".into(),
                    object_id: blob,
                }]),
            )
            .unwrap();

        fs::write(root.join("script.sh"), b"content").unwrap();
        let meta = fs::symlink_metadata(root.join("script.sh")).unwrap();
        let (disk_mode, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
        let staged_mode = if disk_mode == FileMode::Regular {
            FileMode::Executable
        } else {
            FileMode::Regular
        };
        let mut index = Index::new();
        index.add_or_update(IndexEntry {
            path: "script.sh".into(),
            mode: staged_mode,
            file_size: size,
            mtime_secs,
            mtime_nanos,
            inode: 0,
            object_id: blob,
            stage_status: StageStatus::Staged,
        });

        let status = compute_status(&root, &index, &store, Some(&head_tree), &ignore).unwrap();
        assert!(status.staged_modified.contains(&"script.sh".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn test_compute_status_detects_unstaged_executable_bit_change() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let ignore = IgnoreRules::default();

        let blob = store.write_object(ObjectType::Blob, b"echo hi\n").unwrap();
        let head_tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "script.sh".into(),
                    object_id: blob,
                }]),
            )
            .unwrap();

        fs::write(root.join("script.sh"), b"echo hi\n").unwrap();
        let meta = fs::symlink_metadata(root.join("script.sh")).unwrap();
        let (disk_mode, size, mtime_secs, mtime_nanos) = metadata_to_stat(&meta);
        assert_eq!(disk_mode, FileMode::Regular);
        let mut index = Index::new();
        index.add_or_update(IndexEntry {
            path: "script.sh".into(),
            mode: disk_mode,
            file_size: size,
            mtime_secs,
            mtime_nanos,
            inode: 0,
            object_id: blob,
            stage_status: StageStatus::Clean,
        });

        let clean = compute_status(&root, &index, &store, Some(&head_tree), &ignore).unwrap();
        assert!(clean.is_clean(), "unexpected dirty status: {:?}", clean);

        fs::set_permissions(root.join("script.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let dirty = compute_status(&root, &index, &store, Some(&head_tree), &ignore).unwrap();
        assert!(dirty.unstaged_modified.contains(&"script.sh".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn test_symlink_mode_roundtrip_and_switch_does_not_write_through_symlink() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let ignore = IgnoreRules::default();

        // Staging a symlink records the link target as the blob and Symlink mode.
        fs::write(root.join("target.txt"), "target-data").unwrap();
        symlink("target.txt", root.join("link")).unwrap();
        let mut staged_index = Index::new();
        stage_path(
            &root,
            &root.join("link"),
            &mut staged_index,
            &store,
            &ignore,
        )
        .unwrap();
        let staged = staged_index.get("link").unwrap();
        assert_eq!(staged.mode, FileMode::Symlink);
        let (_, payload) = store.read_object(&staged.object_id).unwrap();
        assert_eq!(payload, b"target.txt");

        // Switching to a symlink entry materializes an actual symlink, and
        // switching back to a regular file replaces the symlink without writing
        // through it to the outside target.
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, "untouched").unwrap();
        let link_blob = store
            .write_object(ObjectType::Blob, outside.to_string_lossy().as_bytes())
            .unwrap();
        let symlink_tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Symlink,
                    name: "link".into(),
                    object_id: link_blob,
                }]),
            )
            .unwrap();
        let replacement_blob = store
            .write_object(ObjectType::Blob, b"replacement")
            .unwrap();
        let regular_tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "link".into(),
                    object_id: replacement_blob,
                }]),
            )
            .unwrap();

        let mut index = Index::new();
        execute_switch(&root, &mut index, &store, None, &symlink_tree).unwrap();
        let meta = fs::symlink_metadata(root.join("link")).unwrap();
        assert!(meta.file_type().is_symlink());
        assert_eq!(fs::read_link(root.join("link")).unwrap(), outside);
        assert_eq!(index.get("link").unwrap().mode, FileMode::Symlink);

        execute_switch(
            &root,
            &mut index,
            &store,
            Some(&symlink_tree),
            &regular_tree,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
        let meta = fs::symlink_metadata(root.join("link")).unwrap();
        assert!(!meta.file_type().is_symlink());
        assert_eq!(
            fs::read_to_string(root.join("link")).unwrap(),
            "replacement"
        );
        assert_eq!(index.get("link").unwrap().mode, FileMode::Regular);
    }

    #[cfg(unix)]
    #[test]
    fn test_stash_roundtrip_preserves_symlink_and_executable_modes() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let spine_dir = root.join(".spine");
        fs::create_dir_all(&spine_dir).unwrap();
        let store = MemoryObjectStore::new(HashAlgorithm::Blake3);
        let ignore = IgnoreRules::default();

        let b_a = store.write_object(ObjectType::Blob, b"base-a").unwrap();
        let b_tool = store.write_object(ObjectType::Blob, b"v1").unwrap();
        let b_link = store.write_object(ObjectType::Blob, b"a.txt").unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &spine_format::serialize_tree(&[
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "a.txt".into(),
                        object_id: b_a,
                    },
                    TreeEntry {
                        mode: FileMode::Symlink,
                        name: "link".into(),
                        object_id: b_link,
                    },
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "tool.sh".into(),
                        object_id: b_tool,
                    },
                ]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree,
            vec![],
            "Author".into(),
            "a@b.com".into(),
            100,
            "base".into(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();

        let mut index = Index::new();
        execute_switch(&root, &mut index, &store, None, &tree).unwrap();

        // Dirty the worktree: executable content change and retargeted symlink.
        fs::write(root.join("tool.sh"), b"v2").unwrap();
        fs::set_permissions(root.join("tool.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_file(root.join("link")).unwrap();
        symlink("b-target.txt", root.join("link")).unwrap();
        fs::write(root.join("b-target.txt"), b"untracked").unwrap();

        let stashed = stash_push(
            &root,
            &spine_dir,
            &mut index,
            &store,
            Some(&commit_id),
            "main",
            None,
            false,
            &ignore,
        )
        .unwrap();
        assert!(stashed.is_some());

        // Worktree reset to base commit state (except untracked file).
        assert_eq!(fs::read_to_string(root.join("tool.sh")).unwrap(), "v1");
        assert_eq!(
            fs::read_link(root.join("link")).unwrap(),
            PathBuf::from("a.txt")
        );
        let base_perms = fs::metadata(root.join("tool.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(base_perms & 0o111, 0);
        assert_eq!(
            fs::read_to_string(root.join("b-target.txt")).unwrap(),
            "untracked"
        );

        stash_pop(&root, &spine_dir, &mut index, &store, 0, false).unwrap();

        assert_eq!(fs::read_to_string(root.join("tool.sh")).unwrap(), "v2");
        let perms = fs::metadata(root.join("tool.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(perms & 0o111, 0);
        let link_meta = fs::symlink_metadata(root.join("link")).unwrap();
        assert!(link_meta.file_type().is_symlink());
        assert_eq!(
            fs::read_link(root.join("link")).unwrap(),
            PathBuf::from("b-target.txt")
        );
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "base-a");
        assert_eq!(index.get("tool.sh").unwrap().mode, FileMode::Executable);
        assert_eq!(index.get("link").unwrap().mode, FileMode::Symlink);
    }
}

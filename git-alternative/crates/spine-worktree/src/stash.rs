use crate::{
    compute_status, execute_switch, flatten_tree, scan_worktree, write_index_to_tree, IgnoreRules,
    WorktreeError,
};
use serde::{Deserialize, Serialize};
use spine_core::{Commit, ObjectId, ObjectType};
use spine_format::{deserialize_commit, serialize_commit};
use spine_index::{Index, IndexEntry, StageStatus};
use spine_object_store::ObjectStore;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    pub index: usize,
    pub commit_id: ObjectId,
    pub worktree_tree: ObjectId,
    pub index_tree: ObjectId,
    pub untracked_tree: Option<ObjectId>,
    pub branch: String,
    pub message: String,
    pub timestamp_nanos: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashList {
    pub entries: Vec<StashEntry>,
}

impl StashList {
    pub fn file_path<P: AsRef<Path>>(spine_dir: P) -> std::path::PathBuf {
        spine_dir.as_ref().join("stash_list.json")
    }

    pub fn load_from_dir<P: AsRef<Path>>(spine_dir: P) -> io::Result<Self> {
        let path = Self::file_path(spine_dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        let data = fs::read_to_string(path)?;
        let list: Self = serde_json::from_str(&data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(list)
    }

    pub fn save_to_dir<P: AsRef<Path>>(&self, spine_dir: P) -> io::Result<()> {
        let path = Self::file_path(spine_dir);
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        spine_core::atomic_write_file(&path, data.as_bytes())?;
        Ok(())
    }

    pub fn push_entry(&mut self, mut entry: StashEntry) {
        entry.index = 0;
        for (i, e) in self.entries.iter_mut().enumerate() {
            e.index = i + 1;
        }
        self.entries.insert(0, entry);
    }

    pub fn remove_entry(&mut self, index: usize) -> Option<StashEntry> {
        let pos = self.entries.iter().position(|e| e.index == index)?;
        let removed = self.entries.remove(pos);
        for (i, e) in self.entries.iter_mut().enumerate() {
            e.index = i;
        }
        Some(removed)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get(&self, index: usize) -> Option<&StashEntry> {
        self.entries.iter().find(|e| e.index == index)
    }
}

/// Executes a `stash push`: snapshot dirty working tree, staged index, and optionally untracked files into a stash commit, then resets worktree to HEAD.
#[allow(clippy::too_many_arguments)]
pub fn stash_push<P: AsRef<Path>, Q: AsRef<Path>, S: ObjectStore>(
    root: P,
    spine_dir: Q,
    index: &mut Index,
    store: &S,
    head_commit_id: Option<&ObjectId>,
    branch_name: &str,
    custom_message: Option<&str>,
    include_untracked: bool,
    ignore: &IgnoreRules,
) -> Result<Option<StashEntry>, WorktreeError> {
    let root_path = root.as_ref();
    let spine_path = spine_dir.as_ref();

    let head_tree_id = if let Some(hc) = head_commit_id {
        let (_, c_bytes) = store.read_object(hc)?;
        let commit = deserialize_commit(&c_bytes)?;
        Some(commit.root_tree)
    } else {
        None
    };

    let status = compute_status(root_path, index, store, head_tree_id.as_ref(), ignore)?;
    let has_staged = !status.staged_new.is_empty()
        || !status.staged_modified.is_empty()
        || !status.staged_deleted.is_empty();
    let has_unstaged = !status.unstaged_modified.is_empty() || !status.unstaged_deleted.is_empty();
    let has_untracked = include_untracked && !status.untracked.is_empty();

    if !has_staged && !has_unstaged && !has_untracked {
        return Ok(None);
    }

    // 1. Staged index tree
    let index_tree = write_index_to_tree(index, store)?;

    // 2. Build worktree dirty tree (staged + unstaged modifications on disk)
    let mut dirty_index = index.clone();
    let disk_files = scan_worktree(root_path, ignore)?;
    for (rel_path, abs_path) in &disk_files {
        if let Some(existing) = dirty_index.get(rel_path).cloned() {
            // Update blob in dirty_index with current disk content
            let meta = fs::symlink_metadata(abs_path)?;
            let content = crate::read_worktree_blob(abs_path, &meta)?;
            let blob_id = store.write_object(ObjectType::Blob, &content)?;
            let (disk_mode, size, mtime_secs, mtime_nanos) = crate::metadata_to_stat(&meta);
            let mode = crate::effective_stage_mode(Some(existing.mode), disk_mode);
            dirty_index.add_or_update(IndexEntry {
                path: rel_path.clone(),
                mode,
                file_size: size,
                mtime_secs,
                mtime_nanos,
                inode: 0,
                object_id: blob_id,
                stage_status: StageStatus::Clean,
            });
        }
    }
    // Remove files deleted on disk
    for unstaged_del in &status.unstaged_deleted {
        dirty_index.remove(unstaged_del);
    }
    let worktree_tree = write_index_to_tree(&dirty_index, store)?;

    // 3. Optional untracked files tree
    let untracked_tree = if has_untracked {
        let mut untracked_index = Index::new();
        for rel_untracked in &status.untracked {
            if let Some(abs_path) = disk_files.get(rel_untracked) {
                let meta = fs::symlink_metadata(abs_path)?;
                let content = crate::read_worktree_blob(abs_path, &meta)?;
                let blob_id = store.write_object(ObjectType::Blob, &content)?;
                let (mode, size, mtime_secs, mtime_nanos) = crate::metadata_to_stat(&meta);
                untracked_index.add_or_update(IndexEntry {
                    path: rel_untracked.clone(),
                    mode,
                    file_size: size,
                    mtime_secs,
                    mtime_nanos,
                    inode: 0,
                    object_id: blob_id,
                    stage_status: StageStatus::Clean,
                });
            }
        }
        Some(write_index_to_tree(&untracked_index, store)?)
    } else {
        None
    };

    // 4. Stash commit
    let mut parents = Vec::new();
    if let Some(hc) = head_commit_id {
        parents.push(*hc);
    }
    // Parent 2: commit for staged tree
    let staged_commit = Commit::new_simple(
        index_tree,
        parents.clone(),
        "Stash Index".into(),
        "stash@spine.org".into(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        "index on stash".into(),
    );
    let staged_cid = store.write_object(ObjectType::Commit, &serialize_commit(&staged_commit))?;
    parents.push(staged_cid);

    if let Some(utree) = untracked_tree {
        let untracked_commit = Commit::new_simple(
            utree,
            vec![],
            "Stash Untracked".into(),
            "stash@spine.org".into(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
            "untracked files on stash".into(),
        );
        let u_cid = store.write_object(ObjectType::Commit, &serialize_commit(&untracked_commit))?;
        parents.push(u_cid);
    }

    let head_short = head_commit_id
        .map(|h| h.to_hex()[..7].to_string())
        .unwrap_or_else(|| "0000000".to_string());
    let default_msg = format!("WIP on {}: {}", branch_name, head_short);
    let message = custom_message.unwrap_or(&default_msg).to_string();
    let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);

    let stash_commit = Commit::new_simple(
        worktree_tree,
        parents,
        "Spine Stash".into(),
        "stash@spine.org".into(),
        now,
        message.clone(),
    );
    let stash_commit_id =
        store.write_object(ObjectType::Commit, &serialize_commit(&stash_commit))?;

    // 5. Reset working tree to HEAD
    if let Some(ht_id) = head_tree_id {
        execute_switch(root_path, index, store, Some(&worktree_tree), &ht_id)?;
    } else {
        // Clean all files if no HEAD commit
        for entry in index.iter() {
            let p = root_path.join(&entry.path);
            if fs::symlink_metadata(&p).is_ok() {
                let _ = crate::remove_worktree_entry(&p);
            }
        }
        index.clear();
    }

    // Clean untracked files that were stashed
    if has_untracked {
        for untracked in &status.untracked {
            let p = root_path.join(untracked);
            if fs::symlink_metadata(&p).is_ok() {
                let _ = crate::remove_worktree_entry(&p);
                let _ = crate::remove_empty_parent_dirs(root_path, untracked);
            }
        }
    }

    // 6. Record in StashList
    let mut list = StashList::load_from_dir(spine_path)?;
    let entry = StashEntry {
        index: 0,
        commit_id: stash_commit_id,
        worktree_tree,
        index_tree,
        untracked_tree,
        branch: branch_name.to_string(),
        message,
        timestamp_nanos: now,
    };
    list.push_entry(entry.clone());
    list.save_to_dir(spine_path)?;

    sync_stash_ref(spine_path, &list);

    Ok(Some(entry))
}

fn sync_stash_ref(spine_dir: &Path, list: &StashList) {
    let refs_stash = spine_dir.join("refs").join("stash");
    if let Some(top) = list.entries.first() {
        if let Some(parent) = refs_stash.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = spine_core::atomic_write_file(&refs_stash, top.commit_id.to_hex().as_bytes());
    } else if refs_stash.exists() {
        let _ = fs::remove_file(refs_stash);
    }
}

/// Applies a stash entry to the working directory and staging index.
pub fn stash_apply<P: AsRef<Path>, Q: AsRef<Path>, S: ObjectStore>(
    root: P,
    spine_dir: Q,
    index: &mut Index,
    store: &S,
    stash_idx: usize,
    reinstate_index: bool,
) -> Result<StashEntry, WorktreeError> {
    let root_path = root.as_ref();
    let spine_path = spine_dir.as_ref();

    let list = StashList::load_from_dir(spine_path)?;
    let entry = list
        .get(stash_idx)
        .cloned()
        .ok_or_else(|| WorktreeError::FileNotFound(format!("stash@{{{}}}", stash_idx)))?;

    // Compute delta between base commit tree and worktree_tree
    let mut worktree_files = BTreeMap::new();
    flatten_tree(store, &entry.worktree_tree, "", &mut worktree_files)?;

    let mut base_files = BTreeMap::new();
    let (_, sc_bytes) = store.read_object(&entry.commit_id)?;
    let stash_commit = deserialize_commit(&sc_bytes)?;
    if let (Some(base_cid), Some(second_cid)) =
        (stash_commit.parents.first(), stash_commit.parents.get(1))
    {
        let (_, second_bytes) = store.read_object(second_cid)?;
        let second_commit = deserialize_commit(&second_bytes)?;
        // When head_commit_id was Some(hc), parents[0] == hc and parents[1] (staged_commit) has parents == [hc].
        if second_commit.parents.first() == Some(base_cid) {
            let (_, bc_bytes) = store.read_object(base_cid)?;
            let base_commit = deserialize_commit(&bc_bytes)?;
            flatten_tree(store, &base_commit.root_tree, "", &mut base_files)?;
        }
    }

    let mut to_write: BTreeMap<String, (spine_core::FileMode, ObjectId)> = BTreeMap::new();
    for (rel_path, val) in &worktree_files {
        if base_files.get(rel_path) != Some(val) {
            to_write.insert(rel_path.clone(), *val);
        }
    }
    let mut to_delete: Vec<String> = Vec::new();
    for rel_path in base_files.keys() {
        if !worktree_files.contains_key(rel_path) {
            to_delete.push(rel_path.clone());
        }
    }

    // Preflight dirty/staged/divergence check on files touched by the stash delta
    let mut merged_contents: BTreeMap<String, (spine_core::FileMode, Vec<u8>)> = BTreeMap::new();

    for rel_path in to_write.keys().chain(to_delete.iter()) {
        let abs_path = root_path.join(rel_path);
        let base_entry = base_files.get(rel_path).copied();
        let base_oid = base_entry.map(|(_, oid)| oid);
        if fs::symlink_metadata(&abs_path).is_ok() {
            if let Some(idx_entry) = index.get(rel_path) {
                if let Ok(meta) = fs::symlink_metadata(&abs_path) {
                    let (disk_mode, size, mtime_secs, mtime_nanos) =
                        crate::metadata_to_stat(&meta);
                    if size != idx_entry.file_size
                        || mtime_secs != idx_entry.mtime_secs
                        || mtime_nanos != idx_entry.mtime_nanos
                        || !crate::disk_mode_matches(idx_entry.mode, disk_mode)
                    {
                        return Err(WorktreeError::LocalChangesWouldBeOverwritten(
                            rel_path.clone(),
                        ));
                    }
                }
                let base_mode_changed =
                    base_entry.is_some_and(|(base_mode, _)| base_mode != idx_entry.mode);
                if base_oid != Some(idx_entry.object_id) || base_mode_changed {
                    // Attempt clean 3-way text merge for regular files with matching mode and non-binary UTF-8 content
                    if let (Some((b_mode, b_oid)), Some((t_mode, t_oid))) =
                        (base_entry, to_write.get(rel_path))
                    {
                        if b_mode == idx_entry.mode
                            && idx_entry.mode == *t_mode
                            && *t_mode != spine_core::FileMode::Symlink
                        {
                            let (_, b_bytes) = store.read_object(&b_oid)?;
                            let (_, o_bytes) = store.read_object(&idx_entry.object_id)?;
                            let (_, t_bytes) = store.read_object(t_oid)?;
                            let is_text = !b_bytes.contains(&0)
                                && !o_bytes.contains(&0)
                                && !t_bytes.contains(&0);
                            if is_text {
                                if let (Ok(b_str), Ok(o_str), Ok(t_str)) = (
                                    std::str::from_utf8(&b_bytes),
                                    std::str::from_utf8(&o_bytes),
                                    std::str::from_utf8(&t_bytes),
                                ) {
                                    if let spine_merge::TextMergeResult::Clean(merged) =
                                        spine_merge::merge_3way_text(b_str, o_str, t_str)
                                    {
                                        merged_contents
                                            .insert(rel_path.clone(), (*t_mode, merged.into_bytes()));
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    return Err(WorktreeError::LocalChangesWouldBeOverwritten(
                        rel_path.clone(),
                    ));
                }
            } else {
                return Err(WorktreeError::UntrackedWouldBeOverwritten(
                    rel_path.clone(),
                ));
            }
        } else if index.get(rel_path).is_some() {
            // Unstaged deletion on disk for a tracked file touched by the stash
            return Err(WorktreeError::LocalChangesWouldBeOverwritten(
                rel_path.clone(),
            ));
        }
    }

    let mut untracked_files = BTreeMap::new();
    if let Some(utree_id) = entry.untracked_tree {
        flatten_tree(store, &utree_id, "", &mut untracked_files)?;
        for rel_path in untracked_files.keys() {
            let abs_path = root_path.join(rel_path);
            if fs::symlink_metadata(&abs_path).is_ok() {
                return Err(WorktreeError::UntrackedWouldBeOverwritten(
                    rel_path.clone(),
                ));
            }
        }
    }

    let mut merged_entries: BTreeMap<String, (spine_core::FileMode, ObjectId)> = BTreeMap::new();

    for (rel_path, (mode, oid)) in to_write {
        let abs_path = root_path.join(&rel_path);
        let (final_oid, content) = if let Some((_m, m_bytes)) = merged_contents.remove(&rel_path) {
            let m_oid = store.write_object(ObjectType::Blob, &m_bytes)?;
            merged_entries.insert(rel_path.clone(), (mode, m_oid));
            (m_oid, m_bytes)
        } else {
            let (_, bytes) = store.read_object(&oid)?;
            (oid, bytes)
        };
        crate::write_checked_out_file(&abs_path, mode, &content)?;

        let meta = fs::symlink_metadata(&abs_path)?;
        let (_, size, mtime_secs, mtime_nanos) = crate::metadata_to_stat(&meta);

        index.add_or_update(IndexEntry {
            path: rel_path,
            mode,
            file_size: size,
            mtime_secs,
            mtime_nanos,
            inode: 0,
            object_id: final_oid,
            stage_status: StageStatus::Staged,
        });
    }

    for rel_path in to_delete {
        let abs_path = root_path.join(&rel_path);
        if fs::symlink_metadata(&abs_path).is_ok() {
            crate::remove_worktree_entry(&abs_path)?;
            let _ = crate::remove_empty_parent_dirs(root_path, &rel_path);
        }
        index.remove(&rel_path);
    }

    // Restore untracked files if present
    for (rel_path, (mode, oid)) in untracked_files {
        let abs_path = root_path.join(&rel_path);
        let (_, content) = store.read_object(&oid)?;
        crate::write_checked_out_file(&abs_path, mode, &content)?;
    }

    // If reinstate_index: restore staging index to match entry.index_tree
    if reinstate_index {
        let mut index_files = BTreeMap::new();
        flatten_tree(store, &entry.index_tree, "", &mut index_files)?;
        index.clear();
        for (rel_path, (mode, oid)) in index_files {
            if let Some((merged_mode, merged_oid)) = merged_entries.get(&rel_path) {
                let abs_path = root_path.join(&rel_path);
                if let Ok(meta) = fs::symlink_metadata(&abs_path) {
                    let (_, size, mtime_secs, mtime_nanos) = crate::metadata_to_stat(&meta);
                    index.add_or_update(IndexEntry {
                        path: rel_path,
                        mode: *merged_mode,
                        file_size: size,
                        mtime_secs,
                        mtime_nanos,
                        inode: 0,
                        object_id: *merged_oid,
                        stage_status: StageStatus::Staged,
                    });
                }
                continue;
            }
            let abs_path = root_path.join(&rel_path);
            if let Ok(meta) = fs::symlink_metadata(&abs_path) {
                let (_, size, mtime_secs, mtime_nanos) = crate::metadata_to_stat(&meta);
                index.add_or_update(IndexEntry {
                    path: rel_path,
                    mode,
                    file_size: size,
                    mtime_secs,
                    mtime_nanos,
                    inode: 0,
                    object_id: oid,
                    stage_status: StageStatus::Staged,
                });
            }
        }
    }

    Ok(entry)
}

/// Pops a stash entry: applies it and then drops it from the stash stack.
pub fn stash_pop<P: AsRef<Path>, Q: AsRef<Path>, S: ObjectStore>(
    root: P,
    spine_dir: Q,
    index: &mut Index,
    store: &S,
    stash_idx: usize,
    reinstate_index: bool,
) -> Result<StashEntry, WorktreeError> {
    let entry = stash_apply(
        root,
        spine_dir.as_ref(),
        index,
        store,
        stash_idx,
        reinstate_index,
    )?;
    let mut list = StashList::load_from_dir(spine_dir.as_ref())?;
    list.remove_entry(stash_idx);
    list.save_to_dir(spine_dir.as_ref())?;

    sync_stash_ref(spine_dir.as_ref(), &list);

    Ok(entry)
}

/// Drops a stash entry without applying it.
pub fn stash_drop<P: AsRef<Path>>(
    spine_dir: P,
    stash_idx: usize,
) -> Result<StashEntry, WorktreeError> {
    let mut list = StashList::load_from_dir(spine_dir.as_ref())?;
    let entry = list
        .remove_entry(stash_idx)
        .ok_or_else(|| WorktreeError::FileNotFound(format!("stash@{{{}}}", stash_idx)))?;
    list.save_to_dir(spine_dir.as_ref())?;

    sync_stash_ref(spine_dir.as_ref(), &list);

    Ok(entry)
}

/// Clears the entire stash stack.
pub fn stash_clear<P: AsRef<Path>>(spine_dir: P) -> Result<(), WorktreeError> {
    let mut list = StashList::load_from_dir(spine_dir.as_ref())?;
    list.clear();
    list.save_to_dir(spine_dir.as_ref())?;

    let refs_stash = spine_dir.as_ref().join("refs").join("stash");
    if refs_stash.exists() {
        let _ = fs::remove_file(refs_stash);
    }
    Ok(())
}

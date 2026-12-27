//! # spine-integrity
//!
//! Repository integrity verification (`spine fsck`), cryptographic hash checking,
//! dangling pointer detection, and structural tree validation.

use spine_core::{FileMode, ObjectId, ObjectType};
use spine_format::{deserialize_commit, deserialize_tree, FormatError};
use spine_index::Index;
use spine_object_store::{
    ObjectStore, ObjectStoreError, PackCatalog, PackIndexReader, PackReader,
};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::Path;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum IntegrityError {
    #[error("Object store error: {0}")]
    ObjectStore(#[from] ObjectStoreError),
    #[error("Format error: {0}")]
    Format(#[from] FormatError),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("Index error: {0}")]
    Index(#[from] spine_index::IndexError),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FsckReport {
    pub objects_checked: usize,
    pub corrupt_objects: Vec<(ObjectId, String)>,
    pub missing_objects: Vec<ObjectId>,
    pub dangling_objects: Vec<ObjectId>,
    pub refs_checked: usize,
    pub invalid_refs: Vec<(String, String)>,
    pub journal_records_checked: usize,
    pub journal_errors: Vec<(String, String)>,
    pub merge_state_errors: Vec<String>,
    pub index_errors: Vec<String>,
    pub pack_errors: Vec<String>,
}

impl FsckReport {
    pub fn is_healthy(&self) -> bool {
        self.corrupt_objects.is_empty()
            && self.missing_objects.is_empty()
            && self.invalid_refs.is_empty()
            && self.journal_errors.is_empty()
            && self.merge_state_errors.is_empty()
            && self.index_errors.is_empty()
            && self.pack_errors.is_empty()
    }

    pub fn add_corrupt_object(&mut self, oid: ObjectId, err: String) {
        if !self.corrupt_objects.iter().any(|(o, _)| o == &oid) {
            self.corrupt_objects.push((oid, err));
        }
    }

    pub fn add_missing_object(&mut self, oid: ObjectId) {
        if !self.missing_objects.contains(&oid) {
            self.missing_objects.push(oid);
        }
    }
}

/// Runs a comprehensive integrity check on the repository.
pub fn run_fsck<S: ObjectStore, P: AsRef<Path>>(
    spine_dir: P,
    store: &S,
) -> Result<FsckReport, IntegrityError> {
    let mut report = FsckReport::default();
    let spine_path = spine_dir.as_ref();

    let all_objects = store.list_objects()?;
    let mut reachable_objects = HashSet::new();

    // 1. Verify every object's cryptographic hash on disk
    for oid in &all_objects {
        report.objects_checked += 1;
        match store.read_object(oid) {
            Ok(_) => {}
            Err(e) => {
                report.add_corrupt_object(*oid, e.to_string());
            }
        }
    }

    // 2. Scan and verify references
    let refs_dir = spine_path.join("refs");
    let mut ref_commit_ids = Vec::new();

    if refs_dir.exists() {
        scan_refs_recursive(&refs_dir, &refs_dir, &mut report, &mut ref_commit_ids)?;
    }

    // Check HEAD reference
    let head_path = spine_path.join("HEAD");
    if head_path.exists() {
        report.refs_checked += 1;
        match fs::read_to_string(&head_path) {
            Ok(raw) => {
                let head_content = raw.trim().to_string();
                if let Some(target_ref) = head_content.strip_prefix("ref: ") {
                    if !target_ref.starts_with("refs/")
                        || target_ref.contains("..")
                        || target_ref.contains('\\')
                        || target_ref.contains('\0')
                    {
                        report.invalid_refs.push((
                            "HEAD".into(),
                            format!("Unsafe symbolic HEAD target '{}'", target_ref),
                        ));
                    } else {
                        let target_ref_path = spine_path.join(target_ref);
                        if !target_ref_path.exists() {
                            // Symbolic HEAD pointing to unborn branch is allowed initially if no commits exist
                            if !ref_commit_ids.is_empty() {
                                report.invalid_refs.push((
                                    "HEAD".into(),
                                    format!("Target ref '{}' does not exist", target_ref),
                                ));
                            }
                        }
                    }
                } else if let Ok(direct_oid) = ObjectId::from_hex(&head_content) {
                    ref_commit_ids.push(direct_oid);
                } else {
                    report
                        .invalid_refs
                        .push(("HEAD".into(), "Malformed HEAD reference".into()));
                }
            }
            Err(e) => {
                report.invalid_refs.push((
                    "HEAD".into(),
                    format!("Failed to read HEAD: {}", e),
                ));
            }
        }
    }

    // 3. Graph traversal from all commit references
    let mut commit_queue = VecDeque::new();
    let mut visited_commits = HashSet::new();
    let mut visited_trees = HashSet::new();

    for cid in ref_commit_ids {
        if !store.has_object(&cid) {
            report.add_missing_object(cid);
        } else {
            commit_queue.push_back(cid);
            visited_commits.insert(cid);
            reachable_objects.insert(cid);
        }
    }

    while let Some(cid) = commit_queue.pop_front() {
        match store.read_object(&cid) {
            Ok((ObjectType::Commit, payload)) => {
                match deserialize_commit(&payload) {
                    Ok(commit) => {
                        // Check parents
                        for parent_id in &commit.parents {
                            if !store.has_object(parent_id) {
                                report.add_missing_object(*parent_id);
                            } else if visited_commits.insert(*parent_id) {
                                commit_queue.push_back(*parent_id);
                                reachable_objects.insert(*parent_id);
                            }
                        }

                        // Check root tree
                        check_tree(
                            store,
                            &commit.root_tree,
                            &mut reachable_objects,
                            &mut visited_trees,
                            &mut report,
                        )?;
                    }
                    Err(e) => {
                        report.add_corrupt_object(cid, e.to_string());
                    }
                }
            }
            Ok((ObjectType::Tag, payload)) => {
                match spine_format::deserialize_annotated_tag(&payload) {
                    Ok(tag) => {
                        if !store.has_object(&tag.target_object) {
                            report.add_missing_object(tag.target_object);
                        } else {
                            reachable_objects.insert(tag.target_object);
                            if tag.target_type == ObjectType::Commit
                                || tag.target_type == ObjectType::Tag
                            {
                                if visited_commits.insert(tag.target_object) {
                                    commit_queue.push_back(tag.target_object);
                                }
                            } else if tag.target_type == ObjectType::Tree {
                                check_tree(
                                    store,
                                    &tag.target_object,
                                    &mut reachable_objects,
                                    &mut visited_trees,
                                    &mut report,
                                )?;
                            }
                        }
                    }
                    Err(e) => {
                        report.add_corrupt_object(cid, e.to_string());
                    }
                }
            }
            Ok((other, _)) => {
                report
                    .add_corrupt_object(cid, format!("Expected Commit object, found {:?}", other));
            }
            Err(e) => {
                report.add_corrupt_object(cid, e.to_string());
            }
        }
    }

    // 4. Check index entries
    let index_path = spine_path.join("index");
    if index_path.exists() {
        match Index::load_from_file(&index_path) {
            Ok(index) => {
                for entry in index.iter() {
                    if !store.has_object(&entry.object_id) {
                        report.add_missing_object(entry.object_id);
                    } else {
                        reachable_objects.insert(entry.object_id);
                        match store.read_object_type(&entry.object_id) {
                            Ok(ObjectType::Blob) => {}
                            Ok(other) => {
                                report.add_corrupt_object(
                                    entry.object_id,
                                    format!(
                                        "Index entry '{}' expects Blob, found {:?}",
                                        entry.path, other
                                    ),
                                );
                            }
                            Err(e) => {
                                report.add_corrupt_object(entry.object_id, e.to_string());
                            }
                        }
                    }
                }
            }
            Err(e) => {
                report
                    .index_errors
                    .push(format!("Failed to parse index: {}", e));
            }
        }
    }

    // 5. Identify dangling objects
    for oid in &all_objects {
        if !reachable_objects.contains(oid) {
            report.dangling_objects.push(*oid);
        }
    }

    // 6. Check pending merge state if present
    let merge_state_file = spine_path.join("MERGE_STATE");
    if merge_state_file.exists() {
        match spine_merge::MergeState::load_from_dir(spine_path) {
            Ok(Some(ms)) => {
                if !store.has_object(&ms.base_commit) {
                    report.merge_state_errors.push(format!(
                        "Merge state references missing base_commit: {}",
                        ms.base_commit.to_hex()
                    ));
                }
                if !store.has_object(&ms.ours_commit) {
                    report.merge_state_errors.push(format!(
                        "Merge state references missing ours_commit: {}",
                        ms.ours_commit.to_hex()
                    ));
                }
                if !store.has_object(&ms.theirs_commit) {
                    report.merge_state_errors.push(format!(
                        "Merge state references missing theirs_commit: {}",
                        ms.theirs_commit.to_hex()
                    ));
                }
            }
            Ok(None) => {}
            Err(e) => {
                report
                    .merge_state_errors
                    .push(format!("Corrupt MERGE_STATE: {}", e));
            }
        }
    }

    // 7. Check operation journal integrity
    let journal_dir = spine_path.join("journal");
    if journal_dir.exists() {
        match spine_journal::Journal::new(&journal_dir) {
            Ok(journal) => match journal.list_records() {
                Ok(records) => {
                    report.journal_records_checked = records.len();
                    let mut prev_seq = 0;
                    for r in records {
                        if r.sequence <= prev_seq {
                            report.journal_errors.push((
                                r.id.clone(),
                                format!(
                                    "Non-monotonic sequence number: {} <= {}",
                                    r.sequence, prev_seq
                                ),
                            ));
                        }
                        prev_seq = r.sequence;

                        if let Some(tip) = r.before_state.branch_tip {
                            if !store.has_object(&tip) {
                                report.journal_errors.push((
                                    r.id.clone(),
                                    format!("Before state branch tip missing: {}", tip.to_hex()),
                                ));
                            }
                        }
                        if let Some(after) = &r.after_state {
                            if let Some(tip) = after.branch_tip {
                                if !store.has_object(&tip) {
                                    report.journal_errors.push((
                                        r.id.clone(),
                                        format!(
                                            "After state branch tip missing: {}",
                                            tip.to_hex()
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    report
                        .journal_errors
                        .push(("journal".into(), format!("Failed to read records: {}", e)));
                }
            },
            Err(e) => {
                report
                    .journal_errors
                    .push(("journal".into(), format!("Failed to load journal: {}", e)));
            }
        }
    }

    // 8. Audit pack catalog and active packfiles if present
    let pack_dir = spine_path.join("objects").join("pack");
    let catalog_path = pack_dir.join("catalog.json");
    if catalog_path.exists() {
        match fs::read(&catalog_path) {
            Ok(cat_bytes) if cat_bytes.is_empty() => {
                report
                    .pack_errors
                    .push("Pack catalog exists but is empty".to_string());
            }
            Ok(cat_bytes) => match serde_json::from_slice::<PackCatalog>(&cat_bytes) {
                Ok(catalog) => {
                    if catalog.format_version
                        != spine_object_store::catalog::CATALOG_FORMAT_VERSION
                    {
                        report.pack_errors.push(format!(
                            "Unsupported pack catalog format version: {}",
                            catalog.format_version
                        ));
                    }
                    for meta in &catalog.active_packs {
                        let id = meta.id.as_str();
                        if id.is_empty()
                            || id.contains('/')
                            || id.contains('\\')
                            || id.contains("..")
                            || id.contains('\0')
                        {
                            report.pack_errors.push(format!(
                                "Unsafe pack id in catalog: '{}'",
                                id
                            ));
                            continue;
                        }

                        let spk = pack_dir.join(format!("{}.spk", id));
                        let spidx = pack_dir.join(format!("{}.spidx", id));
                        if !spk.exists() {
                            report.invalid_refs.push((
                                format!("pack:{}", id),
                                "Missing .spk file".to_string(),
                            ));
                        }
                        if !spidx.exists() {
                            report.invalid_refs.push((
                                format!("pack:{}", id),
                                "Missing .spidx file".to_string(),
                            ));
                        }

                        let mut pack_count: Option<u32> = None;
                        let mut pack_ids: Option<Vec<ObjectId>> = None;
                        if spk.exists() {
                            match PackReader::open(&spk) {
                                Ok(mut reader) => match reader.verify_integrity() {
                                    Ok(count) => {
                                        pack_count = Some(count);
                                        if count != meta.object_count {
                                            report.pack_errors.push(format!(
                                                "Pack '{}' object count mismatch: catalog declares {}, pack contains {}",
                                                id, meta.object_count, count
                                            ));
                                        }
                                        match reader.scan_index_entries() {
                                            Ok(entries) => {
                                                pack_ids =
                                                    Some(entries.into_iter().map(|e| e.id).collect());
                                            }
                                            Err(e) => {
                                                report.pack_errors.push(format!(
                                                    "Pack '{}' entry scan failed: {}",
                                                    id, e
                                                ));
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        report.pack_errors.push(format!(
                                            "Pack '{}' integrity verification failed: {}",
                                            id, e
                                        ));
                                    }
                                },
                                Err(e) => {
                                    report.pack_errors.push(format!(
                                        "Pack '{}' failed to open: {}",
                                        id, e
                                    ));
                                }
                            }
                        }

                        let mut index_count: Option<u32> = None;
                        let mut index_ids: Option<Vec<ObjectId>> = None;
                        if spidx.exists() {
                            match PackIndexReader::open(&spidx) {
                                Ok(index) => match index.verify_integrity() {
                                    Ok(()) => {
                                        let count = index.object_count();
                                        index_count = Some(count);
                                        index_ids = Some(index.object_ids().to_vec());
                                        if count != meta.object_count {
                                            report.pack_errors.push(format!(
                                                "Index '{}' object count mismatch: catalog declares {}, index contains {}",
                                                id, meta.object_count, count
                                            ));
                                        }
                                    }
                                    Err(e) => {
                                        report.pack_errors.push(format!(
                                            "Index '{}' integrity verification failed: {}",
                                            id, e
                                        ));
                                    }
                                },
                                Err(e) => {
                                    report.pack_errors.push(format!(
                                        "Index '{}' failed to open: {}",
                                        id, e
                                    ));
                                }
                            }
                        }

                        if let (Some(pack_n), Some(index_n)) = (pack_count, index_count) {
                            if pack_n != index_n {
                                report.pack_errors.push(format!(
                                    "Pack '{}' and its index disagree on object count: pack {}, index {}",
                                    id, pack_n, index_n
                                ));
                            }
                        }
                        if let (Some(mut pack_ids), Some(mut index_ids)) = (pack_ids, index_ids) {
                            pack_ids.sort();
                            index_ids.sort();
                            if pack_ids != index_ids {
                                report.pack_errors.push(format!(
                                    "Pack '{}' and its index contain different object IDs",
                                    id
                                ));
                            }
                        }
                    }
                }
                Err(e) => {
                    report.pack_errors.push(format!(
                        "Failed to parse pack catalog {}: {}",
                        catalog_path.display(),
                        e
                    ));
                }
            },
            Err(e) => {
                report.pack_errors.push(format!(
                    "Failed to read pack catalog {}: {}",
                    catalog_path.display(),
                    e
                ));
            }
        }
    }

    Ok(report)
}

fn scan_refs_recursive(
    base: &Path,
    current: &Path,
    report: &mut FsckReport,
    ref_commits: &mut Vec<ObjectId>,
) -> Result<(), IntegrityError> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            report.refs_checked += 1;
            let ref_name = path
                .strip_prefix(base)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            report.invalid_refs.push((
                ref_name,
                "Symbolic link is not a valid reference entry".to_string(),
            ));
            continue;
        }
        if file_type.is_dir() {
            scan_refs_recursive(base, &path, report, ref_commits)?;
        } else if file_type.is_file() {
            report.refs_checked += 1;
            let ref_name = path
                .strip_prefix(base)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();

            match fs::read_to_string(&path) {
                Ok(raw) => {
                    let content = raw.trim().to_string();
                    match ObjectId::from_hex(&content) {
                        Ok(oid) => {
                            ref_commits.push(oid);
                        }
                        Err(_) => {
                            report.invalid_refs.push((
                                ref_name,
                                format!("Reference contains invalid hash '{}'", content),
                            ));
                        }
                    }
                }
                Err(e) => {
                    report.invalid_refs.push((
                        ref_name,
                        format!("Failed to read reference: {}", e),
                    ));
                }
            }
        } else {
            report.refs_checked += 1;
            let ref_name = path
                .strip_prefix(base)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            report.invalid_refs.push((
                ref_name,
                "Unsupported non-regular reference entry".to_string(),
            ));
        }
    }
    Ok(())
}

fn check_tree<S: ObjectStore>(
    store: &S,
    tree_id: &ObjectId,
    reachable: &mut HashSet<ObjectId>,
    visited_trees: &mut HashSet<ObjectId>,
    report: &mut FsckReport,
) -> Result<(), IntegrityError> {
    if !visited_trees.insert(*tree_id) {
        return Ok(());
    }
    reachable.insert(*tree_id);

    if !store.has_object(tree_id) {
        report.add_missing_object(*tree_id);
        return Ok(());
    }

    match store.read_object(tree_id) {
        Ok((ObjectType::Tree, payload)) => match deserialize_tree(&payload) {
            Ok(entries) => {
                for entry in entries {
                    reachable.insert(entry.object_id);
                    if !store.has_object(&entry.object_id) {
                        report.add_missing_object(entry.object_id);
                    } else if entry.mode == FileMode::Directory {
                        check_tree(store, &entry.object_id, reachable, visited_trees, report)?;
                    } else {
                        match store.read_object_type(&entry.object_id) {
                            Ok(ObjectType::Blob) => {}
                            Ok(other) => {
                                report.add_corrupt_object(
                                    entry.object_id,
                                    format!(
                                        "Tree entry '{}' expects Blob, found {:?}",
                                        entry.name, other
                                    ),
                                );
                            }
                            Err(e) => {
                                report.add_corrupt_object(entry.object_id, e.to_string());
                            }
                        }
                    }
                }
            }
            Err(e) => {
                report.add_corrupt_object(*tree_id, e.to_string());
            }
        },
        Ok((other, _)) => {
            report.add_corrupt_object(*tree_id, format!("Expected Tree object, found {:?}", other));
        }
        Err(e) => {
            report.add_corrupt_object(*tree_id, e.to_string());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spine_core::{AnnotatedTag, Commit, HashAlgorithm, TreeEntry};
    use spine_format::{serialize_annotated_tag, serialize_commit, serialize_tree};
    use spine_merge::MergeState;
    use spine_object_store::catalog::PackCatalog;
    use spine_object_store::{
        catalog::PackMetadata,
        FileSystemObjectStore,
    };

    #[test]
    fn test_fsck_annotated_tag_is_healthy() {
        let root = std::env::temp_dir().join(format!("spine_fsck_tag_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();
        fs::create_dir_all(spine_dir.join("refs").join("tags")).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store.write_object(ObjectType::Blob, b"hello\n").unwrap();
        let tree_bytes = serialize_tree(&[TreeEntry {
            mode: FileMode::Regular,
            name: "hello.txt".to_string(),
            object_id: blob_id,
        }]);
        let tree_id = store.write_object(ObjectType::Tree, &tree_bytes).unwrap();
        let commit = Commit::new_simple(
            tree_id,
            vec![],
            "Alice".to_string(),
            "alice@example.com".to_string(),
            1,
            "init".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        let tag = AnnotatedTag::new(
            commit_id,
            ObjectType::Commit,
            "v1.0.0".to_string(),
            "Alice".to_string(),
            "alice@example.com".to_string(),
            2,
            "release".to_string(),
        );
        let tag_id = store
            .write_object(ObjectType::Tag, &serialize_annotated_tag(&tag))
            .unwrap();

        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            format!("{}\n", commit_id.to_hex()),
        )
        .unwrap();
        fs::write(
            spine_dir.join("refs").join("tags").join("v1.0.0"),
            format!("{}\n", tag_id.to_hex()),
        )
        .unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(report.is_healthy(), "expected healthy fsck, got {:?}", report);
        assert!(report.dangling_objects.is_empty());
    }

    #[test]
    fn test_fsck_reports_corrupt_index() {
        let root = std::env::temp_dir().join(format!("spine_fsck_idx_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store.write_object(ObjectType::Blob, b"x\n").unwrap();
        let tree_id = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "x.txt".to_string(),
                    object_id: blob_id,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree_id,
            vec![],
            "A".to_string(),
            "a@b.c".to_string(),
            1,
            "m".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            format!("{}\n", commit_id.to_hex()),
        )
        .unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        // Corrupt the index file with garbage bytes.
        fs::write(spine_dir.join("index"), b"not a valid index payload").unwrap();

        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(!report.is_healthy());
        assert_eq!(report.index_errors.len(), 1);
        assert!(report.index_errors[0].contains("Failed to parse index"));
    }

    #[test]
    fn test_fsck_reports_pack_catalog_parse_error_and_missing_pack_files() {
        let root = std::env::temp_dir().join(format!("spine_fsck_pack_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();
        let pack_dir = spine_dir.join("objects").join("pack");
        fs::create_dir_all(&pack_dir).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();

        // Unparseable catalog.
        fs::write(pack_dir.join("catalog.json"), "{ not json").unwrap();
        let report = run_fsck(&spine_dir, &store).unwrap();
        assert!(!report.is_healthy());
        assert!(
            report
                .pack_errors
                .iter()
                .any(|e| e.contains("Failed to parse pack catalog"))
        );

        // Parseable catalog referencing missing pack/index files.
        let catalog = PackCatalog {
            format_version: spine_object_store::catalog::CATALOG_FORMAT_VERSION,
            generation: 1,
            active_packs: vec![PackMetadata {
                id: "deadbeef".to_string(),
                object_count: 1,
                pack_size_bytes: 10,
                index_size_bytes: 10,
                pack_checksum: "00".to_string(),
                created_at_nanos: 0,
            }],
            total_objects: 1,
            updated_at_nanos: 0,
        };
        catalog.save_atomic(&pack_dir).unwrap();
        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(!report.is_healthy());
        assert!(
            report
                .invalid_refs
                .iter()
                .any(|(n, _)| n == "pack:deadbeef")
        );
        assert!(report
            .invalid_refs
            .iter()
            .any(|(_, e)| e.contains("Missing .spk file")));
        assert!(report
            .invalid_refs
            .iter()
            .any(|(_, e)| e.contains("Missing .spidx file")));
    }

    #[test]
    fn test_fsck_detects_tree_entry_pointing_at_non_blob() {
        let root = std::env::temp_dir().join(format!("spine_fsck_tree_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store.write_object(ObjectType::Blob, b"leaf\n").unwrap();
        // A well-formed subtree, and a root tree whose entry wrongly claims Regular
        // mode while pointing at that subtree object.
        let subtree_id = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "leaf.txt".to_string(),
                    object_id: blob_id,
                }]),
            )
            .unwrap();
        let root_tree_id = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "dir".to_string(),
                    object_id: subtree_id,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            root_tree_id,
            vec![],
            "A".to_string(),
            "a@b.c".to_string(),
            1,
            "m".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            format!("{}\n", commit_id.to_hex()),
        )
        .unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(!report.is_healthy());
        assert!(report
            .corrupt_objects
            .iter()
            .any(|(oid, err)| *oid == subtree_id && err.contains("expects Blob")));
    }

    #[test]
    fn test_fsck_detects_merge_state_with_missing_base_commit() {
        let root = std::env::temp_dir().join(format!("spine_fsck_ms_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store.write_object(ObjectType::Blob, b"x\n").unwrap();
        let tree_id = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "x.txt".to_string(),
                    object_id: blob_id,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree_id,
            vec![],
            "A".to_string(),
            "a@b.c".to_string(),
            1,
            "m".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            format!("{}\n", commit_id.to_hex()),
        )
        .unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let missing = ObjectId::from_bytes([0xAB; 32]);
        let state = spine_merge::MergeState {
            source_branch: "feature".to_string(),
            target_branch: "main".to_string(),
            base_commit: missing,
            ours_commit: commit_id,
            theirs_commit: commit_id,
            conflicts: vec![],
            resolved_paths: Default::default(),
            timestamp_nanos: 0,
        };
        state.save_to_dir(&spine_dir).unwrap();

        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(!report.is_healthy());
        assert_eq!(report.merge_state_errors.len(), 1);
        assert!(report.merge_state_errors[0].contains("missing base_commit"));
    }

    #[test]
    fn test_fsck_detects_journal_after_state_missing_tip() {
        let root = std::env::temp_dir().join(format!("spine_fsck_jrnl_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let spine_dir = root.join(".spine");
        fs::create_dir_all(spine_dir.join("refs").join("heads")).unwrap();

        let store = FileSystemObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store.write_object(ObjectType::Blob, b"x\n").unwrap();
        let tree_id = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "x.txt".to_string(),
                    object_id: blob_id,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree_id,
            vec![],
            "A".to_string(),
            "a@b.c".to_string(),
            1,
            "m".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        fs::write(
            spine_dir.join("refs").join("heads").join("main"),
            format!("{}\n", commit_id.to_hex()),
        )
        .unwrap();
        fs::write(spine_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let missing = ObjectId::from_bytes([0xCD; 32]);
        let record = format!(
            r#"{{
  "sequence": 1,
  "id": "00000000-0000-0000-0000-000000000001",
  "timestamp_nanos": 1730000000000000000,
  "kind": "Commit",
  "description": "Committed",
  "status": "Committed",
  "before_state": {{
    "head_ref": "refs/heads/main",
    "branch_name": "main",
    "branch_tip": null,
    "index_checksum": "none",
    "tree_id": null
  }},
  "after_state": {{
    "head_ref": "refs/heads/main",
    "branch_name": "main",
    "branch_tip": "{}",
    "index_checksum": "none",
    "tree_id": null
  }},
  "target_tx_id": null,
  "abort_reason": null
}}"#,
            missing.to_hex()
        );
        let records_dir = spine_dir.join("journal").join("records");
        fs::create_dir_all(&records_dir).unwrap();
        fs::write(
            records_dir.join("00000001-00000000-0000-0000-000000000001.json"),
            record,
        )
        .unwrap();

        let report = run_fsck(&spine_dir, &store).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(!report.is_healthy());
        assert_eq!(report.journal_records_checked, 1);
        assert!(
            report
                .journal_errors
                .iter()
                .any(|(_, e)| e.contains("After state branch tip missing"))
        );
    }
}

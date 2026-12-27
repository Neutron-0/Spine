use crate::{get_commit, HistoryError};
use serde::{Deserialize, Serialize};
use spine_core::{FileMode, ObjectId, ObjectType};
use spine_diff::{compute_line_diff, DiffOp};
use spine_object_store::{ObjectStore, ObjectStoreError};
use std::collections::{HashMap, HashSet, VecDeque};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum BlameError {
    #[error("File not found in revision: {0}")]
    FileNotFound(String),
    #[error("Cannot run blame on binary file: {0}")]
    BinaryFile(String),
    #[error("History error: {0}")]
    History(#[from] HistoryError),
    #[error("Object store error: {0}")]
    ObjectStore(#[from] ObjectStoreError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    pub line_number: usize,
    pub commit_id: ObjectId,
    pub author_name: String,
    pub author_email: String,
    pub timestamp_nanos: i64,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameResult {
    pub path: String,
    pub commit_id: ObjectId,
    pub lines: Vec<BlameLine>,
}

/// Finds a file's blob `ObjectId` given a root tree `ObjectId` and path.
pub fn find_path_in_tree<S: ObjectStore>(
    store: &S,
    tree_id: &ObjectId,
    path: &str,
) -> Result<Option<ObjectId>, HistoryError> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Ok(Some(*tree_id));
    }

    let mut current_tree_id = *tree_id;
    for (i, part) in parts.iter().enumerate() {
        let (obj_type, payload) = store.read_object(&current_tree_id).map_err(|e| match e {
            ObjectStoreError::NotFound(oid) => {
                HistoryError::ObjectStore(ObjectStoreError::NotFound(oid))
            }
            other => HistoryError::ObjectStore(other),
        })?;
        if obj_type != ObjectType::Tree {
            return Ok(None);
        }
        let entries = spine_format::deserialize_tree(&payload)?;
        let matched = entries.into_iter().find(|e| &e.name == part);
        match matched {
            Some(entry) => {
                if i == parts.len() - 1 {
                    return Ok(Some(entry.object_id));
                } else if entry.mode == FileMode::Directory {
                    current_tree_id = entry.object_id;
                } else {
                    return Ok(None);
                }
            }
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Computes line-by-line blame attribution for a path at the given commit revision.
pub fn compute_blame<S: ObjectStore>(
    store: &S,
    target_commit_id: &ObjectId,
    path: &str,
) -> Result<BlameResult, BlameError> {
    let start_commit = get_commit(store, target_commit_id)?;
    let start_blob_id = find_path_in_tree(store, &start_commit.root_tree, path)?
        .ok_or_else(|| BlameError::FileNotFound(path.to_string()))?;

    let (_, start_blob_bytes) = store.read_object(&start_blob_id)?;
    if start_blob_bytes.iter().take(8000).any(|&b| b == 0) {
        return Err(BlameError::BinaryFile(path.to_string()));
    }
    let file_text = String::from_utf8_lossy(&start_blob_bytes).to_string();
    let lines: Vec<String> = file_text.lines().map(String::from).collect();

    if lines.is_empty() {
        return Ok(BlameResult {
            path: path.to_string(),
            commit_id: *target_commit_id,
            lines: Vec::new(),
        });
    }

    // Line indices 0..N are initially attributed to target_commit_id.
    let mut line_commits: Vec<ObjectId> = vec![*target_commit_id; lines.len()];

    // For each queued commit, map its own file line indices to the corresponding target
    // line indices. File layouts change between commits, so parent line indices cannot be
    // matched directly against target line indices.
    let mut pending: HashMap<ObjectId, HashMap<usize, Vec<usize>>> = HashMap::new();
    let mut target_map = HashMap::new();
    for idx in 0..lines.len() {
        target_map.insert(idx, vec![idx]);
    }
    pending.insert(*target_commit_id, target_map);

    // Commits that currently own at least one line and need their parents inspected.
    let mut queue = VecDeque::new();
    let mut scheduled = HashSet::new();
    queue.push_back(*target_commit_id);
    scheduled.insert(*target_commit_id);

    // Cache of file text per commit to avoid re-reading and re-diffing
    let mut commit_text_cache: HashMap<ObjectId, Option<String>> = HashMap::new();
    commit_text_cache.insert(*target_commit_id, Some(file_text));

    while let Some(current_commit_id) = queue.pop_front() {
        scheduled.remove(&current_commit_id);
        let Some(current_line_map) = pending.remove(&current_commit_id) else {
            continue;
        };
        if current_line_map.is_empty() {
            continue;
        }

        let current_commit = get_commit(store, &current_commit_id)?;
        if current_commit.parents.is_empty() {
            // Root commit; cannot pass lines further back
            continue;
        }

        let current_text = match commit_text_cache.get(&current_commit_id) {
            Some(Some(t)) => t.clone(),
            Some(None) => continue,
            None => {
                if let Some(bid) = find_path_in_tree(store, &current_commit.root_tree, path)? {
                    let (_, bytes) = store.read_object(&bid)?;
                    let t = String::from_utf8_lossy(&bytes).to_string();
                    commit_text_cache.insert(current_commit_id, Some(t.clone()));
                    t
                } else {
                    commit_text_cache.insert(current_commit_id, None);
                    continue;
                }
            }
        };

        // Try to pass blame to parents (checking primary parent first)
        for parent_id in &current_commit.parents {
            let parent_commit = get_commit(store, parent_id)?;
            let parent_blob_id = find_path_in_tree(store, &parent_commit.root_tree, path)?;

            let Some(p_blob_id) = parent_blob_id else {
                continue; // File did not exist in this parent
            };

            let parent_text = match commit_text_cache.get(parent_id) {
                Some(Some(t)) => t.clone(),
                Some(None) => continue,
                None => {
                    let (_, bytes) = store.read_object(&p_blob_id)?;
                    let t = String::from_utf8_lossy(&bytes).to_string();
                    commit_text_cache.insert(*parent_id, Some(t.clone()));
                    t
                }
            };

            let mut passed: Vec<(usize, usize)> = Vec::new();

            if parent_text == current_text {
                // Fast path: identical content, so line indices are unchanged
                for (&current_line_idx, target_indices) in &current_line_map {
                    for &target_line_idx in target_indices {
                        if line_commits[target_line_idx] == current_commit_id {
                            line_commits[target_line_idx] = *parent_id;
                            passed.push((current_line_idx, target_line_idx));
                        }
                    }
                }
            } else {
                // Line-by-line diff between parent_text and current_text
                let ops = compute_line_diff(&parent_text, &current_text);
                let mut current_line_idx = 0usize;
                let mut parent_line_idx = 0usize;

                for op in ops {
                    match op {
                        DiffOp::Context(_) => {
                            // This line existed unchanged in both parent and current
                            if let Some(target_indices) = current_line_map.get(&current_line_idx) {
                                for &target_line_idx in target_indices {
                                    if line_commits[target_line_idx] == current_commit_id {
                                        line_commits[target_line_idx] = *parent_id;
                                        passed.push((parent_line_idx, target_line_idx));
                                    }
                                }
                            }
                            current_line_idx += 1;
                            parent_line_idx += 1;
                        }
                        DiffOp::Addition(_) => {
                            // Introduced in current; keep current
                            current_line_idx += 1;
                        }
                        DiffOp::Deletion(_) => {
                            // Present in parent, deleted in current; ignored
                            parent_line_idx += 1;
                        }
                    }
                }
            }

            if !passed.is_empty() {
                let parent_entry = pending.entry(*parent_id).or_default();
                for (parent_line_idx, target_line_idx) in passed {
                    let target_indices = parent_entry.entry(parent_line_idx).or_default();
                    if !target_indices.contains(&target_line_idx) {
                        target_indices.push(target_line_idx);
                    }
                }
                if scheduled.insert(*parent_id) {
                    queue.push_back(*parent_id);
                }
            }
        }
    }

    // Resolve author metadata for each commit
    let mut commit_metadata = HashMap::new();
    let distinct_commits: HashSet<ObjectId> = line_commits.iter().copied().collect();
    for cid in distinct_commits {
        if let Ok(c) = get_commit(store, &cid) {
            commit_metadata.insert(cid, (c.author_name, c.author_email, c.timestamp_nanos));
        }
    }

    let mut blame_lines = Vec::with_capacity(lines.len());
    for (idx, content) in lines.into_iter().enumerate() {
        let cid = line_commits[idx];
        let (name, email, ts) = commit_metadata
            .get(&cid)
            .cloned()
            .unwrap_or_else(|| ("Unknown".into(), "unknown@spine.org".into(), 0));

        blame_lines.push(BlameLine {
            line_number: idx + 1,
            commit_id: cid,
            author_name: name,
            author_email: email,
            timestamp_nanos: ts,
            content,
        });
    }

    Ok(BlameResult {
        path: path.to_string(),
        commit_id: *target_commit_id,
        lines: blame_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use spine_core::{Commit, HashAlgorithm, TreeEntry};
    use spine_format::{serialize_commit, serialize_tree};
    use spine_object_store::FileSystemObjectStore;

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_repo(name: &str) -> (TempDirGuard, FileSystemObjectStore) {
        let dir = std::env::temp_dir().join(format!(
            "spine-blame-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let guard = TempDirGuard(dir.clone());
        let store = FileSystemObjectStore::new(&dir, HashAlgorithm::Blake3, 3).unwrap();
        (guard, store)
    }

    fn commit_file(
        store: &FileSystemObjectStore,
        author: &str,
        content: &str,
        parents: Vec<ObjectId>,
        timestamp: i64,
    ) -> ObjectId {
        let blob_id = store
            .write_object(ObjectType::Blob, content.as_bytes())
            .unwrap();
        let tree_bytes = serialize_tree(&[TreeEntry {
            mode: FileMode::Regular,
            name: "file.txt".into(),
            object_id: blob_id,
        }]);
        let tree_id = store.write_object(ObjectType::Tree, &tree_bytes).unwrap();
        let commit = Commit::new_simple(
            tree_id,
            parents,
            author.into(),
            format!("{}@spine.local", author),
            timestamp,
            format!("commit by {}", author),
        );
        store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap()
    }

    #[test]
    fn test_compute_blame_intermediate_line_count_change() {
        let (_guard, store) = test_repo("line-count");
        let g = commit_file(&store, "root", "a\nb\nc\n", vec![], 1);
        let p = commit_file(&store, "parent", "a\nB\nc\n", vec![g], 2);
        let t = commit_file(&store, "target", "a\nB\n", vec![p], 3);

        let blame = compute_blame(&store, &t, "file.txt").unwrap();
        let authors: Vec<&str> = blame
            .lines
            .iter()
            .map(|line| line.author_name.as_str())
            .collect();
        assert_eq!(authors, vec!["root", "parent"]);
        assert_eq!(blame.lines[0].content, "a");
        assert_eq!(blame.lines[1].content, "B");
    }

    #[test]
    fn test_compute_blame_tracks_lines_across_insertions() {
        let (_guard, store) = test_repo("insertions");
        let g = commit_file(&store, "root", "a\nb\n", vec![], 1);
        let p = commit_file(&store, "parent", "a\nB\n", vec![g], 2);
        let t = commit_file(&store, "target", "top\na\nB\n", vec![p], 3);

        let blame = compute_blame(&store, &t, "file.txt").unwrap();
        let authors: Vec<&str> = blame
            .lines
            .iter()
            .map(|line| line.author_name.as_str())
            .collect();
        assert_eq!(authors, vec!["target", "root", "parent"]);
    }

    #[test]
    fn test_compute_blame_attributes_merge_lines_to_each_parent() {
        let (_guard, store) = test_repo("merge");
        let g = commit_file(&store, "root", "a\nb\n", vec![], 1);
        let p1 = commit_file(&store, "ours", "A\nb\n", vec![g], 2);
        let p2 = commit_file(&store, "theirs", "a\nB\n", vec![g], 2);
        let m = commit_file(&store, "merge", "A\nB\n", vec![p1, p2], 3);

        let blame = compute_blame(&store, &m, "file.txt").unwrap();
        let authors: Vec<&str> = blame
            .lines
            .iter()
            .map(|line| line.author_name.as_str())
            .collect();
        assert_eq!(authors, vec!["ours", "theirs"]);
    }

    #[test]
    fn test_compute_blame_rejects_binary_file() {
        let dir = std::env::temp_dir().join(format!("spine-blame-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _guard = TempDirGuard(dir.clone());
        let store = FileSystemObjectStore::new(&dir, HashAlgorithm::Blake3, 3).unwrap();
        let blob_id = store
            .write_object(ObjectType::Blob, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
            .unwrap();
        let tree_bytes = serialize_tree(&[TreeEntry {
            mode: FileMode::Regular,
            name: "image.png".into(),
            object_id: blob_id,
        }]);
        let tree_id = store.write_object(ObjectType::Tree, &tree_bytes).unwrap();
        let commit = Commit::new_simple(
            tree_id,
            vec![],
            "tester".into(),
            "tester@spine.local".into(),
            1,
            "add binary".into(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();

        let err = compute_blame(&store, &commit_id, "image.png").unwrap_err();
        assert!(matches!(err, BlameError::BinaryFile(ref p) if p == "image.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

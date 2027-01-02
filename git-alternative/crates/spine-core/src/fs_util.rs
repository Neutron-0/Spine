//! Filesystem utilities for atomic writes, durable synchronization,
//! and Windows file-lock resilient replacements.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use uuid::Uuid;

/// Atomically writes content to a file via a temporary file and atomic rename.
/// Flushes and syncs data to physical storage before replacing the target.
pub fn atomic_write_file(path: &Path, content: &[u8]) -> io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent.exists() {
        fs::create_dir_all(parent)?;
    }

    let temp_name = format!(
        ".tmp-{}-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        Uuid::new_v4()
    );
    let temp_path = parent.join(temp_name);

    let write_res = (|| {
        let mut file = File::create(&temp_path)?;
        file.write_all(content)?;
        file.sync_all()
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&temp_path);
        return Err(e);
    }

    atomic_replace_file(&temp_path, path)
}

/// Atomically replaces `dest` with `src`.
/// On Windows, if `dest` exists and is held by a transient read lock,
/// retries with backoff before falling back to explicit removal.
pub fn atomic_replace_file(src: &Path, dest: &Path) -> io::Result<()> {
    if let Err(mut last_err) = fs::rename(src, dest) {
        #[cfg(windows)]
        {
            // Retry briefly for transient AV/indexer/reader locks on Windows before fallback
            for delay_ms in [5u64, 15, 30] {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                match fs::rename(src, dest) {
                    Ok(()) => return Ok(()),
                    Err(err) => last_err = err,
                }
            }
            if dest.exists() {
                let _ = fs::remove_file(dest);
                if fs::rename(src, dest).is_ok() {
                    return Ok(());
                }
            }
        }
        // If still failing, clean up temporary source and return error
        let _ = fs::remove_file(src);
        return Err(last_err);
    }

    #[cfg(unix)]
    {
        // On POSIX systems, fsync the parent directory to persist the directory entry
        if let Some(parent) = dest.parent() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
    }

    Ok(())
}

/// Recursively removes empty parent directories up to (but not including) `root`.
pub fn clean_empty_parent_dirs(root: &Path, rel_file_path: &str) -> io::Result<()> {
    let mut current = root.join(rel_file_path);
    while let Some(parent) = current.parent() {
        if parent == root || !parent.starts_with(root) {
            break;
        }
        match fs::read_dir(parent) {
            Ok(mut entries) => {
                if entries.next().is_none() {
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
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "spine_core_{}_{}_{}",
            name,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn test_atomic_write_replaces_existing_without_leftover_tmp() {
        let dir = unique_temp_dir("atomic_write");
        let target = dir.join("nested").join("state.dat");

        atomic_write_file(&target, b"v1").expect("write v1");
        assert_eq!(fs::read(&target).expect("read v1"), b"v1");

        atomic_write_file(&target, b"v2").expect("write v2");
        assert_eq!(fs::read(&target).expect("read v2"), b"v2");

        for entry in fs::read_dir(target.parent().unwrap()).expect("read_dir") {
            let name = entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string();
            assert!(!name.starts_with(".tmp-"), "Leftover temp file: {}", name);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_clean_empty_parent_dirs_stops_at_root() {
        let dir = unique_temp_dir("clean_parents");
        let file = dir.join("a").join("b").join("c.txt");
        fs::create_dir_all(file.parent().unwrap()).expect("mkdir");
        fs::write(&file, b"hello").expect("write");
        fs::remove_file(&file).expect("remove file");

        clean_empty_parent_dirs(&dir, "a/b/c.txt").expect("clean");
        assert!(dir.exists(), "root dir must remain");
        assert!(!dir.join("a").exists(), "empty parent dirs must be removed");

        let _ = fs::remove_dir_all(&dir);
    }
}

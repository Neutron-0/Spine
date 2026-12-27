//! # spine-index
//!
//! Binary staging manifest and fast filesystem stat cache for Spine repositories.

use blake3::Hasher;
use spine_core::{FileMode, ObjectId};
use std::collections::BTreeMap;
use std::convert::TryInto;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use thiserror::Error;

pub const INDEX_MAGIC: &[u8; 8] = b"SPININDX";
pub const INDEX_VERSION: u16 = 1;

#[derive(Error, Debug)]
pub enum IndexError {
    #[error("Buffer too short: expected {expected}, found {actual}")]
    BufferTooShort { expected: usize, actual: usize },
    #[error("Invalid index magic identifier")]
    InvalidMagic,
    #[error("Unsupported index version: {0}")]
    UnsupportedVersion(u16),
    #[error("Index checksum mismatch: file corrupted")]
    ChecksumMismatch,
    #[error("Invalid UTF-8 in index path: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
    #[error("Index contains too many entries to serialize: {0}")]
    TooManyEntries(usize),
    #[error("Index path too long to serialize: {actual} bytes (maximum {max})")]
    PathTooLong { max: usize, actual: usize },
    #[error("Invalid stage status byte in index: {0}")]
    InvalidStageStatus(u8),
    #[error("Duplicate index entry path: {0}")]
    DuplicatePath(String),
    #[error("Index contains trailing bytes after entries: expected {expected} content bytes, found {actual}")]
    TrailingBytes { expected: usize, actual: usize },
    #[error("Core error: {0}")]
    Core(#[from] spine_core::CoreError),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StageStatus {
    Clean = 0,
    Staged = 1,
    Deleted = 2,
}

impl StageStatus {
    pub fn from_u8(val: u8) -> Result<Self, IndexError> {
        match val {
            0 => Ok(Self::Clean),
            1 => Ok(Self::Staged),
            2 => Ok(Self::Deleted),
            _ => Err(IndexError::InvalidStageStatus(val)),
        }
    }
}

/// A cached file record in the staging index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub path: String,
    pub mode: FileMode,
    pub file_size: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: u32,
    pub inode: u64,
    pub object_id: ObjectId,
    pub stage_status: StageStatus,
}

/// In-memory representation of the binary index (`.spine/index`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Index {
    entries: BTreeMap<String, IndexEntry>,
}

impl Index {
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    pub fn add_or_update(&mut self, entry: IndexEntry) {
        self.entries.insert(entry.path.clone(), entry);
    }

    pub fn remove(&mut self, path: &str) -> Option<IndexEntry> {
        self.entries.remove(path)
    }

    pub fn get(&self, path: &str) -> Option<&IndexEntry> {
        self.entries.get(path)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &IndexEntry> {
        self.entries.values()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Serializes index entries into canonical binary format with a trailing BLAKE3 checksum.
    pub fn serialize(&self) -> Result<Vec<u8>, IndexError> {
        let entry_count = u32::try_from(self.entries.len())
            .map_err(|_| IndexError::TooManyEntries(self.entries.len()))?;
        let mut buf = Vec::with_capacity(
            14usize
                .saturating_add(self.entries.len().saturating_mul(88))
                .saturating_add(32),
        );
        buf.extend_from_slice(INDEX_MAGIC);
        buf.extend_from_slice(&INDEX_VERSION.to_le_bytes());
        buf.extend_from_slice(&entry_count.to_le_bytes());

        for entry in self.entries.values() {
            let path_bytes = entry.path.as_bytes();
            let path_len =
                u16::try_from(path_bytes.len()).map_err(|_| IndexError::PathTooLong {
                    max: u16::MAX as usize,
                    actual: path_bytes.len(),
                })?;
            buf.extend_from_slice(&path_len.to_le_bytes());
            buf.extend_from_slice(path_bytes);
            buf.extend_from_slice(&entry.mode.as_u32().to_le_bytes());
            buf.extend_from_slice(&entry.file_size.to_le_bytes());
            buf.extend_from_slice(&entry.mtime_secs.to_le_bytes());
            buf.extend_from_slice(&entry.mtime_nanos.to_le_bytes());
            buf.extend_from_slice(&entry.inode.to_le_bytes());
            buf.extend_from_slice(entry.object_id.as_bytes());
            buf.push(entry.stage_status as u8);
        }

        // Calculate and append 32-byte BLAKE3 checksum
        let mut hasher = Hasher::new();
        hasher.update(&buf);
        let hash = hasher.finalize();
        buf.extend_from_slice(hash.as_bytes());

        Ok(buf)
    }

    /// Deserializes a binary index buffer, verifying the trailing cryptographic checksum.
    pub fn deserialize(buf: &[u8]) -> Result<Self, IndexError> {
        if buf.len() < 8 + 2 + 4 + 32 {
            return Err(IndexError::BufferTooShort {
                expected: 46,
                actual: buf.len(),
            });
        }

        let content_len = buf.len() - 32;
        let content_slice = &buf[..content_len];
        let checksum_slice = &buf[content_len..];

        let mut hasher = Hasher::new();
        hasher.update(content_slice);
        let expected_hash = hasher.finalize();
        if expected_hash.as_bytes() != checksum_slice {
            return Err(IndexError::ChecksumMismatch);
        }

        if &content_slice[0..8] != INDEX_MAGIC {
            return Err(IndexError::InvalidMagic);
        }

        let version = u16::from_le_bytes(content_slice[8..10].try_into().unwrap());
        if version != INDEX_VERSION {
            return Err(IndexError::UnsupportedVersion(version));
        }

        let count = u32::from_le_bytes(content_slice[10..14].try_into().unwrap()) as usize;
        let mut cursor = 14;
        let mut entries = BTreeMap::new();

        for _ in 0..count {
            if cursor + 2 > content_len {
                return Err(IndexError::BufferTooShort {
                    expected: cursor + 2,
                    actual: content_len,
                });
            }
            let path_len =
                u16::from_le_bytes(content_slice[cursor..cursor + 2].try_into().unwrap()) as usize;
            cursor += 2;

            if cursor + path_len + 4 + 8 + 8 + 4 + 8 + 32 + 1 > content_len {
                return Err(IndexError::BufferTooShort {
                    expected: cursor + path_len + 65,
                    actual: content_len,
                });
            }

            let path = String::from_utf8(content_slice[cursor..cursor + path_len].to_vec())?;
            cursor += path_len;

            let mode_raw =
                u32::from_le_bytes(content_slice[cursor..cursor + 4].try_into().unwrap());
            cursor += 4;
            let mode = FileMode::from_u32(mode_raw)?;

            let file_size =
                u64::from_le_bytes(content_slice[cursor..cursor + 8].try_into().unwrap());
            cursor += 8;

            let mtime_secs =
                i64::from_le_bytes(content_slice[cursor..cursor + 8].try_into().unwrap());
            cursor += 8;

            let mtime_nanos =
                u32::from_le_bytes(content_slice[cursor..cursor + 4].try_into().unwrap());
            cursor += 4;

            let inode = u64::from_le_bytes(content_slice[cursor..cursor + 8].try_into().unwrap());
            cursor += 8;

            let mut oid_bytes = [0u8; 32];
            oid_bytes.copy_from_slice(&content_slice[cursor..cursor + 32]);
            let object_id = ObjectId::from_bytes(oid_bytes);
            cursor += 32;

            let stage_status = StageStatus::from_u8(content_slice[cursor])?;
            cursor += 1;

            if entries.contains_key(&path) {
                return Err(IndexError::DuplicatePath(path));
            }
            entries.insert(
                path.clone(),
                IndexEntry {
                    path,
                    mode,
                    file_size,
                    mtime_secs,
                    mtime_nanos,
                    inode,
                    object_id,
                    stage_status,
                },
            );
        }

        if cursor != content_len {
            return Err(IndexError::TrailingBytes {
                expected: cursor,
                actual: content_len,
            });
        }

        Ok(Self { entries })
    }

    /// Atomically writes the index to disk using a temporary file.
    pub fn save_to_file<P: AsRef<Path>>(&self, path: P) -> Result<(), IndexError> {
        let data = self.serialize()?;
        spine_core::atomic_write_file(path.as_ref(), &data)?;
        Ok(())
    }

    /// Reads and verifies an index from disk. Returns an empty index if file does not exist.
    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self, IndexError> {
        let p = path.as_ref();
        if !p.exists() {
            return Ok(Self::new());
        }

        let mut f = File::open(p)?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        Self::deserialize(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_index_serialization_and_checksum_roundtrip() {
        let mut index = Index::new();
        index.add_or_update(IndexEntry {
            path: "src/main.rs".into(),
            mode: FileMode::Regular,
            file_size: 1024,
            mtime_secs: 1730000000,
            mtime_nanos: 500,
            inode: 123456,
            object_id: ObjectId::from_bytes([0x42; 32]),
            stage_status: StageStatus::Staged,
        });

        let serialized = index.serialize().unwrap();
        let loaded = Index::deserialize(&serialized).unwrap();
        assert_eq!(index, loaded);
    }

    fn sample_entry(path: &str) -> IndexEntry {
        IndexEntry {
            path: path.into(),
            mode: FileMode::Regular,
            file_size: 10,
            mtime_secs: 100,
            mtime_nanos: 0,
            inode: 1,
            object_id: ObjectId::from_bytes([0x11; 32]),
            stage_status: StageStatus::Clean,
        }
    }

    fn with_valid_checksum(mut content: Vec<u8>) -> Vec<u8> {
        let hash = blake3::hash(&content);
        content.extend_from_slice(hash.as_bytes());
        content
    }

    #[test]
    fn test_serialize_rejects_oversized_path() {
        let mut index = Index::new();
        index.add_or_update(sample_entry(&"x".repeat(u16::MAX as usize + 1)));
        let err = index.serialize().unwrap_err();
        assert!(matches!(err, IndexError::PathTooLong { .. }));
    }

    #[test]
    fn test_deserialize_rejects_trailing_bytes() {
        let mut index = Index::new();
        index.add_or_update(sample_entry("a.txt"));
        let mut serialized = index.serialize().unwrap();
        let checksum = serialized.split_off(serialized.len() - 32);
        serialized.push(0xAB);
        serialized.extend_from_slice(&checksum);
        assert!(matches!(
            Index::deserialize(&serialized),
            Err(IndexError::ChecksumMismatch)
        ));

        let mut content = index.serialize().unwrap();
        content.truncate(content.len() - 32);
        content.push(0xAB);
        let valid = with_valid_checksum(content);
        assert!(matches!(
            Index::deserialize(&valid),
            Err(IndexError::TrailingBytes { .. })
        ));
    }

    #[test]
    fn test_deserialize_rejects_invalid_stage_status() {
        let mut index = Index::new();
        index.add_or_update(sample_entry("a.txt"));
        let mut content = index.serialize().unwrap();
        content.truncate(content.len() - 32);
        let status_index = content.len() - 1;
        content[status_index] = 9;
        let crafted = with_valid_checksum(content);
        assert!(matches!(
            Index::deserialize(&crafted),
            Err(IndexError::InvalidStageStatus(9))
        ));
    }

    #[test]
    fn test_deserialize_rejects_duplicate_paths() {
        let mut index = Index::new();
        index.add_or_update(sample_entry("same.txt"));
        let mut content = index.serialize().unwrap();
        content.truncate(content.len() - 32);
        let entry_start = 14;
        let entry = content[entry_start..].to_vec();
        content.extend_from_slice(&entry);
        content[10..14].copy_from_slice(&2u32.to_le_bytes());
        let crafted = with_valid_checksum(content);
        assert!(matches!(
            Index::deserialize(&crafted),
            Err(IndexError::DuplicatePath(path)) if path == "same.txt"
        ));
    }

    #[test]
    fn test_corrupt_index_checksum_fails() {
        let mut index = Index::new();
        index.add_or_update(IndexEntry {
            path: "test.txt".into(),
            mode: FileMode::Regular,
            file_size: 10,
            mtime_secs: 100,
            mtime_nanos: 0,
            inode: 1,
            object_id: ObjectId::from_bytes([0x11; 32]),
            stage_status: StageStatus::Clean,
        });

        let mut data = index.serialize().unwrap();
        // Tamper with content byte
        data[15] ^= 0xff;
        assert!(matches!(
            Index::deserialize(&data),
            Err(IndexError::ChecksumMismatch)
        ));
    }
}

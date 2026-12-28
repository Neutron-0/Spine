//! # ops_sync — Content-addressed HTTPS sync engine for Spine Forge
//!
//! Implements the client side of the `/spine-sync/*` protocol: transfer of
//! content-addressed Spine objects (commits, trees, blobs, tags) between a
//! local [`CompositeObjectStore`] and a Spine Forge over HTTP/HTTPS, without
//! the file-content JSON intermediaries used by [`crate::ops_forge`].
//!
//! ## Sync stream wire format (v1)
//!
//! Objects travel as a self-describing binary stream (little-endian throughout):
//!
//! ```text
//! offset  size  field
//! 0       10    magic: b"SPINESYNC\0"
//! 10      2     version: u16 = 1
//! 12      1     algorithm: u8 (1 = blake3, 2 = sha256)
//! 13      4     object_count: u32
//! 17      ...   object_count records:
//!                 type:        u8   (1 = blob, 2 = tree, 3 = commit, 4 = tag)
//!                 oid:         32 bytes
//!                 payload_len: u64
//!                 payload:     payload_len bytes
//! ...     32    trailer: SHA-256 over all preceding bytes
//! ```
//!
//! Decoding is strict: every record's OID must equal
//! `ObjectId::compute(algorithm, type, payload)`, the declared record count
//! must be plausible for the stream size, trailing bytes are rejected, and
//! the trailer checksum must match. Encoding trusts its input (OIDs are
//! expected to come from a verified store read).
//!
//! ## HTTP endpoints
//!
//! | Method | Path                        | Purpose                                  |
//! |--------|-----------------------------|------------------------------------------|
//! | GET    | `/spine-sync/refs?repo=...` | Advertise refs (`{refs, default_branch}`) |
//! | POST   | `/spine-sync/objects/check` | `{repo, oids[]}` → `{missing[]}`          |
//! | POST   | `/spine-sync/objects`       | Upload a sync stream → `{accepted}`       |
//! | POST   | `/spine-sync/fetch`         | `{repo, want[], have[]}` → stream / 204   |
//! | POST   | `/spine-sync/push`          | `{repo, ref_updates[]}` → `{results[]}`   |
//!
//! Authentication uses the same bearer PAT as the REST API. Ref updates carry
//! fast-forward semantics with compare-and-swap on `old_oid`: a non-forced
//! update is accepted only when the server ref still equals `old_oid` (or is
//! absent) and `new_oid` is a descendant of the current server tip.

use anyhow::{bail, Context, Result};
use sha2::Digest;
use spine_config::SpineConfig;
use spine_core::{HashAlgorithm, ObjectId, ObjectType};
use spine_history::{get_commit, is_ancestor};
use spine_index::Index;
use spine_object_store::{CompositeObjectStore, ObjectStore};
use spine_worktree::execute_switch;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;
use thiserror::Error;

// ===== Sync stream wire format =====

pub const SYNC_STREAM_MAGIC: &[u8; 10] = b"SPINESYNC\0";
pub const SYNC_STREAM_VERSION: u16 = 1;
/// type(1) + oid(32) + payload_len(8) — minimum bytes per record.
pub const SYNC_MIN_RECORD_SIZE: usize = 41;
pub const SYNC_TRAILER_SIZE: usize = 32;
/// magic(10) + version(2) + algorithm(1) + object_count(4).
pub const SYNC_HEADER_SIZE: usize = 17;

/// A single content-addressed object in a sync stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncObject {
    pub object_type: ObjectType,
    pub object_id: ObjectId,
    pub payload: Vec<u8>,
}

/// A decoded sync stream: the repository hash algorithm plus its objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStream {
    pub algorithm: HashAlgorithm,
    pub objects: Vec<SyncObject>,
}

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("invalid sync stream magic")]
    InvalidMagic,
    #[error("unsupported sync stream version: {0}")]
    UnsupportedVersion(u16),
    #[error("invalid hash algorithm byte: {0:#04x}")]
    InvalidAlgorithm(u8),
    #[error("sync stream truncated: expected at least {expected} bytes, found {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("sync stream has {0} unexpected trailing bytes")]
    TrailingBytes(usize),
    #[error("declared object count {0} exceeds plausible bound for stream size")]
    CountExceedsBound(usize),
    #[error("invalid object type byte: {0:#04x}")]
    InvalidObjectType(u8),
    #[error("payload length {0} exceeds remaining stream bytes")]
    PayloadTooLong(u64),
    #[error("object OID mismatch: stream declares {declared}, payload hashes to {actual}")]
    OidMismatch { declared: String, actual: String },
    #[error("stream checksum mismatch: trailer {trailer}, computed {computed}")]
    ChecksumMismatch { trailer: String, computed: String },
    #[error("invalid repository slug: {0}")]
    InvalidRepo(String),
    #[error("invalid ref name: {0}")]
    InvalidRef(String),
}

/// Serializes objects into a v1 sync stream with a SHA-256 trailer checksum.
pub fn encode_sync_stream(
    algorithm: HashAlgorithm,
    objects: &[SyncObject],
) -> Result<Vec<u8>, SyncError> {
    let mut out = Vec::new();
    out.extend_from_slice(SYNC_STREAM_MAGIC);
    out.extend_from_slice(&SYNC_STREAM_VERSION.to_le_bytes());
    out.push(algorithm as u8);
    let count =
        u32::try_from(objects.len()).map_err(|_| SyncError::CountExceedsBound(objects.len()))?;
    out.extend_from_slice(&count.to_le_bytes());
    for obj in objects {
        out.push(obj.object_type.as_u8());
        out.extend_from_slice(obj.object_id.as_bytes());
        let len = u64::try_from(obj.payload.len())
            .map_err(|_| SyncError::PayloadTooLong(obj.payload.len() as u64))?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&obj.payload);
    }
    let checksum = sha2::Sha256::digest(&out);
    out.extend_from_slice(checksum.as_slice());
    Ok(out)
}

/// Decodes and fully validates a v1 sync stream.
///
/// Rejects bad magic/version/algorithm, truncated or trailing bytes,
/// implausible record counts, oversized payloads, invalid object types,
/// per-object OID/hash mismatches, and trailer checksum mismatches.
pub fn decode_sync_stream(bytes: &[u8]) -> Result<SyncStream, SyncError> {
    if bytes.len() < SYNC_HEADER_SIZE + SYNC_TRAILER_SIZE {
        return Err(SyncError::Truncated {
            expected: SYNC_HEADER_SIZE + SYNC_TRAILER_SIZE,
            actual: bytes.len(),
        });
    }
    if &bytes[0..SYNC_STREAM_MAGIC.len()] != SYNC_STREAM_MAGIC {
        return Err(SyncError::InvalidMagic);
    }
    let version_offset = SYNC_STREAM_MAGIC.len();
    let version = u16::from_le_bytes([bytes[version_offset], bytes[version_offset + 1]]);
    if version != SYNC_STREAM_VERSION {
        return Err(SyncError::UnsupportedVersion(version));
    }
    let algo_offset = version_offset + 2;
    let algo_byte = bytes[algo_offset];
    let algorithm =
        HashAlgorithm::from_u8(algo_byte).map_err(|_| SyncError::InvalidAlgorithm(algo_byte))?;
    let count_offset = algo_offset + 1;
    let count = u32::from_le_bytes([
        bytes[count_offset],
        bytes[count_offset + 1],
        bytes[count_offset + 2],
        bytes[count_offset + 3],
    ]) as usize;

    let body = &bytes[SYNC_HEADER_SIZE..bytes.len() - SYNC_TRAILER_SIZE];
    // Bound preallocation: every record occupies at least SYNC_MIN_RECORD_SIZE bytes.
    if count > body.len() / SYNC_MIN_RECORD_SIZE {
        return Err(SyncError::CountExceedsBound(count));
    }

    let mut objects = Vec::with_capacity(count);
    let mut cursor = 0usize;
    for _ in 0..count {
        if cursor + SYNC_MIN_RECORD_SIZE > body.len() {
            return Err(SyncError::Truncated {
                expected: cursor + SYNC_MIN_RECORD_SIZE,
                actual: body.len(),
            });
        }
        let object_type = ObjectType::from_u8(body[cursor])
            .map_err(|_| SyncError::InvalidObjectType(body[cursor]))?;
        cursor += 1;
        let mut oid_bytes = [0u8; 32];
        oid_bytes.copy_from_slice(&body[cursor..cursor + 32]);
        cursor += 32;
        let payload_len =
            u64::from_le_bytes(body[cursor..cursor + 8].try_into().expect("8-byte slice"));
        cursor += 8;
        let payload_len_usize =
            usize::try_from(payload_len).map_err(|_| SyncError::PayloadTooLong(payload_len))?;
        if payload_len_usize > body.len() - cursor {
            return Err(SyncError::PayloadTooLong(payload_len));
        }
        let payload = &body[cursor..cursor + payload_len_usize];
        cursor += payload_len_usize;

        let declared = ObjectId::from_bytes(oid_bytes);
        let actual = ObjectId::compute(algorithm, object_type, payload);
        if declared != actual {
            return Err(SyncError::OidMismatch {
                declared: declared.to_hex(),
                actual: actual.to_hex(),
            });
        }
        objects.push(SyncObject {
            object_type,
            object_id: declared,
            payload: payload.to_vec(),
        });
    }
    if cursor != body.len() {
        return Err(SyncError::TrailingBytes(body.len() - cursor));
    }

    let trailer = &bytes[bytes.len() - SYNC_TRAILER_SIZE..];
    let computed = sha2::Sha256::digest(&bytes[..bytes.len() - SYNC_TRAILER_SIZE]);
    if trailer != computed.as_slice() {
        return Err(SyncError::ChecksumMismatch {
            trailer: trailer.iter().map(|b| format!("{:02x}", b)).collect(),
            computed: computed.iter().map(|b| format!("{:02x}", b)).collect(),
        });
    }

    Ok(SyncStream { algorithm, objects })
}

// ===== Name validation =====

/// Validates a `owner/name` repository slug before URL construction.
pub fn validate_repo_slug(repo: &str) -> Result<(), SyncError> {
    let parts: Vec<&str> = repo.split('/').collect();
    if parts.len() != 2 {
        return Err(SyncError::InvalidRepo(repo.to_string()));
    }
    for part in parts {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.len() > 100
            || part.contains('\\')
            || part.contains(':')
            || part.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(SyncError::InvalidRepo(repo.to_string()));
        }
    }
    Ok(())
}

/// Validates a sync ref name: must be `refs/heads/...` or `refs/tags/...`
/// with safe, non-empty path segments (mirrors the spine-daemon ref rules).
pub fn validate_sync_ref_name(name: &str) -> Result<(), SyncError> {
    let suffix = name
        .strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/tags/"))
        .ok_or_else(|| SyncError::InvalidRef(name.to_string()))?;
    if suffix.is_empty() {
        return Err(SyncError::InvalidRef(name.to_string()));
    }
    for segment in suffix.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.starts_with('.')
            || segment.ends_with(".lock")
            || segment.contains('\\')
            || segment.contains(':')
            || segment.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(SyncError::InvalidRef(name.to_string()));
        }
    }
    Ok(())
}

// ===== HTTP client =====

/// Maximum OIDs per `objects/check` request.
pub const MAX_CHECK_BATCH: usize = 10_000;

static SYNC_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn sync_http_client() -> Result<&'static reqwest::Client> {
    if let Some(c) = SYNC_HTTP_CLIENT.get() {
        return Ok(c);
    }
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .user_agent("nerve-sync/0.2.0")
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .context("Failed to initialize sync HTTP client")?;
    let _ = SYNC_HTTP_CLIENT.set(client);
    Ok(SYNC_HTTP_CLIENT.get().expect("OnceLock initialized"))
}

fn ensure_ok(status: u16, body: &[u8], action: &str) -> Result<()> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        let snippet = String::from_utf8_lossy(&body[..body.len().min(512)]).into_owned();
        bail!("{} failed (HTTP {}): {}", action, status, snippet)
    }
}

fn hex_oids(oids: &[ObjectId]) -> Vec<String> {
    oids.iter().map(|o| o.to_hex()).collect()
}

/// Advertised refs for a repository.
#[derive(Debug, Clone, Default)]
pub struct SyncRefs {
    pub default_branch: Option<String>,
    /// Repository hash algorithm byte (1 = blake3, 2 = sha256), when advertised.
    pub algorithm: Option<u8>,
    pub refs: BTreeMap<String, ObjectId>,
}

/// A requested ref update for `POST /spine-sync/push`.
#[derive(Debug, Clone)]
pub struct RefUpdateRequest {
    pub ref_name: String,
    /// Last-known server value; `None` means "creating / unknown prior value".
    pub old_oid: Option<ObjectId>,
    pub new_oid: ObjectId,
    pub force: bool,
}

/// Per-ref outcome reported by the server for `POST /spine-sync/push`.
#[derive(Debug, Clone)]
pub struct RefUpdateResult {
    pub ref_name: String,
    pub accepted: bool,
    pub reason: Option<String>,
}

/// HTTPS client for the `/spine-sync/*` protocol.
#[derive(Debug, Clone)]
pub struct SyncClient {
    host: String,
    token: Option<String>,
}

impl SyncClient {
    pub fn new(host: &str, token: Option<String>) -> Self {
        Self {
            host: host.trim().trim_end_matches('/').to_string(),
            token,
        }
    }

    fn url_for(&self, path: &str, repo: &str) -> String {
        format!("{}{}?repo={}", self.host, path, repo)
    }

    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> Result<(u16, Vec<u8>)> {
        let client = sync_http_client()?;
        let mut req = client.request(method, url);
        if let Some(tok) = &self.token {
            req = req.bearer_auth(tok);
        }
        if let Some(ct) = content_type {
            req = req.header(reqwest::header::CONTENT_TYPE, ct);
        }
        if let Some(b) = body {
            req = req.body(b);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let bytes = resp.bytes().await?.to_vec();
        Ok((status, bytes))
    }

    /// `GET /spine-sync/refs?repo=...`
    pub async fn fetch_refs(&self, repo: &str) -> Result<SyncRefs> {
        validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
        let url = self.url_for("/spine-sync/refs", repo);
        let (status, body) = self.send(reqwest::Method::GET, &url, None, None).await?;
        ensure_ok(status, &body, "fetch refs")?;
        let parsed: serde_json::Value =
            serde_json::from_slice(&body).context("Invalid refs response JSON")?;
        let refs_obj = parsed
            .get("refs")
            .and_then(|v| v.as_object())
            .context("Refs response missing 'refs' object")?;
        let mut refs = BTreeMap::new();
        for (k, v) in refs_obj {
            let oid_hex = v.as_str().context("Ref value must be a hex string")?;
            let oid = ObjectId::from_hex(oid_hex)
                .map_err(|e| anyhow::anyhow!("Invalid OID for ref '{}': {}", k, e))?;
            refs.insert(k.clone(), oid);
        }
        let default_branch = parsed
            .get("default_branch")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let algorithm = parsed
            .get("algorithm")
            .and_then(|v| v.as_u64())
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| *n == HashAlgorithm::Blake3 as u8 || *n == HashAlgorithm::Sha256 as u8);
        Ok(SyncRefs {
            default_branch,
            algorithm,
            refs,
        })
    }

    /// `POST /spine-sync/objects/check` — returns the subset of `oids` the
    /// server does not have, chunked into batches of [`MAX_CHECK_BATCH`].
    pub async fn check_objects(&self, repo: &str, oids: &[ObjectId]) -> Result<Vec<ObjectId>> {
        validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
        let mut missing = Vec::new();
        for chunk in oids.chunks(MAX_CHECK_BATCH) {
            let payload = serde_json::json!({
                "repo": repo,
                "oids": hex_oids(chunk),
            })
            .to_string();
            let url = self.url_for("/spine-sync/objects/check", repo);
            let (status, body) = self
                .send(
                    reqwest::Method::POST,
                    &url,
                    Some(payload.into_bytes()),
                    Some("application/json"),
                )
                .await?;
            ensure_ok(status, &body, "objects/check")?;
            let parsed: serde_json::Value =
                serde_json::from_slice(&body).context("Invalid objects/check response JSON")?;
            let arr = parsed
                .get("missing")
                .and_then(|v| v.as_array())
                .context("objects/check response missing 'missing' array")?;
            for v in arr {
                let hex = v.as_str().context("missing OID must be a hex string")?;
                let oid = ObjectId::from_hex(hex)
                    .map_err(|e| anyhow::anyhow!("Invalid missing OID '{}': {}", hex, e))?;
                missing.push(oid);
            }
        }
        Ok(missing)
    }

    /// `POST /spine-sync/fetch` — requests the delta between `want` and
    /// `have`. Returns `None` when the server reports everything is present
    /// (HTTP 204).
    pub async fn fetch_pack(
        &self,
        repo: &str,
        want: &[ObjectId],
        have: &[ObjectId],
    ) -> Result<Option<SyncStream>> {
        validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
        if want.is_empty() {
            bail!("fetch requires at least one wanted object");
        }
        let payload = serde_json::json!({
            "repo": repo,
            "want": hex_oids(want),
            "have": hex_oids(have),
        })
        .to_string();
        let url = self.url_for("/spine-sync/fetch", repo);
        let (status, body) = self
            .send(
                reqwest::Method::POST,
                &url,
                Some(payload.into_bytes()),
                Some("application/json"),
            )
            .await?;
        if status == 204 {
            return Ok(None);
        }
        ensure_ok(status, &body, "fetch")?;
        let stream = decode_sync_stream(&body).context("Invalid sync stream from server")?;
        Ok(Some(stream))
    }

    /// `POST /spine-sync/objects` — uploads a sync stream; returns the number
    /// of objects the server accepted.
    pub async fn upload_pack(
        &self,
        repo: &str,
        algorithm: HashAlgorithm,
        objects: &[SyncObject],
    ) -> Result<usize> {
        validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
        if objects.is_empty() {
            return Ok(0);
        }
        let stream = encode_sync_stream(algorithm, objects)?;
        let url = self.url_for("/spine-sync/objects", repo);
        let (status, body) = self
            .send(
                reqwest::Method::POST,
                &url,
                Some(stream),
                Some("application/octet-stream"),
            )
            .await?;
        ensure_ok(status, &body, "objects upload")?;
        let parsed: serde_json::Value =
            serde_json::from_slice(&body).context("Invalid objects upload response JSON")?;
        let accepted = parsed
            .get("accepted")
            .and_then(|v| v.as_u64())
            .context("objects upload response missing 'accepted' count")?;
        usize::try_from(accepted).context("Accepted object count out of range")
    }

    /// `POST /spine-sync/push` — proposes ref updates with fast-forward and
    /// compare-and-swap semantics enforced by the server.
    pub async fn push_refs(
        &self,
        repo: &str,
        updates: &[RefUpdateRequest],
    ) -> Result<Vec<RefUpdateResult>> {
        self.push_refs_detailed(repo, updates)
            .await
            .map(|(results, _warnings)| results)
    }

    /// Like [`SyncClient::push_refs`], but also returns server-side warnings
    /// (e.g. files skipped from the web-view projection).
    pub async fn push_refs_detailed(
        &self,
        repo: &str,
        updates: &[RefUpdateRequest],
    ) -> Result<(Vec<RefUpdateResult>, Vec<String>)> {
        validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
        for u in updates {
            validate_sync_ref_name(&u.ref_name).map_err(|e| anyhow::anyhow!(e))?;
        }
        let payload = serde_json::json!({
            "repo": repo,
            "ref_updates": updates.iter().map(|u| serde_json::json!({
                "ref": u.ref_name,
                "old_oid": u.old_oid.map(|o| o.to_hex()),
                "new_oid": u.new_oid.to_hex(),
                "force": u.force,
            })).collect::<Vec<_>>(),
        })
        .to_string();
        let url = self.url_for("/spine-sync/push", repo);
        let (status, body) = self
            .send(
                reqwest::Method::POST,
                &url,
                Some(payload.into_bytes()),
                Some("application/json"),
            )
            .await?;
        ensure_ok(status, &body, "push refs")?;
        let parsed: serde_json::Value =
            serde_json::from_slice(&body).context("Invalid push response JSON")?;
        let arr = parsed
            .get("results")
            .and_then(|v| v.as_array())
            .context("push response missing 'results' array")?;
        let mut results = Vec::new();
        for r in arr {
            let ref_name = r
                .get("ref")
                .and_then(|v| v.as_str())
                .context("push result missing 'ref'")?
                .to_string();
            let accepted = r
                .get("accepted")
                .and_then(|v| v.as_bool())
                .context("push result missing 'accepted'")?;
            let reason = r
                .get("reason")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            results.push(RefUpdateResult {
                ref_name,
                accepted,
                reason,
            });
        }
        let warnings = parsed
            .get("warnings")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|w| w.get("message").and_then(|m| m.as_str()))
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        Ok((results, warnings))
    }
}

// ===== High-level flows =====

/// Outcome of a `sync_pull_objects` call.
#[derive(Debug, Clone)]
pub struct SyncPullSummary {
    pub fetched_objects: usize,
    pub up_to_date: bool,
}

/// Writes decoded sync objects into `store`, verifying each stored OID
/// matches the stream declaration.
pub fn ingest_sync_objects(store: &CompositeObjectStore, objects: &[SyncObject]) -> Result<usize> {
    let mut count = 0usize;
    for obj in objects {
        let written = store
            .write_object(obj.object_type, &obj.payload)
            .with_context(|| format!("Failed to store {} object", obj.object_id))?;
        if written != obj.object_id {
            bail!(
                "Object OID mismatch on ingest: stream declares {}, store computed {}",
                obj.object_id,
                written
            );
        }
        count += 1;
    }
    Ok(count)
}

/// Fetches the object closure for `want` (typically a remote branch tip) from
/// the server and ingests it into the local store. `have` lists local commits
/// known to also exist on the server, used to minimize the transfer.
pub async fn sync_pull_objects(
    client: &SyncClient,
    store: &CompositeObjectStore,
    repo: &str,
    want: &[ObjectId],
    have: &[ObjectId],
) -> Result<SyncPullSummary> {
    match client.fetch_pack(repo, want, have).await? {
        None => Ok(SyncPullSummary {
            fetched_objects: 0,
            up_to_date: true,
        }),
        Some(stream) => {
            if stream.algorithm != store.algorithm() {
                bail!(
                    "Hash algorithm mismatch: server stream uses {:?}, local store uses {:?}",
                    stream.algorithm,
                    store.algorithm()
                );
            }
            let fetched = ingest_sync_objects(store, &stream.objects)?;
            // The server must have delivered the complete closure for `want`.
            for w in want {
                if !store.has_object(w) {
                    bail!(
                        "Server did not deliver complete object closure for wanted {}",
                        w
                    );
                }
            }
            Ok(SyncPullSummary {
                fetched_objects: fetched,
                up_to_date: false,
            })
        }
    }
}

/// Outcome of a `sync_push_objects` call.
#[derive(Debug, Clone)]
pub struct SyncPushSummary {
    pub delta_objects: usize,
    pub deduped_objects: usize,
    pub uploaded_objects: usize,
    pub nothing_to_upload: bool,
}

/// Computes the minimal object delta between local `tip` and the commits the
/// server already has (`have`), deduplicates it against the server via
/// `objects/check`, and uploads what is genuinely missing.
///
/// Ref updates are *not* applied here; use [`sync_push`] or call
/// [`SyncClient::push_refs`] afterwards.
pub async fn sync_push_objects(
    client: &SyncClient,
    store: &CompositeObjectStore,
    repo: &str,
    tip: ObjectId,
    have: &[ObjectId],
) -> Result<SyncPushSummary> {
    let tip_type = store
        .read_object_type(&tip)
        .with_context(|| format!("Push tip {} not found in local store", tip))?;
    if tip_type != ObjectType::Commit {
        bail!("Push tip {} is not a commit object", tip);
    }

    let delta = spine_net::compute_missing_objects(store, &[tip], have)
        .context("Failed to compute push delta")?;
    let delta_objects = delta.len();
    if delta_objects == 0 {
        return Ok(SyncPushSummary {
            delta_objects: 0,
            deduped_objects: 0,
            uploaded_objects: 0,
            nothing_to_upload: true,
        });
    }

    let mut missing = client.check_objects(repo, &delta).await?;
    let delta_set: HashSet<ObjectId> = delta.iter().copied().collect();
    if !missing.iter().all(|m| delta_set.contains(m)) {
        bail!("Server returned missing objects outside the computed delta");
    }
    // Defend against servers echoing duplicate missing OIDs.
    let mut seen = HashSet::with_capacity(missing.len());
    missing.retain(|m| seen.insert(*m));
    let deduped_objects = delta_objects - missing.len();
    if missing.is_empty() {
        return Ok(SyncPushSummary {
            delta_objects,
            deduped_objects,
            uploaded_objects: 0,
            nothing_to_upload: true,
        });
    }

    let mut sync_objects = Vec::with_capacity(missing.len());
    for oid in &missing {
        let (object_type, payload) = store
            .read_object(oid)
            .with_context(|| format!("Delta object {} missing from local store", oid))?;
        sync_objects.push(SyncObject {
            object_type,
            object_id: *oid,
            payload,
        });
    }
    let uploaded = client
        .upload_pack(repo, store.algorithm(), &sync_objects)
        .await?;
    if uploaded != missing.len() {
        bail!(
            "Server accepted {} objects but {} were sent",
            uploaded,
            missing.len()
        );
    }
    Ok(SyncPushSummary {
        delta_objects,
        deduped_objects,
        uploaded_objects: uploaded,
        nothing_to_upload: false,
    })
}

/// Uploads missing objects for `tip` and then proposes `updates` as ref
/// updates. Returns both the upload summary and per-ref outcomes.
pub async fn sync_push(
    client: &SyncClient,
    store: &CompositeObjectStore,
    repo: &str,
    tip: ObjectId,
    have: &[ObjectId],
    updates: &[RefUpdateRequest],
) -> Result<(SyncPushSummary, Vec<RefUpdateResult>)> {
    let summary = sync_push_objects(client, store, repo, tip, have).await?;
    let results = client.push_refs(repo, updates).await?;
    Ok((summary, results))
}

// ===== CLI orchestration =====

/// Which sync protocol a forge command should use for an HTTP(S) remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncProtocolDecision {
    /// The repository is natively managed, or native migration was explicitly
    /// requested via `--native-sync`.
    Native,
    /// Fall back to the JSON file-content sync, with a human-readable reason.
    Json { reason: String },
}

/// Decides between native content-addressed sync and the legacy JSON file
/// sync for an HTTP(S) forge remote.
///
/// - `force_native` (explicit `--native-sync`): always [`SyncProtocolDecision::Native`];
///   probe failures propagate instead of silently downgrading.
/// - Otherwise probes `/spine-sync/refs`: repos that already carry native sync
///   state stay native; repos without it (web-managed) and servers without the
///   protocol fall back to JSON.
pub async fn resolve_sync_protocol(
    client: &SyncClient,
    repo: &str,
    branch: &str,
    force_native: bool,
) -> Result<SyncProtocolDecision> {
    match client.fetch_refs(repo).await {
        Ok(refs) => {
            if force_native {
                return Ok(SyncProtocolDecision::Native);
            }
            let branch_ref = format!("refs/heads/{}", branch);
            if refs.refs.contains_key(&branch_ref) || !refs.refs.is_empty() {
                Ok(SyncProtocolDecision::Native)
            } else {
                Ok(SyncProtocolDecision::Json {
                    reason: "repository has no native sync refs yet (web-managed); using JSON file sync (use --native-sync to migrate)".to_string(),
                })
            }
        }
        Err(e) => {
            if force_native {
                Err(e.context(
                    "native sync requested (--native-sync) but the /spine-sync probe failed",
                ))
            } else {
                Ok(SyncProtocolDecision::Json {
                    reason: format!("native sync unavailable ({}); using JSON file sync", e),
                })
            }
        }
    }
}

/// Pushes a local branch to an HTTP(S) forge over native content-addressed
/// sync: uploads missing objects, proposes a fast-forward ref update
/// (compare-and-swap against the remote-tracking ref or an explicit
/// `--force-with-lease` OID), and updates the remote-tracking ref on success.
#[allow(clippy::too_many_arguments)]
pub async fn cmd_native_push(
    client: &SyncClient,
    store: &CompositeObjectStore,
    repo: &str,
    spine_dir: &Path,
    remote_name: &str,
    branch: &str,
    force: bool,
    force_with_lease: Option<&str>,
) -> Result<()> {
    validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
    validate_sync_ref_name(&format!("refs/heads/{}", branch)).map_err(|e| anyhow::anyhow!(e))?;

    // Local tip.
    let local_ref_path = spine_dir.join("refs").join("heads").join(branch);
    if !local_ref_path.exists() {
        bail!("fatal: Local branch '{}' does not exist.", branch);
    }
    let local_tip = ObjectId::from_hex(std::fs::read_to_string(&local_ref_path)?.trim())?;

    // Remote-tracking ref: what this clone believes the server has.
    let tracking_path = spine_dir
        .join("refs")
        .join("remotes")
        .join(remote_name)
        .join(branch);
    let tracking_oid = std::fs::read_to_string(&tracking_path)
        .ok()
        .and_then(|s| ObjectId::from_hex(s.trim()).ok());

    // CAS expectation: an explicit lease wins, otherwise the tracking ref.
    let old_oid = match force_with_lease {
        Some(lease) if !lease.trim().is_empty() => {
            Some(ObjectId::from_hex(lease.trim()).context("invalid --force-with-lease OID")?)
        }
        _ => tracking_oid,
    };

    let have: Vec<ObjectId> = tracking_oid.into_iter().collect();
    let summary = sync_push_objects(client, store, repo, local_tip, &have).await?;

    if !summary.nothing_to_upload {
        println!(
            "Uploaded {} object(s) to {} ({} deduplicated).",
            summary.uploaded_objects, repo, summary.deduped_objects
        );
    }

    let (results, warnings) = client
        .push_refs_detailed(
            repo,
            &[RefUpdateRequest {
                ref_name: format!("refs/heads/{}", branch),
                old_oid,
                new_oid: local_tip,
                force,
            }],
        )
        .await?;

    for warning in &warnings {
        println!("warning: {}", warning);
    }

    let result = results
        .into_iter()
        .next()
        .context("server returned no ref update result")?;
    if !result.accepted {
        let hint = if result.reason.as_deref() == Some("stale-old") {
            " (fetch first, or use --force-with-lease / --force)"
        } else {
            ""
        };
        bail!(
            "rejected update of '{}' on {}: {}{}",
            branch,
            repo,
            result.reason.as_deref().unwrap_or("unknown reason"),
            hint
        );
    }

    // Server accepted: refresh the remote-tracking ref.
    crate::ops_forge::write_ref_file(&tracking_path, &format!("{}\n", local_tip))?;

    if summary.nothing_to_upload && old_oid == Some(local_tip) {
        println!("Everything up-to-date on {} (branch '{}').", repo, branch);
    } else {
        println!(
            "Pushed {} to {} (branch '{}').",
            local_tip.to_hex().chars().take(7).collect::<String>(),
            repo,
            branch
        );
    }
    Ok(())
}

/// Pulls a branch from an HTTP(S) forge over native content-addressed sync:
/// fetches the remote tip's object closure, refreshes the remote-tracking
/// ref, and fast-forwards the local branch + worktree when possible.
/// Diverged branches are left for an explicit `nerve merge <remote-tip>`
/// (mirroring the native `spine://` pull semantics; the fetched objects make
/// that merge work fully offline).
#[allow(clippy::too_many_arguments)]
pub async fn cmd_native_pull(
    client: &SyncClient,
    store: &CompositeObjectStore,
    repo: &str,
    spine_dir: &Path,
    head_spine_dir: &Path,
    worktree_root: &Path,
    remote_name: &str,
    branch: &str,
) -> Result<()> {
    validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;
    validate_sync_ref_name(&format!("refs/heads/{}", branch)).map_err(|e| anyhow::anyhow!(e))?;

    // 1. Advertise refs; the remote branch must exist.
    let refs = client.fetch_refs(repo).await?;
    let remote_ref_name = format!("refs/heads/{}", branch);
    let remote_oid = match refs.refs.get(&remote_ref_name) {
        Some(oid) => *oid,
        None => {
            println!(
                "Your branch is up to date (remote has no branch '{}').",
                branch
            );
            return Ok(());
        }
    };

    // 2. Local tip.
    let local_ref_file = spine_dir.join("refs").join("heads").join(branch);
    if !local_ref_file.exists() {
        bail!("Local branch '{}' does not exist.", branch);
    }
    let local_oid = ObjectId::from_hex(std::fs::read_to_string(&local_ref_file)?.trim())?;

    if local_oid == remote_oid {
        println!("Already up to date.");
        return Ok(());
    }

    // 3. Fetch the remote tip's object closure.
    let have = vec![local_oid];
    let summary = sync_pull_objects(client, store, repo, &[remote_oid], &have).await?;
    if !summary.up_to_date {
        println!(
            "Fetched {} object(s) from {}.",
            summary.fetched_objects, repo
        );
    }

    // 4. Refresh the remote-tracking ref.
    let tracking_path = spine_dir
        .join("refs")
        .join("remotes")
        .join(remote_name)
        .join(branch);
    crate::ops_forge::write_ref_file(&tracking_path, &format!("{}\n", remote_oid))?;

    // 5. Fast-forward the local branch + worktree when possible.
    if !is_ancestor(store, &local_oid, &remote_oid)? {
        eprintln!("warning: Divergent branches detected!");
        eprintln!(
            "Local tip {} and remote tip {} have diverged.",
            &local_oid.to_hex()[..7],
            &remote_oid.to_hex()[..7]
        );
        bail!(
            "Branches have diverged; automatic fast-forward not possible. Run 'nerve merge {}' to merge changes (remote objects already fetched).",
            &remote_oid.to_hex()[..7]
        );
    }

    crate::ops_forge::write_ref_file(&local_ref_file, &format!("{}\n", remote_oid))?;
    let local_commit = get_commit(store, &local_oid)?;
    let remote_commit = get_commit(store, &remote_oid)?;
    let mut index =
        Index::load_from_file(head_spine_dir.join("index")).unwrap_or_else(|_| Index::new());
    execute_switch(
        worktree_root,
        &mut index,
        store,
        Some(&local_commit.root_tree),
        &remote_commit.root_tree,
    )?;
    index.save_to_file(head_spine_dir.join("index"))?;

    println!(
        "Updating {}..{} — fast-forward complete.",
        &local_oid.to_hex()[..7],
        &remote_oid.to_hex()[..7]
    );
    Ok(())
}

/// Outcome of a native clone attempt.
#[derive(Debug, Clone)]
pub struct NativeCloneOutcome {
    /// `false` when the repository carries no native sync state (the caller
    /// should fall back to the JSON archive clone).
    pub cloned: bool,
    pub branch: Option<String>,
    pub tip: Option<ObjectId>,
    pub objects: usize,
}

/// Clones a repository from an HTTP(S) forge over native content-addressed
/// sync: fetches the default branch's full object closure, checks it out into
/// a fresh working tree, and wires up the `origin` remote. Unlike the JSON
/// archive clone (which snapshots file contents into a fresh commit), this
/// preserves the repository's real commit history and content-addressed
/// object graph.
///
/// Returns `cloned: false` (without creating the destination) when the
/// repository has no native sync refs, so the caller can fall back.
pub async fn cmd_native_clone(
    client: &SyncClient,
    repo: &str,
    remote_url: &str,
    dest_dir: &Path,
) -> Result<NativeCloneOutcome> {
    validate_repo_slug(repo).map_err(|e| anyhow::anyhow!(e))?;

    let not_cloned = |branch: Option<String>| NativeCloneOutcome {
        cloned: false,
        branch,
        tip: None,
        objects: 0,
    };

    // 1. Advertise refs; repositories without native sync state fall back.
    let refs = client.fetch_refs(repo).await?;
    if refs.refs.is_empty() {
        return Ok(not_cloned(None));
    }

    // 2. Pick the branch: the advertised default when it has a ref, otherwise
    // the first refs/heads/* entry (deterministic BTreeMap order).
    let branch = match &refs.default_branch {
        Some(b) if refs.refs.contains_key(&format!("refs/heads/{}", b)) => Some(b.clone()),
        _ => None,
    }
    .or_else(|| {
        refs.refs
            .keys()
            .find_map(|k| k.strip_prefix("refs/heads/").map(|s| s.to_string()))
    });
    let Some(branch) = branch else {
        // Tags-only repositories have no branch to check out.
        return Ok(not_cloned(None));
    };
    let tip = refs
        .refs
        .get(&format!("refs/heads/{}", branch))
        .copied()
        .context("default branch ref disappeared during clone")?;

    // 3. Destination must not exist.
    if dest_dir.exists() {
        bail!("Destination '{}' already exists", dest_dir.display());
    }
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("Failed to create destination '{}'", dest_dir.display()))?;

    // 4. Build the repository; on failure remove the partially created dest.
    let objects = match try_native_clone(
        client,
        store_algorithm(refs.algorithm),
        repo,
        remote_url,
        dest_dir,
        &branch,
        tip,
    )
    .await
    {
        Ok(count) => count,
        Err(e) => {
            let _ = std::fs::remove_dir_all(dest_dir);
            return Err(e);
        }
    };

    Ok(NativeCloneOutcome {
        cloned: true,
        branch: Some(branch),
        tip: Some(tip),
        objects,
    })
}

fn store_algorithm(byte: Option<u8>) -> HashAlgorithm {
    if byte == Some(HashAlgorithm::Sha256 as u8) {
        HashAlgorithm::Sha256
    } else {
        HashAlgorithm::Blake3
    }
}

async fn try_native_clone(
    client: &SyncClient,
    algorithm: HashAlgorithm,
    repo: &str,
    remote_url: &str,
    dest_dir: &Path,
    branch: &str,
    tip: ObjectId,
) -> Result<usize> {
    // 4. Repository skeleton (mirrors `nerve init` / the JSON clone init).
    let spine_dir = dest_dir.join(".spine");
    std::fs::create_dir_all(spine_dir.join("objects"))?;
    std::fs::create_dir_all(spine_dir.join("refs").join("heads"))?;
    std::fs::create_dir_all(spine_dir.join("journal").join("records"))?;
    std::fs::create_dir_all(spine_dir.join("tmp"))?;
    crate::ops_forge::write_ref_file(
        &spine_dir.join("HEAD"),
        &format!("ref: refs/heads/{}\n", branch),
    )?;

    // 5. Config + origin remote.
    let config_path = spine_dir.join("spine.toml");
    let mut config = SpineConfig::default();
    config.add_remote("origin", remote_url);
    config.save_to_file(&config_path)?;

    // 6. Object store + fetch the default branch closure.
    let store = CompositeObjectStore::new(&spine_dir, algorithm, 3)?;
    let summary = sync_pull_objects(client, &store, repo, &[tip], &[]).await?;

    // 7. Branch + tracking refs, then checkout.
    crate::ops_forge::write_ref_file(
        &spine_dir.join("refs").join("heads").join(branch),
        &format!("{}\n", tip),
    )?;
    crate::ops_forge::write_ref_file(
        &spine_dir
            .join("refs")
            .join("remotes")
            .join("origin")
            .join(branch),
        &format!("{}\n", tip),
    )?;
    let commit = get_commit(&store, &tip)?;
    let mut index = Index::default();
    execute_switch(dest_dir, &mut index, &store, None, &commit.root_tree)?;
    index.save_to_file(spine_dir.join("index"))?;

    Ok(summary.fetched_objects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use spine_core::{Commit, FileMode, TreeEntry};
    use spine_format::{serialize_commit, serialize_tree};
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    const TEST_REPO: &str = "alice/proj";

    fn fresh_store() -> (tempfile::TempDir, CompositeObjectStore) {
        let dir = tempfile::tempdir().unwrap();
        let spine = dir.path().join(".spine");
        std::fs::create_dir_all(&spine).unwrap();
        let store = CompositeObjectStore::new(&spine, HashAlgorithm::Blake3, 3).unwrap();
        (dir, store)
    }

    fn sample_objects(store: &CompositeObjectStore) -> Vec<SyncObject> {
        let blob = store
            .write_object(ObjectType::Blob, b"hello sync\n")
            .unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "hello.txt".to_string(),
                    object_id: blob,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree,
            vec![],
            "Test".to_string(),
            "test@example.com".to_string(),
            7,
            "sample".to_string(),
        );
        let commit_id = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();
        vec![
            SyncObject {
                object_type: ObjectType::Blob,
                object_id: blob,
                payload: b"hello sync\n".to_vec(),
            },
            SyncObject {
                object_type: ObjectType::Tree,
                object_id: tree,
                payload: serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "hello.txt".to_string(),
                    object_id: blob,
                }]),
            },
            SyncObject {
                object_type: ObjectType::Commit,
                object_id: commit_id,
                payload: serialize_commit(&commit),
            },
        ]
    }

    // ===== Codec tests =====

    /// Cross-language contract: these domain-separated OID vectors are pinned
    /// by the spine-web sync codec tests (`src/lib/spine-sync/codec.test.ts`).
    /// Any change to `ObjectId::compute` here must be mirrored there.
    #[test]
    fn test_cross_language_oid_fixtures_match_spine_web() {
        let payload = b"hello spine sync\n";
        assert_eq!(
            ObjectId::compute(HashAlgorithm::Blake3, ObjectType::Blob, payload).to_hex(),
            "f10d63b251539d9938a4fe3249c3d43f0b426628ba422666636c1122d2243a3d"
        );
        assert_eq!(
            ObjectId::compute(HashAlgorithm::Sha256, ObjectType::Blob, payload).to_hex(),
            "7f72afa11fc213d568d068682c9a6f67486c7e0d9c0afd84a2797c691cb3c32d"
        );
        let tree_payload = serialize_tree(&[TreeEntry {
            mode: FileMode::Regular,
            name: "hello.txt".to_string(),
            object_id: ObjectId::compute(HashAlgorithm::Blake3, ObjectType::Blob, payload),
        }]);
        assert_eq!(tree_payload.len(), 51);
        assert_eq!(
            ObjectId::compute(HashAlgorithm::Blake3, ObjectType::Tree, &tree_payload).to_hex(),
            "82c391f8f65f2914e96ed97690e79c1061598f4558727dbb795504d6a9acb910"
        );
        let mut binary: Vec<u8> = (0u8..=255).collect();
        binary.extend_from_slice(b"tail");
        assert_eq!(binary.len(), 260);
        assert_eq!(
            ObjectId::compute(HashAlgorithm::Blake3, ObjectType::Blob, &binary).to_hex(),
            "8ed38d37e11b8cf87b8d62bbf9f76c5aba4a4ef9c6b660f212460a9cb74efd77"
        );
    }

    #[test]
    fn test_sync_stream_roundtrip() {
        let (_dir, store) = fresh_store();
        let objects = sample_objects(&store);
        let encoded = encode_sync_stream(HashAlgorithm::Blake3, &objects).unwrap();
        let decoded = decode_sync_stream(&encoded).unwrap();
        assert_eq!(decoded.algorithm, HashAlgorithm::Blake3);
        assert_eq!(decoded.objects, objects);

        // Empty stream is valid.
        let empty = encode_sync_stream(HashAlgorithm::Sha256, &[]).unwrap();
        let decoded_empty = decode_sync_stream(&empty).unwrap();
        assert_eq!(decoded_empty.algorithm, HashAlgorithm::Sha256);
        assert!(decoded_empty.objects.is_empty());
    }

    #[test]
    fn test_sync_stream_rejects_corruption() {
        let (_dir, store) = fresh_store();
        let objects = sample_objects(&store);
        let valid = encode_sync_stream(HashAlgorithm::Blake3, &objects).unwrap();

        // Bad magic.
        let mut bad = valid.clone();
        bad[0] = b'X';
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::InvalidMagic)
        ));

        // Unsupported version.
        let mut bad = valid.clone();
        bad[SYNC_STREAM_MAGIC.len()] = 2;
        bad[SYNC_STREAM_MAGIC.len() + 1] = 0;
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::UnsupportedVersion(2))
        ));

        // Bad algorithm byte.
        let mut bad = valid.clone();
        bad[SYNC_STREAM_MAGIC.len() + 2] = 9;
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::InvalidAlgorithm(9))
        ));

        // Stream cut inside the last record's payload: the declared payload
        // length no longer fits the remaining bytes.
        let truncated = valid[..valid.len() - 10].to_vec();
        assert!(matches!(
            decode_sync_stream(&truncated),
            Err(SyncError::PayloadTooLong(_))
        ));

        // Header-only stream declaring one record: missing record bytes.
        let mut header_only = Vec::new();
        header_only.extend_from_slice(SYNC_STREAM_MAGIC);
        header_only.extend_from_slice(&1u16.to_le_bytes());
        header_only.push(HashAlgorithm::Blake3 as u8);
        header_only.extend_from_slice(&1u32.to_le_bytes());
        assert!(matches!(
            decode_sync_stream(&header_only),
            Err(SyncError::Truncated { .. })
        ));

        // Trailing bytes.
        let mut with_trailing = valid.clone();
        with_trailing.push(b'!');
        assert!(matches!(
            decode_sync_stream(&with_trailing),
            Err(SyncError::TrailingBytes(1))
        ));

        // Implausible declared count.
        let mut bad = valid.clone();
        let count_offset = SYNC_STREAM_MAGIC.len() + 3;
        bad[count_offset] = 0xFF;
        bad[count_offset + 1] = 0xFF;
        bad[count_offset + 2] = 0xFF;
        bad[count_offset + 3] = 0x7F;
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::CountExceedsBound(_))
        ));

        // Payload byte flipped => OID mismatch (checked before checksum).
        let mut bad = valid.clone();
        // First record payload starts at SYNC_HEADER_SIZE + type(1) + oid(32) + len(8).
        bad[SYNC_HEADER_SIZE + SYNC_MIN_RECORD_SIZE] ^= 0x01;
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::OidMismatch { .. })
        ));

        // Trailer flipped => checksum mismatch (payloads intact).
        let mut bad = valid.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0x01;
        assert!(matches!(
            decode_sync_stream(&bad),
            Err(SyncError::ChecksumMismatch { .. })
        ));
    }

    // ===== Validation tests =====

    #[test]
    fn test_repo_slug_validation() {
        assert!(validate_repo_slug("alice/proj").is_ok());
        assert!(validate_repo_slug("a/b").is_ok());
        assert!(validate_repo_slug("").is_err());
        assert!(validate_repo_slug("alice").is_err());
        assert!(validate_repo_slug("alice/proj/extra").is_err());
        assert!(validate_repo_slug("alice//proj").is_err());
        assert!(validate_repo_slug("../escape").is_err());
        assert!(validate_repo_slug("alice/../proj").is_err());
        assert!(validate_repo_slug("ali ce/proj").is_err());
        assert!(validate_repo_slug("alice/pro\tj").is_err());
        assert!(validate_repo_slug("alice\\proj").is_err());
        assert!(validate_repo_slug("alice:proj").is_err());
        assert!(validate_repo_slug(&format!("a{}/b", "x".repeat(101))).is_err());
    }

    #[test]
    fn test_sync_ref_name_validation() {
        assert!(validate_sync_ref_name("refs/heads/main").is_ok());
        assert!(validate_sync_ref_name("refs/heads/feature/login").is_ok());
        assert!(validate_sync_ref_name("refs/tags/v1.0").is_ok());
        assert!(validate_sync_ref_name("refs/tags/v1/rc1").is_ok());

        assert!(validate_sync_ref_name("refs/heads/").is_err());
        assert!(validate_sync_ref_name("refs/tags/").is_err());
        assert!(validate_sync_ref_name("heads/main").is_err());
        assert!(validate_sync_ref_name("refs/remotes/origin/main").is_err());
        assert!(validate_sync_ref_name("refs/heads/../main").is_err());
        assert!(validate_sync_ref_name("refs/heads/feature/../main").is_err());
        assert!(validate_sync_ref_name("refs/heads/a.lock").is_err());
        assert!(validate_sync_ref_name("refs/heads/.hidden").is_err());
        assert!(validate_sync_ref_name("refs/heads/feature/.git").is_err());
        assert!(validate_sync_ref_name("refs/heads/a\\b").is_err());
        assert!(validate_sync_ref_name("refs/heads/a:b").is_err());
        assert!(validate_sync_ref_name("refs/heads/a b").is_err());
        assert!(validate_sync_ref_name("refs/heads/a\nb").is_err());
        assert!(validate_sync_ref_name("").is_err());
    }

    // ===== Test reference forge =====
    //
    // A minimal HTTP/1.1 server implementing the /spine-sync/* protocol over
    // a real temp-dir CompositeObjectStore. It enforces the same server-side
    // semantics the spine-web implementation must provide, pinning the
    // protocol contract for the Rust client.

    struct ForgeState {
        store: Arc<CompositeObjectStore>,
        refs: Mutex<BTreeMap<String, ObjectId>>,
        default_branch: String,
        require_token: Option<String>,
    }

    struct TestForge {
        state: Arc<ForgeState>,
        port: u16,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
        _dir: tempfile::TempDir,
    }

    impl TestForge {
        fn spawn(require_token: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let spine_dir = dir.path().join(".spine");
            std::fs::create_dir_all(&spine_dir).unwrap();
            let store =
                Arc::new(CompositeObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap());
            let state = Arc::new(ForgeState {
                store,
                refs: Mutex::new(BTreeMap::new()),
                default_branch: "main".to_string(),
                require_token: require_token.map(|s| s.to_string()),
            });

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();

            let shutdown = Arc::new(AtomicBool::new(false));
            let state_bg = Arc::clone(&state);
            let shutdown_bg = Arc::clone(&shutdown);
            let thread = std::thread::spawn(move || {
                while !shutdown_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            handle_connection(stream, &state_bg, &shutdown_bg);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        // Windows accept() can surface transient resets for
                        // backlog entries that were aborted before acceptance;
                        // keep serving instead of tearing down the forge.
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionAborted
                                    | std::io::ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                state,
                port,
                shutdown,
                thread: Some(thread),
                _dir: dir,
            }
        }

        fn base_url(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }

        fn set_ref(&self, name: &str, oid: ObjectId) {
            self.state
                .refs
                .lock()
                .unwrap()
                .insert(name.to_string(), oid);
        }

        fn get_ref(&self, name: &str) -> Option<ObjectId> {
            self.state.refs.lock().unwrap().get(name).copied()
        }

        fn write_blob(&self, content: &[u8]) -> ObjectId {
            self.state
                .store
                .write_object(ObjectType::Blob, content)
                .unwrap()
        }

        fn seed_commit(&self, parents: &[ObjectId], files: &[(&str, &[u8])]) -> ObjectId {
            let store = &self.state.store;
            let mut entries = Vec::new();
            for (name, content) in files {
                let blob = store.write_object(ObjectType::Blob, content).unwrap();
                entries.push(TreeEntry {
                    mode: FileMode::Regular,
                    name: name.to_string(),
                    object_id: blob,
                });
            }
            let tree = store
                .write_object(ObjectType::Tree, &serialize_tree(&entries))
                .unwrap();
            let commit = Commit::new_simple(
                tree,
                parents.to_vec(),
                "Test Author".to_string(),
                "test@example.com".to_string(),
                1,
                "seed commit".to_string(),
            );
            store
                .write_object(ObjectType::Commit, &serialize_commit(&commit))
                .unwrap()
        }
    }

    impl Drop for TestForge {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    struct ParsedRequest {
        method: String,
        path: String,
        query: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// Max idle time before an unused keep-alive connection is closed.
    const FORGE_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    /// Read slice length; short slices let the handler observe shutdown quickly.
    const FORGE_READ_SLICE: std::time::Duration = std::time::Duration::from_millis(100);

    fn idle_expired(shutdown: &AtomicBool, deadline: std::time::Instant) -> bool {
        shutdown.load(Ordering::Relaxed) || std::time::Instant::now() > deadline
    }

    /// Read timeouts surface as `TimedOut` on some platforms and `WouldBlock`
    /// on others; both mean "no data yet, keep waiting until the deadline".
    fn is_read_timeout(e: &std::io::Error) -> bool {
        matches!(
            e.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        )
    }

    fn read_request(
        stream: &mut TcpStream,
        shutdown: &AtomicBool,
        deadline: std::time::Instant,
    ) -> Option<ParsedRequest> {
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > 1024 * 1024 {
                return None;
            }
            match stream.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(e) if is_read_timeout(&e) => {
                    if idle_expired(shutdown, deadline) {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = head.split("\r\n");
        let request_line = lines.next()?;
        let mut parts = request_line.split(' ');
        let method = parts.next()?.to_string();
        let full_path = parts.next()?.to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_lowercase(), v.trim().to_string());
            }
        }
        let (path, query) = match full_path.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (full_path, String::new()),
        };
        let content_length: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = buf[header_end + 4..].to_vec();
        while body.len() < content_length {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => body.extend_from_slice(&tmp[..n]),
                Err(e) if is_read_timeout(&e) => {
                    if idle_expired(shutdown, deadline) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        body.truncate(content_length);
        Some(ParsedRequest {
            method,
            path,
            query,
            headers,
            body,
        })
    }

    fn send_response(
        stream: &mut TcpStream,
        status: u16,
        content_type: &str,
        body: &[u8],
        close: bool,
    ) {
        let connection_line = if close { "Connection: close\r\n" } else { "" };
        let head = if status == 204 {
            format!("HTTP/1.1 204 No Content\r\n{}\r\n", connection_line)
        } else {
            let reason = match status {
                200 => "OK",
                400 => "Bad Request",
                401 => "Unauthorized",
                404 => "Not Found",
                _ => "Internal Server Error",
            };
            format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}\r\n",
                status,
                reason,
                content_type,
                body.len(),
                connection_line
            )
        };
        let _ = stream.write_all(head.as_bytes());
        if status != 204 {
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
    }

    fn json_error(stream: &mut TcpStream, status: u16, message: &str, close: bool) {
        let body = json!({ "error": message }).to_string();
        send_response(stream, status, "application/json", body.as_bytes(), close);
    }

    fn query_param(query: &str, key: &str) -> Option<String> {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    }

    fn parse_oid_list(value: &serde_json::Value) -> Option<Vec<ObjectId>> {
        let arr = value.as_array()?;
        let mut out = Vec::with_capacity(arr.len());
        for v in arr {
            out.push(ObjectId::from_hex(v.as_str()?).ok()?);
        }
        Some(out)
    }

    fn handle_connection(
        mut stream: TcpStream,
        state: &Arc<ForgeState>,
        shutdown: &Arc<AtomicBool>,
    ) {
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(FORGE_READ_SLICE)).ok();
        // HTTP/1.1 keep-alive loop: serve successive requests on one
        // connection (matching real forge behavior) until the client closes,
        // the connection goes idle, or the forge shuts down.
        let mut deadline = std::time::Instant::now() + FORGE_IDLE_TIMEOUT;
        while let Some(req) = read_request(&mut stream, shutdown, deadline) {
            let close = req
                .headers
                .get("connection")
                .map(|v| v.eq_ignore_ascii_case("close"))
                .unwrap_or(false);
            dispatch(&mut stream, state, &req, close);
            if close {
                break;
            }
            deadline = std::time::Instant::now() + FORGE_IDLE_TIMEOUT;
        }
    }

    fn dispatch(stream: &mut TcpStream, state: &Arc<ForgeState>, req: &ParsedRequest, close: bool) {
        if let Some(tok) = &state.require_token {
            let authorized = req
                .headers
                .get("authorization")
                .map(|v| v == &format!("Bearer {}", tok))
                .unwrap_or(false);
            if !authorized {
                json_error(stream, 401, "unauthorized", close);
                return;
            }
        }
        let repo = query_param(&req.query, "repo").unwrap_or_default();
        if repo != TEST_REPO {
            json_error(stream, 404, "repo not found", close);
            return;
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/spine-sync/refs") => handle_refs(stream, state, close),
            ("POST", "/spine-sync/objects/check") => handle_check(stream, state, &req.body, close),
            ("POST", "/spine-sync/objects") => handle_upload(stream, state, &req.body, close),
            ("POST", "/spine-sync/fetch") => handle_fetch(stream, state, &req.body, close),
            ("POST", "/spine-sync/push") => handle_push(stream, state, &req.body, close),
            _ => json_error(stream, 404, "not found", close),
        }
    }

    fn handle_refs(stream: &mut TcpStream, state: &Arc<ForgeState>, close: bool) {
        let refs = state.refs.lock().unwrap();
        let mut map = serde_json::Map::new();
        for (k, v) in refs.iter() {
            map.insert(k.clone(), json!(v.to_hex()));
        }
        let body = json!({
            "repo": TEST_REPO,
            "default_branch": state.default_branch,
            "refs": serde_json::Value::Object(map),
        })
        .to_string();
        send_response(stream, 200, "application/json", body.as_bytes(), close);
    }

    fn handle_check(stream: &mut TcpStream, state: &Arc<ForgeState>, body: &[u8], close: bool) {
        let parsed: serde_json::Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return json_error(stream, 400, "invalid json", close),
        };
        let oids = match parsed.get("oids").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => return json_error(stream, 400, "missing 'oids' array", close),
        };
        if oids.len() > MAX_CHECK_BATCH {
            return json_error(stream, 400, "too many oids", close);
        }
        let mut missing = Vec::new();
        for v in oids {
            let hex = match v.as_str() {
                Some(h) => h,
                None => return json_error(stream, 400, "oid must be a hex string", close),
            };
            let oid = match ObjectId::from_hex(hex) {
                Ok(o) => o,
                Err(_) => return json_error(stream, 400, "invalid oid hex", close),
            };
            if !state.store.has_object(&oid) {
                missing.push(json!(hex));
            }
        }
        let body = json!({ "missing": missing }).to_string();
        send_response(stream, 200, "application/json", body.as_bytes(), close);
    }

    fn handle_upload(stream: &mut TcpStream, state: &Arc<ForgeState>, body: &[u8], close: bool) {
        let stream_decoded = match decode_sync_stream(body) {
            Ok(s) => s,
            Err(e) => {
                return json_error(stream, 400, &format!("invalid sync stream: {}", e), close)
            }
        };
        if stream_decoded.algorithm != state.store.algorithm() {
            return json_error(stream, 400, "hash algorithm mismatch", close);
        }
        let mut accepted = 0usize;
        for obj in &stream_decoded.objects {
            let written = match state.store.write_object(obj.object_type, &obj.payload) {
                Ok(id) => id,
                Err(_) => return json_error(stream, 500, "store write failed", close),
            };
            if written != obj.object_id {
                return json_error(stream, 400, "object hash mismatch on store", close);
            }
            accepted += 1;
        }
        let body = json!({ "accepted": accepted }).to_string();
        send_response(stream, 200, "application/json", body.as_bytes(), close);
    }

    fn handle_fetch(stream: &mut TcpStream, state: &Arc<ForgeState>, body: &[u8], close: bool) {
        let parsed: serde_json::Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return json_error(stream, 400, "invalid json", close),
        };
        let want = match parse_oid_list(parsed.get("want").unwrap_or(&serde_json::Value::Null)) {
            Some(w) => w,
            None => return json_error(stream, 400, "invalid 'want' list", close),
        };
        let have = match parse_oid_list(parsed.get("have").unwrap_or(&serde_json::Value::Null)) {
            Some(h) => h,
            None => return json_error(stream, 400, "invalid 'have' list", close),
        };
        if want.is_empty() {
            return json_error(stream, 400, "want must not be empty", close);
        }
        for w in &want {
            match state.store.read_object_type(w) {
                Ok(ObjectType::Commit) => {}
                Ok(_) => return json_error(stream, 400, "want must be a commit", close),
                Err(_) => return json_error(stream, 400, "want object not found", close),
            }
        }
        let delta = match spine_net::compute_missing_objects(&state.store, &want, &have) {
            Ok(d) => d,
            Err(_) => return json_error(stream, 500, "negotiation failed", close),
        };
        if delta.is_empty() {
            return send_response(stream, 204, "application/octet-stream", b"", close);
        }
        let mut objects = Vec::with_capacity(delta.len());
        for oid in &delta {
            let (object_type, payload) = match state.store.read_object(oid) {
                Ok(v) => v,
                Err(_) => return json_error(stream, 500, "object read failed", close),
            };
            objects.push(SyncObject {
                object_type,
                object_id: *oid,
                payload,
            });
        }
        let encoded = match encode_sync_stream(state.store.algorithm(), &objects) {
            Ok(b) => b,
            Err(_) => return json_error(stream, 500, "encode failed", close),
        };
        send_response(stream, 200, "application/octet-stream", &encoded, close);
    }

    fn handle_push(stream: &mut TcpStream, state: &Arc<ForgeState>, body: &[u8], close: bool) {
        let parsed: serde_json::Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => return json_error(stream, 400, "invalid json", close),
        };
        let updates = match parsed.get("ref_updates").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => return json_error(stream, 400, "missing 'ref_updates' array", close),
        };
        let mut results = Vec::new();
        let mut refs = state.refs.lock().unwrap();
        for u in updates {
            let ref_name = match u.get("ref").and_then(|v| v.as_str()) {
                Some(r) => r.to_string(),
                None => {
                    results.push(
                        json!({ "ref": null, "accepted": false, "reason": "invalid-request" }),
                    );
                    continue;
                }
            };
            let new_oid = match u
                .get("new_oid")
                .and_then(|v| v.as_str())
                .and_then(|h| ObjectId::from_hex(h).ok())
            {
                Some(o) => o,
                None => {
                    results.push(
                        json!({ "ref": ref_name, "accepted": false, "reason": "invalid-oid" }),
                    );
                    continue;
                }
            };
            let old_oid = match u.get("old_oid") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => match v.as_str().and_then(|h| ObjectId::from_hex(h).ok()) {
                    Some(o) => Some(o),
                    None => {
                        results.push(
                            json!({ "ref": ref_name, "accepted": false, "reason": "invalid-oid" }),
                        );
                        continue;
                    }
                },
            };
            let force = u.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

            if validate_sync_ref_name(&ref_name).is_err() {
                results
                    .push(json!({ "ref": ref_name, "accepted": false, "reason": "invalid-ref" }));
                continue;
            }
            match state.store.read_object_type(&new_oid) {
                Ok(ObjectType::Commit) | Ok(ObjectType::Tag) => {}
                Ok(_) => {
                    results.push(json!({
                        "ref": ref_name,
                        "accepted": false,
                        "reason": "invalid-object-type",
                    }));
                    continue;
                }
                Err(_) => {
                    results.push(json!({
                        "ref": ref_name,
                        "accepted": false,
                        "reason": "object-not-found",
                    }));
                    continue;
                }
            }

            let current = refs.get(&ref_name).copied();
            let (accepted, reason): (bool, Option<&str>) = match current {
                None => (true, None),
                Some(cur) => {
                    if force {
                        (true, None)
                    } else if let Some(old) = old_oid {
                        if old != cur {
                            (false, Some("stale-old"))
                        } else if spine_history::is_ancestor(&*state.store, &cur, &new_oid)
                            .unwrap_or(false)
                        {
                            (true, None)
                        } else {
                            (false, Some("non-fast-forward"))
                        }
                    } else if spine_history::is_ancestor(&*state.store, &cur, &new_oid)
                        .unwrap_or(false)
                    {
                        (true, None)
                    } else {
                        (false, Some("non-fast-forward"))
                    }
                }
            };
            if accepted {
                refs.insert(ref_name.clone(), new_oid);
            }
            results.push(json!({
                "ref": ref_name,
                "accepted": accepted,
                "reason": reason,
            }));
        }
        drop(refs);
        let body = json!({ "results": results }).to_string();
        send_response(stream, 200, "application/json", body.as_bytes(), close);
    }

    // ===== End-to-end client tests =====

    fn seed_local_repo(store: &CompositeObjectStore, content: &[u8]) -> ObjectId {
        let blob = store.write_object(ObjectType::Blob, content).unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "f.txt".to_string(),
                    object_id: blob,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree,
            vec![],
            "Test Author".to_string(),
            "test@example.com".to_string(),
            1,
            "seed".to_string(),
        );
        store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap()
    }

    fn write_local_ref(spine_dir: &std::path::Path, rel: &str, oid: ObjectId) {
        let path = spine_dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("{}\n", oid)).unwrap();
    }

    #[tokio::test]
    async fn test_resolve_sync_protocol_decisions() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        let client = SyncClient::new(&forge.base_url(), None);

        // No native sync refs + no force => JSON fallback (web-managed repo).
        let decision = resolve_sync_protocol(&client, TEST_REPO, "main", false)
            .await
            .unwrap();
        assert!(matches!(decision, SyncProtocolDecision::Json { .. }));

        // Repo carrying native sync state => stays native.
        forge.set_ref("refs/heads/main", a);
        let decision = resolve_sync_protocol(&client, TEST_REPO, "main", false)
            .await
            .unwrap();
        assert_eq!(decision, SyncProtocolDecision::Native);

        // Explicit --native-sync always wins (even with no refs).
        let forge_empty = TestForge::spawn(None);
        let client_empty = SyncClient::new(&forge_empty.base_url(), None);
        let decision = resolve_sync_protocol(&client_empty, TEST_REPO, "main", true)
            .await
            .unwrap();
        assert_eq!(decision, SyncProtocolDecision::Native);

        // Unreachable server + no force => JSON fallback.
        let unreachable = SyncClient::new("http://127.0.0.1:1", None);
        let decision = resolve_sync_protocol(&unreachable, TEST_REPO, "main", false)
            .await
            .unwrap();
        assert!(matches!(decision, SyncProtocolDecision::Json { .. }));

        // Unreachable server + force => propagate the error.
        let err = resolve_sync_protocol(&unreachable, TEST_REPO, "main", true)
            .await
            .unwrap_err();
        assert!(format!("{:#}", err).contains("--native-sync"));
    }

    #[tokio::test]
    async fn test_cmd_native_push_flow() {
        let forge = TestForge::spawn(None);
        let client = SyncClient::new(&forge.base_url(), None);

        let dir = tempfile::tempdir().unwrap();
        let spine_dir = dir.path().join(".spine");
        std::fs::create_dir_all(&spine_dir).unwrap();
        let store = CompositeObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();

        // Seed local commit A and its branch ref.
        let a = seed_local_repo(&store, b"A\n");
        write_local_ref(&spine_dir, "refs/heads/main", a);

        // Push #1: no tracking ref yet => full closure upload + ref creation.
        cmd_native_push(
            &client, &store, TEST_REPO, &spine_dir, "origin", "main", false, None,
        )
        .await
        .unwrap();
        assert_eq!(forge.get_ref("refs/heads/main"), Some(a));
        let tracking_path = spine_dir
            .join("refs")
            .join("remotes")
            .join("origin")
            .join("main");
        assert!(tracking_path.exists(), "remote-tracking ref written");
        assert_eq!(
            ObjectId::from_hex(std::fs::read_to_string(&tracking_path).unwrap().trim()).unwrap(),
            a
        );

        // Push #2: up-to-date => no-op accepted, tracking unchanged.
        cmd_native_push(
            &client, &store, TEST_REPO, &spine_dir, "origin", "main", false, None,
        )
        .await
        .unwrap();
        assert_eq!(forge.get_ref("refs/heads/main"), Some(a));

        // Advance local to B; push #3 fast-forwards.
        let b = local_commit_on_top(&store, a, "f.txt", b"B\n", "B");
        write_local_ref(&spine_dir, "refs/heads/main", b);
        cmd_native_push(
            &client, &store, TEST_REPO, &spine_dir, "origin", "main", false, None,
        )
        .await
        .unwrap();
        assert_eq!(forge.get_ref("refs/heads/main"), Some(b));
        assert_eq!(
            ObjectId::from_hex(std::fs::read_to_string(&tracking_path).unwrap().trim()).unwrap(),
            b
        );

        // Server diverges (C on top of A); push with stale tracking => rejected.
        let c = forge.seed_commit(&[a], &[("f.txt", b"C\n")]);
        forge.set_ref("refs/heads/main", c);
        let err = cmd_native_push(
            &client, &store, TEST_REPO, &spine_dir, "origin", "main", false, None,
        )
        .await
        .unwrap_err();
        let msg = format!("{:#}", err);
        assert!(msg.contains("stale-old"), "unexpected error: {}", msg);
        assert_eq!(forge.get_ref("refs/heads/main"), Some(c), "ref untouched");

        // Wrong explicit lease => rejected before any ref change.
        let err = cmd_native_push(
            &client,
            &store,
            TEST_REPO,
            &spine_dir,
            "origin",
            "main",
            false,
            Some(&a.to_hex()),
        )
        .await
        .unwrap_err();
        assert!(format!("{:#}", err).contains("stale-old"));

        // Force push overrides the divergence.
        cmd_native_push(
            &client, &store, TEST_REPO, &spine_dir, "origin", "main", true, None,
        )
        .await
        .unwrap();
        assert_eq!(forge.get_ref("refs/heads/main"), Some(b));
        assert_eq!(
            ObjectId::from_hex(std::fs::read_to_string(&tracking_path).unwrap().trim()).unwrap(),
            b
        );
    }

    /// Sets up a local repo skeleton (store + refs + worktree) for pull tests.
    struct LocalRepo {
        _dir: tempfile::TempDir,
        spine_dir: PathBuf,
        worktree: PathBuf,
        store: CompositeObjectStore,
    }

    impl LocalRepo {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let spine_dir = dir.path().join(".spine");
            let worktree = dir.path().join("worktree");
            std::fs::create_dir_all(&spine_dir).unwrap();
            std::fs::create_dir_all(&worktree).unwrap();
            let store = CompositeObjectStore::new(&spine_dir, HashAlgorithm::Blake3, 3).unwrap();
            Self {
                _dir: dir,
                spine_dir,
                worktree,
                store,
            }
        }

        fn set_branch(&self, branch: &str, oid: ObjectId) {
            write_local_ref(&self.spine_dir, &format!("refs/heads/{}", branch), oid);
        }

        fn branch(&self, branch: &str) -> Option<ObjectId> {
            let path = self.spine_dir.join("refs").join("heads").join(branch);
            std::fs::read_to_string(path)
                .ok()
                .and_then(|s| ObjectId::from_hex(s.trim()).ok())
        }

        fn tracking(&self, remote: &str, branch: &str) -> Option<ObjectId> {
            let path = self
                .spine_dir
                .join("refs")
                .join("remotes")
                .join(remote)
                .join(branch);
            std::fs::read_to_string(path)
                .ok()
                .and_then(|s| ObjectId::from_hex(s.trim()).ok())
        }
    }

    #[tokio::test]
    async fn test_cmd_native_pull_fast_forwards_worktree() {
        let forge = TestForge::spawn(None);
        let client = SyncClient::new(&forge.base_url(), None);
        let local = LocalRepo::new();

        // Seed local commit A and publish it to the forge.
        let a = seed_local_repo(&local.store, b"A\n");
        local.set_branch("main", a);
        cmd_native_push(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            "origin",
            "main",
            false,
            None,
        )
        .await
        .unwrap();

        // Forge advances main to B (child of A).
        let b = forge.seed_commit(&[a], &[("f.txt", b"B\n")]);
        forge.set_ref("refs/heads/main", b);

        cmd_native_pull(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            &local.spine_dir,
            &local.worktree,
            "origin",
            "main",
        )
        .await
        .unwrap();

        assert_eq!(local.branch("main"), Some(b), "local branch fast-forwarded");
        assert_eq!(
            local.tracking("origin", "main"),
            Some(b),
            "tracking ref updated"
        );
        let worktree_file = std::fs::read(local.worktree.join("f.txt")).unwrap();
        assert_eq!(worktree_file, b"B\n", "worktree checked out at remote tip");
        assert!(local.store.has_object(&b), "remote objects ingested");
    }

    #[tokio::test]
    async fn test_cmd_native_pull_up_to_date_and_missing_branch() {
        let forge = TestForge::spawn(None);
        let client = SyncClient::new(&forge.base_url(), None);
        let local = LocalRepo::new();

        let a = seed_local_repo(&local.store, b"A\n");
        local.set_branch("main", a);
        cmd_native_push(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            "origin",
            "main",
            false,
            None,
        )
        .await
        .unwrap();

        // Up to date: no changes, refs untouched.
        cmd_native_pull(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            &local.spine_dir,
            &local.worktree,
            "origin",
            "main",
        )
        .await
        .unwrap();
        assert_eq!(local.branch("main"), Some(a));

        // Remote branch missing: friendly no-op.
        let forge2 = TestForge::spawn(None);
        let client2 = SyncClient::new(&forge2.base_url(), None);
        cmd_native_pull(
            &client2,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            &local.spine_dir,
            &local.worktree,
            "origin",
            "feature",
        )
        .await
        .unwrap();
        assert_eq!(local.branch("main"), Some(a), "refs untouched");
    }

    #[tokio::test]
    async fn test_cmd_native_pull_diverged_defers_to_merge() {
        let forge = TestForge::spawn(None);
        let client = SyncClient::new(&forge.base_url(), None);
        let local = LocalRepo::new();

        let a = seed_local_repo(&local.store, b"A\n");
        local.set_branch("main", a);
        cmd_native_push(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            "origin",
            "main",
            false,
            None,
        )
        .await
        .unwrap();

        // Forge advances to C; local advances to B (divergent).
        let c = forge.seed_commit(&[a], &[("f.txt", b"C\n")]);
        forge.set_ref("refs/heads/main", c);
        let b = local_commit_on_top(&local.store, a, "f.txt", b"B\n", "B");
        local.set_branch("main", b);

        let err = cmd_native_pull(
            &client,
            &local.store,
            TEST_REPO,
            &local.spine_dir,
            &local.spine_dir,
            &local.worktree,
            "origin",
            "main",
        )
        .await
        .unwrap_err();
        let msg = format!("{:#}", err);
        assert!(msg.contains("diverged"), "unexpected error: {}", msg);
        assert!(
            msg.contains("nerve merge"),
            "missing merge guidance: {}",
            msg
        );

        // Local branch untouched; tracking updated; remote objects fetched.
        assert_eq!(local.branch("main"), Some(b));
        assert_eq!(local.tracking("origin", "main"), Some(c));
        assert!(
            local.store.has_object(&c),
            "remote tip fetched for offline merge"
        );
    }

    #[tokio::test]
    async fn test_cmd_native_clone_fetches_history_and_checks_out() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let dest_root = tempfile::tempdir().unwrap();
        let dest = dest_root.path().join("cloned");

        let outcome = cmd_native_clone(
            &client,
            TEST_REPO,
            "http://forge.example/repo/alice/proj",
            &dest,
        )
        .await
        .unwrap();
        assert!(outcome.cloned);
        assert_eq!(outcome.branch.as_deref(), Some("main"));
        assert_eq!(outcome.tip, Some(a));
        assert_eq!(outcome.objects, 3);

        // Repository skeleton + refs + HEAD.
        let spine = dest.join(".spine");
        assert!(spine.join("objects").is_dir());
        assert_eq!(
            std::fs::read_to_string(spine.join("HEAD")).unwrap(),
            "ref: refs/heads/main\n"
        );
        assert_eq!(
            ObjectId::from_hex(
                std::fs::read_to_string(spine.join("refs").join("heads").join("main"))
                    .unwrap()
                    .trim()
            )
            .unwrap(),
            a
        );
        assert_eq!(
            ObjectId::from_hex(
                std::fs::read_to_string(
                    spine
                        .join("refs")
                        .join("remotes")
                        .join("origin")
                        .join("main")
                )
                .unwrap()
                .trim()
            )
            .unwrap(),
            a
        );

        // Working tree checked out at the tip.
        assert_eq!(std::fs::read(dest.join("f.txt")).unwrap(), b"A\n");

        // Objects ingested.
        let store = CompositeObjectStore::new(&spine, HashAlgorithm::Blake3, 3).unwrap();
        assert!(store.has_object(&a));

        // Origin remote configured.
        let config = std::fs::read_to_string(spine.join("spine.toml")).unwrap();
        assert!(
            config.contains("forge.example"),
            "config missing remote: {}",
            config
        );
    }

    #[tokio::test]
    async fn test_cmd_native_clone_falls_back_when_no_sync_state() {
        // Empty repository (no refs) => not cloned, no destination created.
        let forge = TestForge::spawn(None);
        let client = SyncClient::new(&forge.base_url(), None);
        let dest_root = tempfile::tempdir().unwrap();
        let dest = dest_root.path().join("empty-clone");
        let outcome = cmd_native_clone(&client, TEST_REPO, "http://x/repo/a/b", &dest)
            .await
            .unwrap();
        assert!(!outcome.cloned);
        assert!(
            !dest.exists(),
            "destination must not be created on fallback"
        );

        // Tags-only repository => no branch to check out => fallback.
        let forge2 = TestForge::spawn(None);
        let tagged = forge2.seed_commit(&[], &[("f.txt", b"T\n")]);
        forge2.set_ref("refs/tags/v1", tagged);
        let client2 = SyncClient::new(&forge2.base_url(), None);
        let dest2 = dest_root.path().join("tags-clone");
        let outcome2 = cmd_native_clone(&client2, TEST_REPO, "http://x/repo/a/b", &dest2)
            .await
            .unwrap();
        assert!(!outcome2.cloned);
        assert!(!dest2.exists());
    }

    #[tokio::test]
    async fn test_cmd_native_clone_picks_first_head_when_default_missing() {
        let forge = TestForge::spawn(None);
        // Forge advertises default_branch=main but only develop has a ref.
        let dev = forge.seed_commit(&[], &[("d.txt", b"D\n")]);
        forge.set_ref("refs/heads/develop", dev);

        let client = SyncClient::new(&forge.base_url(), None);
        let dest_root = tempfile::tempdir().unwrap();
        let dest = dest_root.path().join("dev-clone");
        let outcome = cmd_native_clone(
            &client,
            TEST_REPO,
            "http://forge.example/repo/alice/proj",
            &dest,
        )
        .await
        .unwrap();
        assert!(outcome.cloned);
        assert_eq!(outcome.branch.as_deref(), Some("develop"));
        assert_eq!(std::fs::read(dest.join("d.txt")).unwrap(), b"D\n");
    }

    #[tokio::test]
    async fn test_cmd_native_clone_refuses_existing_destination() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let dest_root = tempfile::tempdir().unwrap();
        let dest = dest_root.path().join("existing");
        std::fs::create_dir_all(&dest).unwrap();

        let err = cmd_native_clone(&client, TEST_REPO, "http://x/repo/a/b", &dest)
            .await
            .unwrap_err();
        assert!(format!("{:#}", err).contains("already exists"));
    }

    fn local_commit_on_top(
        store: &CompositeObjectStore,
        parent: ObjectId,
        file_name: &str,
        content: &[u8],
        message: &str,
    ) -> ObjectId {
        let blob = store.write_object(ObjectType::Blob, content).unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: file_name.to_string(),
                    object_id: blob,
                }]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree,
            vec![parent],
            "Test Author".to_string(),
            "test@example.com".to_string(),
            2,
            message.to_string(),
        );
        store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap()
    }

    #[tokio::test]
    async fn test_fetch_refs_and_pull_fresh_clone() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("hello.txt", b"hello spine\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let refs = client.fetch_refs(TEST_REPO).await.unwrap();
        assert_eq!(refs.refs.get("refs/heads/main"), Some(&a));
        assert_eq!(refs.default_branch.as_deref(), Some("main"));

        let (_dir, store) = fresh_store();
        let summary = sync_pull_objects(&client, &store, TEST_REPO, &[a], &[])
            .await
            .unwrap();
        assert!(!summary.up_to_date);
        assert_eq!(summary.fetched_objects, 3);
        assert!(store.has_object(&a));

        // Verify the ingested closure is intact and content-addressed correctly.
        let (t, payload) = store.read_object(&a).unwrap();
        assert_eq!(t, ObjectType::Commit);
        let commit = spine_format::deserialize_commit(&payload).unwrap();
        let (bt, bpayload) = store.read_object(&commit.root_tree).unwrap();
        assert_eq!(bt, ObjectType::Tree);
        let entries = spine_format::deserialize_tree(&bpayload).unwrap();
        assert_eq!(entries.len(), 1);
        let (blob_t, blob_payload) = store.read_object(&entries[0].object_id).unwrap();
        assert_eq!(blob_t, ObjectType::Blob);
        assert_eq!(blob_payload, b"hello spine\n");
    }

    #[tokio::test]
    async fn test_pull_up_to_date_returns_no_content() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        let first = sync_pull_objects(&client, &store, TEST_REPO, &[a], &[])
            .await
            .unwrap();
        assert!(!first.up_to_date);

        let second = sync_pull_objects(&client, &store, TEST_REPO, &[a], &[a])
            .await
            .unwrap();
        assert!(second.up_to_date);
        assert_eq!(second.fetched_objects, 0);
    }

    #[tokio::test]
    async fn test_push_fast_forward_stale_and_force() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        sync_pull_objects(&client, &store, TEST_REPO, &[a], &[])
            .await
            .unwrap();

        // Local commit B on top of A.
        let b = local_commit_on_top(&store, a, "f.txt", b"B\n", "B");
        let summary = sync_push_objects(&client, &store, TEST_REPO, b, &[a])
            .await
            .unwrap();
        assert_eq!(summary.delta_objects, 3);
        assert_eq!(summary.uploaded_objects, 3);
        assert!(!summary.nothing_to_upload);
        assert!(forge.state.store.has_object(&b));

        // Fast-forward A -> B accepted.
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(a),
                    new_oid: b,
                    force: false,
                }],
            )
            .await
            .unwrap();
        assert!(results[0].accepted);
        assert_eq!(results[0].reason, None);
        assert_eq!(forge.get_ref("refs/heads/main"), Some(b));

        // Server diverges: C on top of A.
        let c = forge.seed_commit(&[a], &[("f.txt", b"C\n")]);
        forge.set_ref("refs/heads/main", c);

        // Stale old_oid (A) vs current (C) => rejected.
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(a),
                    new_oid: b,
                    force: false,
                }],
            )
            .await
            .unwrap();
        assert!(!results[0].accepted);
        assert_eq!(results[0].reason.as_deref(), Some("stale-old"));
        assert_eq!(forge.get_ref("refs/heads/main"), Some(c));

        // Force update accepted.
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(a),
                    new_oid: b,
                    force: true,
                }],
            )
            .await
            .unwrap();
        assert!(results[0].accepted);
        assert_eq!(forge.get_ref("refs/heads/main"), Some(b));

        // Fast-forward from B to D accepted.
        let d = local_commit_on_top(&store, b, "f.txt", b"D\n", "D");
        sync_push_objects(&client, &store, TEST_REPO, d, &[a, b])
            .await
            .unwrap();
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(b),
                    new_oid: d,
                    force: false,
                }],
            )
            .await
            .unwrap();
        assert!(results[0].accepted);
        assert_eq!(forge.get_ref("refs/heads/main"), Some(d));

        // Non-descendant update rejected as non-fast-forward.
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(d),
                    new_oid: b,
                    force: false,
                }],
            )
            .await
            .unwrap();
        assert!(!results[0].accepted);
        assert_eq!(results[0].reason.as_deref(), Some("non-fast-forward"));
    }

    #[tokio::test]
    async fn test_push_deduplicates_objects_server_already_has() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("shared.txt", b"shared\n")]);
        forge.set_ref("refs/heads/main", a);
        // Server holds an object not reachable from any ref (simulating a
        // previously uploaded-but-unreferenced object).
        let dedup_blob = forge.write_blob(b"dedup\n");

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        sync_pull_objects(&client, &store, TEST_REPO, &[a], &[])
            .await
            .unwrap();

        // Local commit B adds a new file plus the same "dedup" blob content.
        let dedup_local = store.write_object(ObjectType::Blob, b"dedup\n").unwrap();
        assert_eq!(dedup_local, dedup_blob, "content addressing must dedup");
        let new_blob = store.write_object(ObjectType::Blob, b"new\n").unwrap();
        let tree = store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "dedup.txt".to_string(),
                        object_id: dedup_local,
                    },
                    TreeEntry {
                        mode: FileMode::Regular,
                        name: "new.txt".to_string(),
                        object_id: new_blob,
                    },
                ]),
            )
            .unwrap();
        let commit = Commit::new_simple(
            tree,
            vec![a],
            "Test Author".to_string(),
            "test@example.com".to_string(),
            3,
            "B with dedup".to_string(),
        );
        let b = store
            .write_object(ObjectType::Commit, &serialize_commit(&commit))
            .unwrap();

        // Delta = commit B + tree + new blob + dedup blob (4 objects);
        // server already has the dedup blob => only 3 uploaded.
        let summary = sync_push_objects(&client, &store, TEST_REPO, b, &[a])
            .await
            .unwrap();
        assert_eq!(summary.delta_objects, 4);
        assert_eq!(summary.deduped_objects, 1);
        assert_eq!(summary.uploaded_objects, 3);
    }

    #[tokio::test]
    async fn test_binary_blob_roundtrip_through_sync() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("init.txt", b"init\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        sync_pull_objects(&client, &store, TEST_REPO, &[a], &[])
            .await
            .unwrap();

        // Binary blob with NUL bytes and invalid UTF-8.
        let binary: Vec<u8> = (0u8..=255).collect();
        let b = local_commit_on_top(&store, a, "bin.dat", &binary, "binary");
        sync_push_objects(&client, &store, TEST_REPO, b, &[a])
            .await
            .unwrap();
        client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(a),
                    new_oid: b,
                    force: false,
                }],
            )
            .await
            .unwrap();

        // Fresh client fetches the pushed history byte-for-byte.
        let (_dir2, store2) = fresh_store();
        let summary = sync_pull_objects(&client, &store2, TEST_REPO, &[b], &[])
            .await
            .unwrap();
        assert!(!summary.up_to_date);
        let (t, payload) = store2.read_object(&b).unwrap();
        assert_eq!(t, ObjectType::Commit);
        let commit = spine_format::deserialize_commit(&payload).unwrap();
        let (_, tree_payload) = store2.read_object(&commit.root_tree).unwrap();
        let entries = spine_format::deserialize_tree(&tree_payload).unwrap();
        let (_, blob_payload) = store2.read_object(&entries[0].object_id).unwrap();
        assert_eq!(blob_payload, binary);
    }

    #[tokio::test]
    async fn test_fetch_rejects_unknown_want() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        let unknown = ObjectId::from_bytes([9u8; 32]);
        let err = sync_pull_objects(&client, &store, TEST_REPO, &[unknown], &[])
            .await
            .unwrap_err();
        let msg = format!("{:#}", err);
        assert!(msg.contains("HTTP 400"), "unexpected error: {}", msg);
    }

    #[tokio::test]
    async fn test_bearer_auth_required_when_configured() {
        let forge = TestForge::spawn(Some("sekrit-token"));
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let anon = SyncClient::new(&forge.base_url(), None);
        let err = anon.fetch_refs(TEST_REPO).await.unwrap_err();
        assert!(format!("{:#}", err).contains("HTTP 401"));

        let authed = SyncClient::new(&forge.base_url(), Some("sekrit-token".to_string()));
        let refs = authed.fetch_refs(TEST_REPO).await.unwrap();
        assert_eq!(refs.refs.get("refs/heads/main"), Some(&a));

        let wrong = SyncClient::new(&forge.base_url(), Some("wrong".to_string()));
        assert!(wrong.fetch_refs(TEST_REPO).await.is_err());
    }

    /// Opt-in end-to-end test against a live Spine Forge implementing the
    /// /spine-sync protocol. Skipped unless `SPINE_SYNC_E2E_URL`,
    /// `SPINE_SYNC_E2E_TOKEN`, and `SPINE_SYNC_E2E_REPO` (owner/name, writable
    /// by the token) are set. Pushes to a unique `refs/heads/spine-sync-e2e-*`
    /// ref (the protocol has no ref deletion, so the branch remains on the
    /// dedicated test repository).
    #[tokio::test]
    async fn test_e2e_push_fetch_against_live_forge() {
        let Ok(base_url) = std::env::var("SPINE_SYNC_E2E_URL") else {
            eprintln!("[e2e] SPINE_SYNC_E2E_URL not set; skipping live forge E2E test");
            return;
        };
        let Ok(token) = std::env::var("SPINE_SYNC_E2E_TOKEN") else {
            eprintln!("[e2e] SPINE_SYNC_E2E_TOKEN not set; skipping live forge E2E test");
            return;
        };
        let Ok(repo) = std::env::var("SPINE_SYNC_E2E_REPO") else {
            eprintln!("[e2e] SPINE_SYNC_E2E_REPO not set; skipping live forge E2E test");
            return;
        };

        let client = SyncClient::new(&base_url, Some(token));
        let unique = uuid::Uuid::new_v4().to_string().replace('-', "");
        let e2e_ref = format!("refs/heads/spine-sync-e2e-{}", &unique[..12]);

        // 1. Build commit A locally and push it.
        // Content is unique per run so repeated runs against the same test
        // repository exercise real uploads instead of server-side dedup.
        let (_dir_a, store_a) = fresh_store();
        let blob_a_content = format!("e2e content {} A\n", &unique[..12]);
        let blob_a = store_a
            .write_object(ObjectType::Blob, blob_a_content.as_bytes())
            .unwrap();
        let tree_a = store_a
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "e2e.txt".to_string(),
                    object_id: blob_a,
                }]),
            )
            .unwrap();
        let commit_a = Commit::new_simple(
            tree_a,
            vec![],
            "E2E".to_string(),
            "e2e@example.com".to_string(),
            1,
            "e2e A".to_string(),
        );
        let tip_a = store_a
            .write_object(ObjectType::Commit, &serialize_commit(&commit_a))
            .unwrap();

        let summary = sync_push_objects(&client, &store_a, &repo, tip_a, &[])
            .await
            .expect("e2e initial push upload");
        assert_eq!(summary.uploaded_objects, 3, "e2e: root commit closure");

        let results = client
            .push_refs(
                &repo,
                &[RefUpdateRequest {
                    ref_name: e2e_ref.clone(),
                    old_oid: None,
                    new_oid: tip_a,
                    force: false,
                }],
            )
            .await
            .expect("e2e ref create");
        assert!(
            results[0].accepted,
            "e2e: ref creation rejected: {:?}",
            results
        );

        // 2. Refs advertisement reflects the new ref.
        let refs = client.fetch_refs(&repo).await.expect("e2e fetch refs");
        assert_eq!(refs.refs.get(&e2e_ref), Some(&tip_a));

        // 3. Fresh client clones the pushed history.
        let (_dir_b, store_b) = fresh_store();
        let pull = sync_pull_objects(&client, &store_b, &repo, &[tip_a], &[])
            .await
            .expect("e2e fresh clone pull");
        assert!(!pull.up_to_date);
        assert_eq!(pull.fetched_objects, 3);
        let (_, commit_payload) = store_b.read_object(&tip_a).unwrap();
        let commit = spine_format::deserialize_commit(&commit_payload).unwrap();
        let (_, tree_payload) = store_b.read_object(&commit.root_tree).unwrap();
        let entries = spine_format::deserialize_tree(&tree_payload).unwrap();
        let (_, blob_payload) = store_b.read_object(&entries[0].object_id).unwrap();
        assert_eq!(blob_payload, blob_a_content.as_bytes());

        // 4. Up-to-date pull returns 204.
        let again = sync_pull_objects(&client, &store_b, &repo, &[tip_a], &[tip_a])
            .await
            .expect("e2e up-to-date pull");
        assert!(again.up_to_date);

        // 5. Fast-forward push A -> B.
        let blob_b_content = format!("e2e content {} B\n", &unique[..12]);
        let blob_b = store_a
            .write_object(ObjectType::Blob, blob_b_content.as_bytes())
            .unwrap();
        let tree_b = store_a
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "e2e.txt".to_string(),
                    object_id: blob_b,
                }]),
            )
            .unwrap();
        let commit_b = Commit::new_simple(
            tree_b,
            vec![tip_a],
            "E2E".to_string(),
            "e2e@example.com".to_string(),
            2,
            "e2e B".to_string(),
        );
        let tip_b = store_a
            .write_object(ObjectType::Commit, &serialize_commit(&commit_b))
            .unwrap();
        let summary_b = sync_push_objects(&client, &store_a, &repo, tip_b, &[tip_a])
            .await
            .expect("e2e incremental push");
        assert_eq!(summary_b.uploaded_objects, 3);
        let results = client
            .push_refs(
                &repo,
                &[RefUpdateRequest {
                    ref_name: e2e_ref.clone(),
                    old_oid: Some(tip_a),
                    new_oid: tip_b,
                    force: false,
                }],
            )
            .await
            .expect("e2e FF push");
        assert!(results[0].accepted, "e2e: FF push rejected: {:?}", results);

        // 6. Stale update is rejected (compare-and-swap).
        let results = client
            .push_refs(
                &repo,
                &[RefUpdateRequest {
                    ref_name: e2e_ref.clone(),
                    old_oid: Some(tip_a),
                    new_oid: tip_b,
                    force: false,
                }],
            )
            .await
            .expect("e2e stale push");
        assert!(!results[0].accepted);
        assert_eq!(results[0].reason.as_deref(), Some("stale-old"));

        // 7. Fresh client fetches the full B closure (B + A history = 6 objects).
        let (_dir_c, store_c) = fresh_store();
        let pull_b = sync_pull_objects(&client, &store_c, &repo, &[tip_b], &[])
            .await
            .expect("e2e clone at B");
        assert_eq!(pull_b.fetched_objects, 6, "e2e: B closure is 6 objects");
        assert!(store_c.has_object(&tip_a), "e2e: history preserved");

        // 8. A sha256-hashed stream must be rejected: the repository's hash
        // algorithm was initialized to blake3 by the first upload.
        let sha_dir = tempfile::tempdir().unwrap();
        let sha_spine = sha_dir.path().join(".spine");
        std::fs::create_dir_all(&sha_spine).unwrap();
        let sha_store = CompositeObjectStore::new(&sha_spine, HashAlgorithm::Sha256, 3).unwrap();
        let sha_blob = sha_store
            .write_object(ObjectType::Blob, b"e2e sha256 content\n")
            .unwrap();
        let sha_tree = sha_store
            .write_object(
                ObjectType::Tree,
                &serialize_tree(&[TreeEntry {
                    mode: FileMode::Regular,
                    name: "sha.txt".to_string(),
                    object_id: sha_blob,
                }]),
            )
            .unwrap();
        let sha_commit = Commit::new_simple(
            sha_tree,
            vec![],
            "E2E".to_string(),
            "e2e@example.com".to_string(),
            3,
            "e2e sha256".to_string(),
        );
        let sha_tip = sha_store
            .write_object(ObjectType::Commit, &serialize_commit(&sha_commit))
            .unwrap();
        let err = sync_push_objects(&client, &sha_store, &repo, sha_tip, &[])
            .await
            .unwrap_err();
        let msg = format!("{:#}", err);
        assert!(
            msg.contains("HTTP 400") && msg.to_lowercase().contains("algorithm"),
            "e2e: expected algorithm-mismatch rejection, got: {}",
            msg
        );

        // 9. Optional large-payload verification (P1: >10MB blobs). Opt in
        // with SPINE_SYNC_E2E_LARGE=1; pushes a ~12 MiB binary blob and
        // round-trips it through a fresh clone.
        if std::env::var("SPINE_SYNC_E2E_LARGE").ok().as_deref() == Some("1") {
            let large_content: Vec<u8> = (0..12 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
            let large_blob = store_a
                .write_object(ObjectType::Blob, &large_content)
                .unwrap();
            let large_tree = store_a
                .write_object(
                    ObjectType::Tree,
                    &serialize_tree(&[TreeEntry {
                        mode: FileMode::Regular,
                        name: "large.bin".to_string(),
                        object_id: large_blob,
                    }]),
                )
                .unwrap();
            let large_commit = Commit::new_simple(
                large_tree,
                vec![tip_b],
                "E2E".to_string(),
                "e2e@example.com".to_string(),
                4,
                "e2e large blob".to_string(),
            );
            let tip_large = store_a
                .write_object(ObjectType::Commit, &serialize_commit(&large_commit))
                .unwrap();
            let large_summary = sync_push_objects(&client, &store_a, &repo, tip_large, &[tip_b])
                .await
                .expect("e2e large push");
            assert_eq!(large_summary.uploaded_objects, 3, "e2e large: delta upload");
            let results = client
                .push_refs(
                    &repo,
                    &[RefUpdateRequest {
                        ref_name: e2e_ref.clone(),
                        old_oid: Some(tip_b),
                        new_oid: tip_large,
                        force: false,
                    }],
                )
                .await
                .expect("e2e large ref update");
            assert!(results[0].accepted, "e2e large: ref update rejected");

            let (_dir_large, store_large) = fresh_store();
            let large_pull = sync_pull_objects(&client, &store_large, &repo, &[tip_large], &[])
                .await
                .expect("e2e large clone");
            assert!(!large_pull.up_to_date);
            let (_, large_payload) = store_large.read_object(&large_blob).unwrap();
            assert_eq!(large_payload.len(), large_content.len());
            assert_eq!(
                large_payload, large_content,
                "e2e large: byte-identical roundtrip"
            );
        }
    }

    #[tokio::test]
    async fn test_push_rejects_invalid_ref_names_client_side() {
        let forge = TestForge::spawn(None);
        let a = forge.seed_commit(&[], &[("f.txt", b"A\n")]);
        forge.set_ref("refs/heads/main", a);

        let client = SyncClient::new(&forge.base_url(), None);
        let (_dir, store) = fresh_store();
        let b = local_commit_on_top(&store, a, "f.txt", b"B\n", "B");

        // Client-side validation must reject traversal ref names before any HTTP call.
        let err = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/../evil".to_string(),
                    old_oid: Some(a),
                    new_oid: b,
                    force: false,
                }],
            )
            .await
            .unwrap_err();
        assert!(format!("{:#}", err).contains("invalid ref name"));

        // Pushing a ref to a non-commit object is rejected server-side.
        // The blob must exist on the server to exercise the type check.
        let blob_only = forge.write_blob(b"orphan\n");
        let results = client
            .push_refs(
                TEST_REPO,
                &[RefUpdateRequest {
                    ref_name: "refs/heads/main".to_string(),
                    old_oid: Some(a),
                    new_oid: blob_only,
                    force: false,
                }],
            )
            .await
            .unwrap();
        assert!(!results[0].accepted);
        assert_eq!(results[0].reason.as_deref(), Some("invalid-object-type"));
        assert_eq!(forge.get_ref("refs/heads/main"), Some(a));
    }
}

use crate::ops_credentials::{mask_token, HostCredentials, OsCredentialManager};
use anyhow::{bail, Context, Result};
use spine_config::SpineConfig;
use spine_core::{Commit, HashAlgorithm, ObjectId, ObjectType};
use spine_index::Index;
use spine_object_store::{CompositeObjectStore, ObjectStore};
use spine_worktree::{stage_path, write_index_to_tree, IgnoreRules};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub fn write_ref_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    spine_core::atomic_write_file(path, content.as_bytes())?;
    Ok(())
}

fn active_host_file() -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    Some(PathBuf::from(home).join(".spine").join("active_host"))
}

pub fn save_active_host(host: &str) {
    if let Some(path) = active_host_file() {
        let _ = spine_core::atomic_write_file(&path, host.trim().trim_end_matches('/').as_bytes());
    }
}

pub fn load_active_host() -> Option<String> {
    let path = active_host_file()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn resolve_forge_host(explicit: Option<&str>) -> String {
    if let Some(h) = explicit {
        let t = h.trim().trim_end_matches('/');
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Ok(env_h) = std::env::var("SPINE_URL") {
        let t = env_h.trim().trim_end_matches('/');
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(saved) = load_active_host() {
        return saved;
    }
    "http://127.0.0.1:3000".to_string()
}

pub fn load_credentials(host: &str) -> Result<Option<HostCredentials>> {
    let mgr = OsCredentialManager::default_manager()?;
    mgr.get_credentials(host)
}

pub fn save_credentials(creds: HostCredentials) -> Result<()> {
    let mgr = OsCredentialManager::default_manager()?;
    mgr.save_credentials(creds)
}

pub fn clear_credentials(host: &str) -> Result<()> {
    let mgr = OsCredentialManager::default_manager()?;
    mgr.delete_credentials(host)
}

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn build_http_client() -> Result<&'static reqwest::Client> {
    if let Some(c) = HTTP_CLIENT.get() {
        return Ok(c);
    }
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .user_agent("nerve-cli/0.2.0")
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .context("Failed to initialize HTTP/TLS client")?;
    let _ = HTTP_CLIENT.set(client);
    Ok(HTTP_CLIENT.get().expect("OnceLock initialized"))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 {
            chunk[1] as usize
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            chunk[2] as usize
        } else {
            0
        };
        out.push(TABLE[(b0 >> 2) & 0x3F] as char);
        out.push(TABLE[((b0 << 4) | (b1 >> 4)) & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((b1 << 2) | (b2 >> 6)) & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[b2 & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

/// Async HTTP/HTTPS client using OS-native TLS (SChannel on Windows, Security.framework on macOS, OpenSSL on Linux).
pub async fn http_request_bytes(
    method: &str,
    url_str: &str,
    body: Option<&str>,
    token: Option<&str>,
) -> Result<(u16, Vec<u8>)> {
    let trimmed = url_str.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        bail!("URL must start with http:// or https:// (got {})", url_str);
    }

    let client = build_http_client()?;
    let req_method = reqwest::Method::from_bytes(method.as_bytes())
        .with_context(|| format!("Invalid HTTP method: {}", method))?;

    let mut req = client.request(req_method, trimmed);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    if let Some(b) = body {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(b.to_string());
    }

    let resp = req
        .send()
        .await
        .with_context(|| format!("Request failed for {}", trimmed))?;
    let status = resp.status().as_u16();
    let bytes = resp.bytes().await?.to_vec();
    Ok((status, bytes))
}

pub async fn http_request(
    method: &str,
    url_str: &str,
    body: Option<&str>,
    token: Option<&str>,
) -> Result<(u16, String)> {
    let (status, bytes) = http_request_bytes(method, url_str, body, token).await?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

pub async fn get_capability_ticket(
    forge_host: &str,
    repo_owner: &str,
    repo_name: &str,
    operation: &str,
) -> Result<String> {
    let creds = load_credentials(forge_host)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Not logged in to {}. Run `nerve auth login --host {}` first.",
            forge_host,
            forge_host
        )
    })?;

    let url = format!(
        "{}/api/v1/repos/{}/{}/capability",
        forge_host.trim_end_matches('/'),
        repo_owner,
        repo_name
    );
    let payload = serde_json::json!({ "operation": operation }).to_string();
    let (status, body) = http_request("POST", &url, Some(&payload), Some(&creds.token)).await?;
    if status != 200 {
        anyhow::bail!(
            "Failed to obtain capability ticket (status {}): {}",
            status,
            body
        );
    }
    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let ticket = parsed["ticket"]
        .as_str()
        .context("Missing ticket in response")?;
    Ok(ticket.to_string())
}

/// Resolves remote authentication credentials or signed capability ticket for a given Spine URL.
pub async fn resolve_remote_auth(url_str: &str, operation: &str) -> Option<String> {
    if let Ok(ticket) = std::env::var("SPINE_CAPABILITY_TICKET") {
        if !ticket.trim().is_empty() {
            return Some(format!("ticket:{}", ticket.trim()));
        }
    }

    let parsed = spine_net::url::SpineUrl::parse(url_str).ok()?;
    if let Some(user) = &parsed.user {
        if user.starts_with("ticket:") {
            return Some(user.clone());
        }
    }

    let segments: Vec<&str> = parsed.path.trim_matches('/').split('/').collect();
    if segments.len() >= 2 {
        let owner = segments[0];
        let repo = segments[1];

        let mut candidate_hosts = Vec::new();
        if let Ok(env_h) = std::env::var("SPINE_URL") {
            let t = env_h.trim().trim_end_matches('/').to_string();
            if !t.is_empty() {
                candidate_hosts.push(t);
            }
        }
        if let Some(saved) = load_active_host() {
            candidate_hosts.push(saved);
        }
        candidate_hosts.push(format!("http://{}:3000", parsed.host));
        candidate_hosts.push(format!("https://{}", parsed.host));
        candidate_hosts.push(format!("http://{}:8080", parsed.host));
        candidate_hosts.push(format!("http://{}", parsed.host));

        for host in candidate_hosts {
            if let Ok(ticket) = get_capability_ticket(&host, owner, repo, operation).await {
                return Some(format!("ticket:{}", ticket));
            }
        }
    }

    None
}

pub async fn cmd_auth_login(host: &str, username: Option<&str>, token: Option<&str>) -> Result<()> {
    let clean_host = host.trim().trim_end_matches('/');

    if let Some(tok) = token {
        let check_url = format!("{}/api/v1/auth/session", clean_host);
        let (status, body) = http_request("GET", &check_url, None, Some(tok)).await?;
        if status != 200 {
            bail!("Authentication failed with status {}: {}", status, body);
        }

        let parsed: serde_json::Value = serde_json::from_str(&body)?;
        let user_name = parsed["user"]["username"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);

        let creds = HostCredentials {
            host: clean_host.to_string(),
            username: user_name.clone(),
            token: tok.to_string(),
            expires_at_nanos: now + (30 * 24 * 3600 * 1_000_000_000),
        };
        save_credentials(creds)?;
        save_active_host(clean_host);
        println!(
            "Authentication successful for user '{}' on {} (Credential secured in OS store)",
            user_name, clean_host
        );
        return Ok(());
    }

    let user_str = match username {
        Some(u) => u.to_string(),
        None => {
            println!("Enter Forge username or email:");
            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;
            input.trim().to_string()
        }
    };

    let pwd = rpassword::prompt_password("Enter password: ")
        .context("Failed to read password from terminal")?;
    let clean_pwd = pwd.trim();

    let login_url = format!("{}/api/v1/auth/login", clean_host);
    let payload = serde_json::json!({
        "login": user_str,
        "password": clean_pwd
    });

    let (status, body) = http_request("POST", &login_url, Some(&payload.to_string()), None).await?;
    if status != 200 {
        bail!("Login failed (HTTP {}): {}", status, body);
    }

    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let user_name = parsed["user"]["username"]
        .as_str()
        .unwrap_or(&user_str)
        .to_string();
    let token_str = parsed["token"].as_str().context("Missing session token")?;
    let now_nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    let expires = parsed["expires_at_nanos"]
        .as_i64()
        .filter(|&v| v > 0)
        .unwrap_or(now_nanos + (30 * 24 * 3600 * 1_000_000_000));

    let creds = HostCredentials {
        host: clean_host.to_string(),
        username: user_name.clone(),
        token: token_str.to_string(),
        expires_at_nanos: expires,
    };
    save_credentials(creds)?;
    save_active_host(clean_host);
    println!(
        "Authentication successful for user '{}' on {} (Credential secured in OS store)",
        user_name, clean_host
    );
    Ok(())
}

pub async fn cmd_auth_status(host: Option<&str>) -> Result<()> {
    let mgr = OsCredentialManager::default_manager()?;
    println!("=== Spine Forge Authentication Status ===");
    println!("Storage Provider: {}", mgr.active_provider_name());

    let target_host = resolve_forge_host(host);
    let creds_opt = mgr.get_credentials(&target_host)?;

    match creds_opt {
        Some(creds) => {
            let check_url = format!("{}/api/v1/auth/session", creds.host);
            let status_res = http_request("GET", &check_url, None, Some(&creds.token)).await;
            match status_res {
                Ok((200, body)) => {
                    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                    let is_auth = parsed["authenticated"].as_bool().unwrap_or(false);
                    println!("  Host:     {}", creds.host);
                    println!("  User:     {}", creds.username);
                    println!("  Token:    {}", mask_token(&creds.token));
                    println!(
                        "  Status:   {}",
                        if is_auth {
                            "ACTIVE"
                        } else {
                            "EXPIRED / INVALID"
                        }
                    );
                }
                _ => {
                    println!("  Host:     {}", creds.host);
                    println!("  User:     {}", creds.username);
                    println!("  Token:    {}", mask_token(&creds.token));
                    println!("  Status:   UNREACHABLE");
                }
            }
        }
        None => {
            println!(
                "No credentials configured for {}. Run `nerve auth login --host {}`.",
                target_host, target_host
            );
        }
    }
    Ok(())
}

pub async fn cmd_auth_logout(host: Option<&str>) -> Result<()> {
    let target_host = resolve_forge_host(host);
    if let Ok(Some(creds)) = load_credentials(&target_host) {
        let logout_url = format!("{}/api/v1/auth/logout", target_host);
        let _ = http_request("POST", &logout_url, None, Some(&creds.token)).await;
    }
    clear_credentials(&target_host)?;
    println!("Logged out from {}", target_host);
    Ok(())
}

pub async fn cmd_repo_create(
    name: &str,
    description: Option<&str>,
    private: bool,
    _durability: &str,
    host: Option<&str>,
) -> Result<()> {
    let target_host = resolve_forge_host(host);
    let creds = load_credentials(&target_host)?.context(format!(
        "Not logged in to {}. Run `nerve auth login --host {}` first.",
        target_host, target_host
    ))?;

    let create_url = format!("{}/api/v1/repos", target_host);
    let payload = serde_json::json!({
        "name": name,
        "description": description.unwrap_or(""),
        "isPrivate": private
    });

    let (status, body) = http_request(
        "POST",
        &create_url,
        Some(&payload.to_string()),
        Some(&creds.token),
    )
    .await?;

    if status != 201 && status != 200 {
        bail!("Failed to create repository (HTTP {}): {}", status, body);
    }

    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let repo_obj = &parsed["repository"];
    let repo_owner = repo_obj["owner"].as_str().unwrap_or(&creds.username);
    let repo_name = repo_obj["name"].as_str().unwrap_or(name);
    let is_priv = repo_obj["isPrivate"].as_bool().unwrap_or(private);
    println!("Repository created successfully!");
    println!("  Name:    {}", repo_name);
    println!("  Owner:   {}", repo_owner);
    println!("  Private: {}", is_priv);
    println!(
        "  URL:     {}/repo/{}/{}",
        target_host, repo_owner, repo_name
    );
    Ok(())
}

fn encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn is_safe_rel_path(rel: &str) -> bool {
    let mut comps = Path::new(rel).components();
    let Some(first) = comps.next() else {
        return false;
    };
    let std::path::Component::Normal(first_os) = first else {
        return false;
    };
    if first_os.to_string_lossy().eq_ignore_ascii_case(".spine") {
        return false;
    }
    comps.all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut saw_padding = false;
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_padding = true;
            continue;
        }
        if saw_padding {
            bail!("Invalid base64 data after padding");
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("Invalid base64 byte in remote response"),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if bits >= 6 {
        bail!("Truncated base64 input");
    }
    Ok(out)
}

fn dir_has_non_deleted_files(
    worktree_root: &Path,
    dir: &Path,
    delete_set: &std::collections::HashSet<&str>,
) -> Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            if dir_has_non_deleted_files(worktree_root, &path, delete_set)? {
                return Ok(true);
            }
        } else {
            let rel = path
                .strip_prefix(worktree_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !delete_set.contains(rel.as_str()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn commit_worktree_snapshot(
    worktree_root: &Path,
    head_spine_dir: &Path,
    primary_spine_dir: &Path,
    remote_name: &str,
    remote_url: &str,
    author_name: &str,
    message: &str,
    hash_algo: HashAlgorithm,
    branch: &str,
    paths_to_stage: Option<&std::collections::HashSet<String>>,
) -> Result<()> {
    // Resolve to an absolute canonical path: `stage_path` joins a relative
    // target onto the root, so passing a relative root as both (as the JSON
    // clone does with its default destination directory) would otherwise
    // double-join and fail with "File not found in worktree".
    let worktree_root = std::fs::canonicalize(worktree_root).with_context(|| {
        format!(
            "Failed to resolve worktree root '{}'",
            worktree_root.display()
        )
    })?;
    let config_path = primary_spine_dir.join("spine.toml");
    let mut config = if config_path.exists() {
        SpineConfig::load_from_file(&config_path)?
    } else {
        SpineConfig::default()
    };
    if config.get_remote(remote_name).is_none() {
        config.add_remote(remote_name, remote_url);
        config.save_to_file(&config_path)?;
    }

    let store = CompositeObjectStore::new(primary_spine_dir, hash_algo, 3)?;
    let index_path = head_spine_dir.join("index");
    let mut index = if index_path.exists() {
        Index::load_from_file(&index_path)?
    } else {
        Index::default()
    };
    let ignore = IgnoreRules::load_from_dir(&worktree_root);
    match paths_to_stage {
        Some(paths) => {
            for rel in paths {
                let abs = worktree_root.join(rel);
                if abs.is_file() {
                    stage_path(
                        worktree_root.as_path(),
                        abs.as_path(),
                        &mut index,
                        &store,
                        &ignore,
                    )?;
                }
            }
        }
        None => {
            stage_path(
                worktree_root.as_path(),
                worktree_root.as_path(),
                &mut index,
                &store,
                &ignore,
            )?;
        }
    }
    index.save_to_file(&index_path)?;

    let root_tree_id = write_index_to_tree(&index, &store)?;
    let heads_dir = primary_spine_dir.join("refs").join("heads");
    let head_ref = heads_dir.join(branch);
    if let Some(p) = head_ref.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut parents = Vec::new();
    if head_ref.exists() {
        if let Ok(hex) = std::fs::read_to_string(&head_ref) {
            if let Ok(pid) = ObjectId::from_hex(hex.trim()) {
                if let Ok(parent_commit) = spine_history::get_commit(&store, &pid) {
                    if parent_commit.root_tree == root_tree_id {
                        let remote_ref = primary_spine_dir
                            .join("refs")
                            .join("remotes")
                            .join(remote_name)
                            .join(branch);
                        spine_core::atomic_write_file(
                            &remote_ref,
                            format!("{}\n", pid.to_hex()).as_bytes(),
                        )?;
                        return Ok(());
                    }
                }
                parents.push(pid);
            }
        }
    }

    let now_nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    let commit = Commit::new_simple(
        root_tree_id,
        parents,
        author_name.to_string(),
        format!("{}@spine.local", author_name),
        now_nanos,
        message.to_string(),
    );
    let commit_bytes = spine_format::serialize_commit(&commit);
    let commit_oid = store.write_object(ObjectType::Commit, &commit_bytes)?;
    let hex_nl = format!("{}\n", commit_oid.to_hex());
    write_ref_file(&head_ref, &hex_nl)?;
    let remote_ref = primary_spine_dir
        .join("refs")
        .join("remotes")
        .join(remote_name)
        .join(branch);
    write_ref_file(&remote_ref, &hex_nl)?;
    Ok(())
}

fn init_spine_repo_and_commit(
    worktree_root: &Path,
    remote_url: &str,
    author_name: &str,
    message: &str,
    hash_algo: HashAlgorithm,
    branch: &str,
) -> Result<()> {
    let spine_dir = worktree_root.join(".spine");
    if !spine_dir.exists() {
        std::fs::create_dir_all(spine_dir.join("objects"))?;
        std::fs::create_dir_all(spine_dir.join("refs").join("heads"))?;
        std::fs::create_dir_all(spine_dir.join("journal").join("records"))?;
        std::fs::create_dir_all(spine_dir.join("tmp"))?;
        spine_core::atomic_write_file(
            &spine_dir.join("HEAD"),
            format!("ref: refs/heads/{}\n", branch).as_bytes(),
        )?;
    }
    commit_worktree_snapshot(
        worktree_root,
        &spine_dir,
        &spine_dir,
        "origin",
        remote_url,
        author_name,
        message,
        hash_algo,
        branch,
        None,
    )
}

pub async fn cmd_repo_clone(target: &str, dir: Option<&str>, host: Option<&str>) -> Result<()> {
    let target_host = resolve_forge_host(host);
    let clean = target.trim().trim_matches('/');
    let (owner, repo) = clean
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("Expected <owner>/<repo> (got '{}')", target))?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        bail!("Expected <owner>/<repo> (got '{}')", target);
    }

    let creds = load_credentials(&target_host)?;
    let token = creds.as_ref().map(|c| c.token.as_str());
    let author = creds
        .as_ref()
        .map(|c| c.username.as_str())
        .unwrap_or("developer");

    let archive_url = format!("{}/api/v1/repos/{}/{}/archive", target_host, owner, repo);
    let (status, zip_bytes) = http_request_bytes("GET", &archive_url, None, token).await?;
    if status != 200 {
        let msg = String::from_utf8_lossy(&zip_bytes);
        bail!(
            "Failed to clone {}/{} (HTTP {}): {}",
            owner,
            repo,
            status,
            msg
        );
    }

    let dest_dir = PathBuf::from(dir.unwrap_or(repo));
    if dest_dir.exists() {
        bail!("Destination '{}' already exists", dest_dir.display());
    }
    std::fs::create_dir_all(&dest_dir)?;

    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("Invalid ZIP archive from server")?;
    for i in 0..archive.len() {
        // Encrypted entries abort the clone: zip 0.6.6's `by_index` rejects
        // them with `PASSWORD_REQUIRED` when no password is supplied (this
        // extractor never supplies one). Keeps the RUSTSEC-2026-0545 class
        // unreachable here; full fix is the tracked zip >= 9 migration.
        let mut file = archive.by_index(i)?;
        let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let mut comps = enclosed.components();
        let rel_path: PathBuf = match comps.next() {
            Some(_) => {
                let tail: PathBuf = comps.collect();
                if tail.as_os_str().is_empty() {
                    continue;
                }
                tail
            }
            None => continue,
        };
        let out_path = dest_dir.join(&rel_path);
        if file.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            std::io::copy(&mut file, &mut out_file)?;
        }
    }

    let repo_meta_url = format!("{}/api/v1/repos/{}/{}", target_host, owner, repo);
    let mut default_branch = "main".to_string();
    if let Ok((200, meta_body)) = http_request("GET", &repo_meta_url, None, token).await {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&meta_body) {
            if let Some(db) = parsed["repository"]["defaultBranch"].as_str() {
                if !db.trim().is_empty() {
                    default_branch = db.trim().to_string();
                }
            }
        }
    }

    let remote_url = format!("{}/repo/{}/{}", target_host, owner, repo);
    init_spine_repo_and_commit(
        &dest_dir,
        &remote_url,
        author,
        &format!("Clone {}/{} from {}", owner, repo, target_host),
        HashAlgorithm::Blake3,
        &default_branch,
    )?;

    println!(
        "Cloned {}/{} into {} (initialized .spine repository)",
        owner,
        repo,
        dest_dir.display()
    );
    Ok(())
}

pub async fn cmd_repo_clone_url(url: &str, dir: Option<&str>) -> Result<()> {
    let (host, owner, repo) = parse_forge_remote(url)?;
    let slug = format!("{}/{}", owner, repo);
    cmd_repo_clone(&slug, dir, Some(&host)).await
}

pub fn parse_forge_remote(remote_url: &str) -> Result<(String, String, String)> {
    let trimmed = remote_url.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed).context("Invalid HTTP/HTTPS remote URL")?;
    let host = format!(
        "{}://{}{}",
        parsed.scheme(),
        parsed.host_str().context("Missing host in remote URL")?,
        parsed.port().map(|p| format!(":{}", p)).unwrap_or_default()
    );
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let (owner, raw_repo) = if segs.len() >= 3 && segs[0] == "repo" {
        (segs[1], segs[2])
    } else if segs.len() >= 2 {
        (segs[0], segs[1])
    } else {
        bail!(
            "Remote URL '{}' must end with /repo/<owner>/<name>",
            remote_url
        );
    };
    let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
    Ok((host, owner.to_string(), repo.to_string()))
}

pub async fn cmd_repo_list(owner: Option<&str>, host: Option<&str>) -> Result<()> {
    let target_host = resolve_forge_host(host);
    let creds = load_credentials(&target_host)?;
    let token = creds.as_ref().map(|c| c.token.as_str());
    let query = owner
        .map(|o| format!("?owner={}", o.trim()))
        .unwrap_or_default();
    let url = format!("{}/api/v1/repos{}", target_host, query);
    let (status, body) = http_request("GET", &url, None, token).await?;
    if status != 200 {
        bail!("Failed to list repositories (HTTP {}): {}", status, body);
    }
    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let repos = parsed["repositories"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if repos.is_empty() {
        println!("No repositories found on {}.", target_host);
        return Ok(());
    }
    println!("=== Repositories on {} ({}) ===", target_host, repos.len());
    for r in repos {
        let r_owner = r["owner"].as_str().unwrap_or("");
        let r_name = r["name"].as_str().unwrap_or("");
        let vis = if r["isPrivate"].as_bool().unwrap_or(false) {
            "private"
        } else {
            "public"
        };
        let desc = r["description"].as_str().unwrap_or("");
        println!("  {}/{} [{}]  {}", r_owner, r_name, vis, desc);
    }
    Ok(())
}

pub async fn cmd_forge_push(
    _worktree_root: &Path,
    spine_dir: &Path,
    remote_url: &str,
    branch: &str,
    hash_algo: HashAlgorithm,
) -> Result<()> {
    let (host, owner, repo) = parse_forge_remote(remote_url)?;
    let creds = load_credentials(&host)?.context(format!(
        "Not logged in to {}. Run `nerve auth login --host {}` first.",
        host, host
    ))?;

    let head_ref = spine_dir.join("refs").join("heads").join(branch);
    if !head_ref.exists() {
        bail!(
            "No commits on branch '{}' to push. Run `nerve commit` first.",
            branch
        );
    }
    let hex = std::fs::read_to_string(&head_ref)?;
    let head_oid = ObjectId::from_hex(hex.trim())?;
    let store = CompositeObjectStore::new(spine_dir, hash_algo, 3)?;
    let (obj_type, raw_commit) = store.read_object(&head_oid)?;
    if obj_type != ObjectType::Commit {
        bail!("Branch '{}' ref does not point to a commit.", branch);
    }
    let commit = spine_format::deserialize_commit(&raw_commit)?;
    let commit_msg = if commit.message.trim().is_empty() {
        format!("Push via Nerve CLI ({})", branch)
    } else {
        commit.message.clone()
    };

    let mut head_files = std::collections::BTreeMap::new();
    spine_worktree::flatten_tree(&store, &commit.root_tree, "", &mut head_files)?;
    let local_paths: std::collections::BTreeSet<String> =
        head_files.keys().map(|p| p.replace('\\', "/")).collect();

    // Ensure target branch exists on remote (allow 409 already exists)
    let branch_url = format!("{}/api/v1/repos/{}/{}/branches", host, owner, repo);
    let branch_payload = serde_json::json!({ "name": branch }).to_string();
    let (b_status, b_body) = http_request(
        "POST",
        &branch_url,
        Some(&branch_payload),
        Some(&creds.token),
    )
    .await?;
    if b_status != 200 && b_status != 201 && b_status != 409 {
        bail!(
            "Failed to create/verify remote branch '{}' (HTTP {}): {}",
            branch,
            b_status,
            b_body
        );
    }

    // Fetch current remote file hashes so we only upload changed/added files and detect deletions
    let enc_branch = encode_query_component(branch);
    let files_list_url = format!(
        "{}/api/v1/repos/{}/{}/files?branch={}&hashes=1",
        host, owner, repo, enc_branch
    );
    let mut remote_hashes: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    match http_request("GET", &files_list_url, None, Some(&creds.token)).await {
        Ok((200, list_body)) => {
            let parsed = serde_json::from_str::<serde_json::Value>(&list_body)
                .context("Invalid JSON in remote file manifest response")?;
            let obj = parsed["hashes"]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("Remote file manifest missing 'hashes' object"))?;
            for (k, v) in obj {
                if let Some(h) = v.as_str() {
                    remote_hashes.insert(
                        k.replace('\\', "/").trim_start_matches('/').to_string(),
                        h.to_string(),
                    );
                }
            }
        }
        Ok((404, _)) => {
            // Branch does not exist on remote yet; all files will be uploaded
        }
        Ok((status, list_body)) => {
            anyhow::bail!(
                "Failed to fetch remote file manifest (HTTP {}): {}",
                status,
                list_body
            );
        }
        Err(e) => {
            anyhow::bail!("Failed to fetch remote file manifest: {}", e);
        }
    }

    let mut upserts = Vec::new();
    for (rel_path, (_mode, blob_oid)) in &head_files {
        let norm_path = rel_path.replace('\\', "/");
        let (_, raw_bytes) = store.read_object(blob_oid)?;
        if let Some(remote_hash) = remote_hashes.get(&norm_path) {
            use sha2::Digest;
            let local_hash: String = sha2::Sha256::digest(&raw_bytes)
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect();
            if &local_hash == remote_hash {
                continue;
            }
        }
        match String::from_utf8(raw_bytes) {
            Ok(text) => upserts.push(serde_json::json!({
                "path": norm_path,
                "content": text,
            })),
            Err(err) => upserts.push(serde_json::json!({
                "path": norm_path,
                "contentBase64": encode_base64(err.as_bytes()),
            })),
        }
    }

    let deletes: Vec<String> = remote_hashes
        .keys()
        .filter(|rp| !local_paths.contains(*rp))
        .cloned()
        .collect();

    if upserts.is_empty() && deletes.is_empty() {
        println!("Everything up-to-date on {}/{} ({})", owner, repo, branch);
        return Ok(());
    }

    let total_upserts = upserts.len();
    let total_deletes = deletes.len();
    let batch_url = format!("{}/api/v1/repos/{}/{}/commits", host, owner, repo);

    // Chunk into batches of <= 400 operations and <= 8 MB JSON payload
    let mut upsert_iter = upserts.into_iter().peekable();
    let mut delete_iter = deletes.into_iter().peekable();
    let mut batch_idx = 0usize;
    let mut any_changed = false;

    while upsert_iter.peek().is_some() || delete_iter.peek().is_some() {
        batch_idx += 1;
        let mut chunk_upserts = Vec::new();
        let mut chunk_deletes = Vec::new();
        let mut est_bytes = 0usize;

        while let Some(u) = upsert_iter.peek() {
            let item_len = u.to_string().len() + 2;
            if !chunk_upserts.is_empty()
                && (chunk_upserts.len() >= 400 || est_bytes + item_len > 8 * 1024 * 1024)
            {
                break;
            }
            est_bytes += item_len;
            chunk_upserts.push(upsert_iter.next().unwrap());
        }
        while chunk_upserts.len() + chunk_deletes.len() < 400 {
            if let Some(d) = delete_iter.next() {
                chunk_deletes.push(d);
            } else {
                break;
            }
        }

        let msg = if batch_idx == 1 && upsert_iter.peek().is_none() && delete_iter.peek().is_none()
        {
            commit_msg.clone()
        } else {
            format!("{} (batch {})", commit_msg, batch_idx)
        };
        let batch_payload = serde_json::json!({
            "branch": branch,
            "message": msg,
            "upserts": chunk_upserts,
            "deletes": chunk_deletes,
        })
        .to_string();
        let (status, resp_body) =
            http_request("POST", &batch_url, Some(&batch_payload), Some(&creds.token)).await?;
        if status != 200 {
            bail!("Batch push failed (HTTP {}): {}", status, resp_body);
        }
        let parsed: serde_json::Value = serde_json::from_str(&resp_body).unwrap_or_default();
        if parsed["unchanged"].as_bool() != Some(true) {
            any_changed = true;
        }
    }

    let remote_ref = spine_dir
        .join("refs")
        .join("remotes")
        .join("origin")
        .join(branch);
    let _ = write_ref_file(&remote_ref, &format!("{}\n", head_oid.to_hex()));

    if !any_changed {
        println!("Everything up-to-date on {}/{} ({})", owner, repo, branch);
    } else {
        println!(
            "Pushed atomic commit(s) to {}/{} (branch '{}': {} file(s), {} delete(s), {} batch(es))",
            owner,
            repo,
            branch,
            total_upserts,
            total_deletes,
            batch_idx
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn cmd_forge_pull(
    worktree_root: &Path,
    head_spine_dir: &Path,
    primary_spine_dir: &Path,
    remote_name: &str,
    remote_url: &str,
    branch: &str,
    hash_algo: HashAlgorithm,
    force: bool,
) -> Result<()> {
    if !force && head_spine_dir.join("index").exists() {
        let index = Index::load_from_file(head_spine_dir.join("index"))?;
        let store = CompositeObjectStore::new(primary_spine_dir, hash_algo, 3)?;
        let ignore = IgnoreRules::load_from_dir(worktree_root);
        let state = crate::resolve_head(head_spine_dir)?;
        let head_tree_id = match state.head_commit_id {
            Some(cid) => Some(spine_history::get_commit(&store, &cid)?.root_tree),
            None => None,
        };
        let rep = spine_worktree::compute_status(
            worktree_root,
            &index,
            &store,
            head_tree_id.as_ref(),
            &ignore,
        )?;
        if !rep.unstaged_modified.is_empty()
            || !rep.unstaged_deleted.is_empty()
            || !rep.staged_new.is_empty()
            || !rep.staged_modified.is_empty()
            || !rep.staged_deleted.is_empty()
        {
            bail!("Local uncommitted changes would be overwritten by pull. Commit them or pass --force.");
        }
    }

    let (host, owner, repo) = parse_forge_remote(remote_url)?;
    let creds = load_credentials(&host)?;
    let token = creds.as_ref().map(|c| c.token.as_str());
    let author = creds
        .as_ref()
        .map(|c| c.username.as_str())
        .unwrap_or("developer");

    let enc_branch = encode_query_component(branch);
    let index_path = head_spine_dir.join("index");

    // Incremental fast-path when working tree is clean and index exists
    if !force && index_path.exists() {
        let hashes_url = format!(
            "{}/api/v1/repos/{}/{}/files?branch={}&hashes=1",
            host, owner, repo, enc_branch
        );
        if let Ok((200, list_body)) = http_request("GET", &hashes_url, None, token).await {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&list_body) {
                if parsed["branch"].as_str() == Some(branch) {
                    if let Some(obj) = parsed["hashes"].as_object() {
                        let mut remote_hashes = std::collections::HashMap::new();
                        for (k, v) in obj {
                            if let Some(h) = v.as_str() {
                                let norm = k.replace('\\', "/").trim_start_matches('/').to_string();
                                if !is_safe_rel_path(&norm) {
                                    bail!("Remote returned unsafe file path: '{}'", k);
                                }
                                remote_hashes.insert(norm, h.to_string());
                            }
                        }

                        let mut index = Index::load_from_file(&index_path)?;
                        let store = CompositeObjectStore::new(primary_spine_dir, hash_algo, 3)?;
                        let mut local_paths = std::collections::HashSet::new();
                        let mut to_fetch = Vec::new();
                        let mut to_delete = Vec::new();

                        for entry in index.iter() {
                            local_paths.insert(entry.path.clone());
                            match remote_hashes.get(&entry.path) {
                                Some(remote_hash) => match store.read_object(&entry.object_id) {
                                    Ok((_, raw_bytes)) => {
                                        use sha2::Digest;
                                        let local_hash: String = sha2::Sha256::digest(&raw_bytes)
                                            .iter()
                                            .map(|b| format!("{:02x}", b))
                                            .collect();
                                        if &local_hash != remote_hash {
                                            to_fetch.push(entry.path.clone());
                                        }
                                    }
                                    Err(_) => {
                                        to_fetch.push(entry.path.clone());
                                    }
                                },
                                None => {
                                    to_delete.push(entry.path.clone());
                                }
                            }
                        }
                        for path in remote_hashes.keys() {
                            if !local_paths.contains(path) {
                                to_fetch.push(path.clone());
                            }
                        }

                        if to_fetch.is_empty() && to_delete.is_empty() {
                            let head_ref =
                                primary_spine_dir.join("refs").join("heads").join(branch);
                            if head_ref.exists() {
                                if let Ok(hex) = std::fs::read_to_string(&head_ref) {
                                    let trimmed = hex.trim();
                                    if !trimmed.is_empty() {
                                        let remote_ref = primary_spine_dir
                                            .join("refs")
                                            .join("remotes")
                                            .join(remote_name)
                                            .join(branch);
                                        let _ = spine_core::atomic_write_file(
                                            &remote_ref,
                                            format!("{}\n", trimmed).as_bytes(),
                                        );
                                    }
                                }
                            }
                            println!("Already up to date.");
                            return Ok(());
                        }

                        if to_fetch.len() <= 25
                            && (!remote_hashes.is_empty() || !to_delete.is_empty())
                        {
                            // Preflight untracked collision check before fetching/mutating disk
                            let delete_set: std::collections::HashSet<&str> =
                                to_delete.iter().map(|s| s.as_str()).collect();
                            for path in &to_fetch {
                                let target = worktree_root.join(path);
                                if target.is_dir() {
                                    if dir_has_non_deleted_files(
                                        worktree_root,
                                        &target,
                                        &delete_set,
                                    )? {
                                        bail!(
                                            "Directory '{}' blocks incoming file '{}'.",
                                            path,
                                            path
                                        );
                                    }
                                } else if target.exists() && !local_paths.contains(path) {
                                    bail!(
                                        "Untracked working tree path '{}' would be overwritten by pull. Move/commit it or pass --force.",
                                        path
                                    );
                                }
                                // Check ancestor prefixes are not regular files unless scheduled for deletion
                                let mut anc = PathBuf::new();
                                let comps: Vec<_> = Path::new(path).components().collect();
                                for comp in comps.iter().take(comps.len().saturating_sub(1)) {
                                    anc.push(comp);
                                    let anc_str = anc.to_string_lossy().replace('\\', "/");
                                    let anc_abs = worktree_root.join(&anc);
                                    if anc_abs.is_file() && !delete_set.contains(anc_str.as_str()) {
                                        bail!(
                                            "Existing file '{}' blocks parent directory for '{}'.",
                                            anc_str,
                                            path
                                        );
                                    }
                                }
                            }

                            let mut fetched_contents: Vec<(String, Vec<u8>)> =
                                Vec::with_capacity(to_fetch.len());
                            let mut all_ok = true;
                            for path in &to_fetch {
                                let file_url = format!(
                                    "{}/api/v1/repos/{}/{}/files?branch={}&path={}",
                                    host,
                                    owner,
                                    repo,
                                    enc_branch,
                                    encode_query_component(path)
                                );
                                match http_request("GET", &file_url, None, token).await {
                                    Ok((200, f_body)) => {
                                        if let Ok(f_json) =
                                            serde_json::from_str::<serde_json::Value>(&f_body)
                                        {
                                            if let Some(b64) = f_json["contentBase64"].as_str() {
                                                if let Ok(bytes) = decode_base64(b64) {
                                                    fetched_contents.push((path.clone(), bytes));
                                                    continue;
                                                }
                                            } else if let Some(content) = f_json["content"].as_str()
                                            {
                                                fetched_contents.push((
                                                    path.clone(),
                                                    content.as_bytes().to_vec(),
                                                ));
                                                continue;
                                            }
                                        }
                                        all_ok = false;
                                        break;
                                    }
                                    _ => {
                                        all_ok = false;
                                        break;
                                    }
                                }
                            }

                            if all_ok {
                                for p in &to_delete {
                                    let disk_p = worktree_root.join(p);
                                    if disk_p.exists() {
                                        let _ = std::fs::remove_file(&disk_p);
                                        let _ =
                                            spine_core::clean_empty_parent_dirs(worktree_root, p);
                                    }
                                    index.remove(p);
                                }
                                let mut updated = 0usize;
                                for (rel_path, bytes) in fetched_contents {
                                    let out_path = worktree_root.join(&rel_path);
                                    if out_path.is_dir() {
                                        bail!(
                                            "Non-empty directory '{}' blocks incoming file '{}'.",
                                            rel_path,
                                            rel_path
                                        );
                                    }
                                    if let Some(parent) = out_path.parent() {
                                        std::fs::create_dir_all(parent)?;
                                    }
                                    spine_core::atomic_write_file(&out_path, &bytes)?;
                                    updated += 1;
                                }
                                index.save_to_file(&index_path)?;
                                let remote_file_set: std::collections::HashSet<String> =
                                    remote_hashes.into_keys().collect();
                                commit_worktree_snapshot(
                                    worktree_root,
                                    head_spine_dir,
                                    primary_spine_dir,
                                    remote_name,
                                    remote_url,
                                    author,
                                    &format!("Pull {}/{} ({})", owner, repo, branch),
                                    hash_algo,
                                    branch,
                                    Some(&remote_file_set),
                                )?;
                                println!(
                                    "Pulled {} file(s) ({} deleted) incrementally from {}/{} ({})",
                                    updated,
                                    to_delete.len(),
                                    owner,
                                    repo,
                                    branch
                                );
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
    }

    let archive_url = format!(
        "{}/api/v1/repos/{}/{}/archive?branch={}",
        host, owner, repo, enc_branch
    );
    let (status, zip_bytes) = http_request_bytes("GET", &archive_url, None, token).await?;
    if status != 200 {
        let msg = String::from_utf8_lossy(&zip_bytes);
        bail!(
            "Failed to pull {}/{} (HTTP {}): {}",
            owner,
            repo,
            status,
            msg
        );
    }

    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("Invalid ZIP archive from server")?;
    let mut updated = 0usize;
    let mut remote_files = std::collections::HashSet::new();
    for i in 0..archive.len() {
        // Encrypted entries abort the clone: zip 0.6.6's `by_index` rejects
        // them with `PASSWORD_REQUIRED` when no password is supplied (this
        // extractor never supplies one). Keeps the RUSTSEC-2026-0545 class
        // unreachable here; full fix is the tracked zip >= 9 migration.
        let mut file = archive.by_index(i)?;
        let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let mut comps = enclosed.components();
        let rel_path: PathBuf = match comps.next() {
            Some(_) => {
                let tail: PathBuf = comps.collect();
                if tail.as_os_str().is_empty() {
                    continue;
                }
                tail
            }
            None => continue,
        };
        let out_path = worktree_root.join(&rel_path);
        if file.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            let norm = rel_path.to_string_lossy().replace('\\', "/");
            remote_files.insert(norm);
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            std::io::copy(&mut file, &mut out_file)?;
            updated += 1;
        }
    }

    // Remove tracked files that were deleted on the remote
    let index_path = head_spine_dir.join("index");
    if index_path.exists() {
        let mut index = Index::load_from_file(&index_path)?;
        let to_remove: Vec<String> = index
            .iter()
            .filter(|e| !remote_files.contains(&e.path))
            .map(|e| e.path.clone())
            .collect();
        for p in to_remove {
            let disk_p = worktree_root.join(&p);
            if disk_p.exists() {
                let _ = std::fs::remove_file(&disk_p);
                let _ = spine_core::clean_empty_parent_dirs(worktree_root, &p);
            }
            index.remove(&p);
        }
        index.save_to_file(&index_path)?;
    }

    commit_worktree_snapshot(
        worktree_root,
        head_spine_dir,
        primary_spine_dir,
        remote_name,
        remote_url,
        author,
        &format!("Pull {}/{} ({})", owner, repo, branch),
        hash_algo,
        branch,
        Some(&remote_files),
    )?;
    println!(
        "Pulled {} file(s) from {}/{} ({})",
        updated, owner, repo, branch
    );
    Ok(())
}

pub async fn cmd_forge_fetch(spine_dir: &Path, remote_name: &str, remote_url: &str) -> Result<()> {
    if !is_safe_rel_path(remote_name) {
        bail!("Invalid remote name '{}'", remote_name);
    }
    let (host, owner, repo) = parse_forge_remote(remote_url)?;
    let creds = load_credentials(&host)?;
    let token = creds.as_ref().map(|c| c.token.as_str());

    let url = format!("{}/api/v1/repos/{}/{}", host, owner, repo);
    let (status, body) = http_request("GET", &url, None, token).await?;
    if status != 200 {
        bail!(
            "Failed to fetch {}/{} (HTTP {}): {}",
            owner,
            repo,
            status,
            body
        );
    }

    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let mut synced = 0usize;
    if let Some(branches) = parsed["repository"]["branches"].as_object() {
        for (b_name, b_val) in branches {
            if !is_safe_rel_path(b_name) {
                continue;
            }
            let head_sha = b_val["headCommitId"].as_str().unwrap_or("").trim();
            if head_sha.is_empty() {
                continue;
            }
            let ref_path = spine_dir
                .join("refs")
                .join("remotes")
                .join(remote_name)
                .join(b_name);
            write_ref_file(&ref_path, &format!("{}\n", head_sha))?;
            synced += 1;
        }
    }
    println!(
        "Fetched {} remote branch ref(s) from {}/{} ({})",
        synced, owner, repo, remote_name
    );
    Ok(())
}

pub async fn cmd_forge_cluster_status(host: Option<&str>) -> Result<()> {
    let target_host = resolve_forge_host(host);
    let url = format!("{}/api/v1/cluster/status", target_host);
    let (status, body) = http_request("GET", &url, None, None).await?;
    if status != 200 {
        bail!("Failed to query cluster status (HTTP {}): {}", status, body);
    }
    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    println!("=== Spine Forge Cluster Status ({}) ===", target_host);
    println!(
        "  Service:    {}",
        parsed["service"].as_str().unwrap_or("spine-forge")
    );
    println!(
        "  Status:     {}",
        parsed["status"].as_str().unwrap_or("unknown")
    );
    println!(
        "  Protocol:   {}",
        parsed["protocol"].as_str().unwrap_or("Spine")
    );
    println!(
        "  Durability: {} ({})",
        parsed["durability_policy"].as_str().unwrap_or("SingleCopy"),
        parsed["azure_region"].as_str().unwrap_or("cloud")
    );
    if let Some(t) = parsed.get("telemetry") {
        println!(
            "  Telemetry:  {} public repos · {} commits · {} users",
            t["repositories"].as_u64().unwrap_or(0),
            t["total_commits"].as_u64().unwrap_or(0),
            t["users"].as_u64().unwrap_or(0)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_encode_query_component() {
        assert_eq!(encode_query_component("main"), "main");
        assert_eq!(encode_query_component("feat/a+b#1"), "feat%2Fa%2Bb%231");
        assert_eq!(
            encode_query_component("dir/my file.txt"),
            "dir%2Fmy%20file.txt"
        );
    }

    #[test]
    fn test_is_safe_rel_path() {
        assert!(is_safe_rel_path("README.md"));
        assert!(is_safe_rel_path("src/main.rs"));
        assert!(!is_safe_rel_path(""));
        assert!(!is_safe_rel_path("../secret"));
        assert!(!is_safe_rel_path("src/../secret"));
        assert!(!is_safe_rel_path("/abs/path"));
        assert!(!is_safe_rel_path(".spine/HEAD"));
        assert!(!is_safe_rel_path(".SPINE/config"));
    }

    #[test]
    fn test_decode_base64() {
        assert_eq!(decode_base64("SGVsbG8=").unwrap(), b"Hello");
        assert_eq!(decode_base64("SGVs\nbG8h").unwrap(), b"Hello!");
        assert!(decode_base64("SGVsbG8=A").is_err());
        assert!(decode_base64("A").is_err());
        assert!(decode_base64("SGVs$").is_err());
    }

    #[test]
    fn test_dir_has_non_deleted_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("foo");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        std::fs::write(dir.join("sub").join("b.txt"), b"b").unwrap();

        let mut del = HashSet::new();
        del.insert("foo/a.txt");
        assert!(dir_has_non_deleted_files(root, &dir, &del).unwrap());

        del.insert("foo/sub/b.txt");
        assert!(!dir_has_non_deleted_files(root, &dir, &del).unwrap());
    }
}

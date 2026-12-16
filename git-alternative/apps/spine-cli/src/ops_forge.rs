use crate::ops_credentials::{mask_token, HostCredentials, OsCredentialManager};
use anyhow::{bail, Context, Result};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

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
    "http://127.0.0.1:3000".to_string()
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn decode_chunked_bytes(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let Some(rel_crlf) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let len_line = String::from_utf8_lossy(&raw[pos..pos + rel_crlf]);
        let len_hex = len_line.trim().split(';').next().unwrap_or("");
        let Ok(chunk_len) = usize::from_str_radix(len_hex, 16) else {
            break;
        };
        pos += rel_crlf + 2;
        if chunk_len == 0 {
            break;
        }
        let end = (pos + chunk_len).min(raw.len());
        out.extend_from_slice(&raw[pos..end]);
        pos = end;
        if raw.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    out
}

/// Lightweight async HTTP/1.1 & HTTPS client returning raw bytes (UTF-8 & binary safe).
pub async fn http_request_bytes(
    method: &str,
    url_str: &str,
    body: Option<&str>,
    token: Option<&str>,
) -> Result<(u16, Vec<u8>)> {
    let mut current_url = url_str.trim().to_string();
    for _redirect in 0..5 {
        let is_https = current_url.starts_with("https://");
        let is_http = current_url.starts_with("http://");
        if !is_http && !is_https {
            bail!("URL must start with http:// or https:// (got {})", current_url);
        }

        let rest = if is_https {
            current_url.strip_prefix("https://").unwrap()
        } else {
            current_url.strip_prefix("http://").unwrap()
        };

        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };

        let (host, port) = if host_port.starts_with('[') {
            if let Some(end_bracket) = host_port.find(']') {
                let h = &host_port[1..end_bracket];
                let after = &host_port[end_bracket + 1..];
                let p = if let Some(p_str) = after.strip_prefix(':') {
                    p_str.parse().context("Invalid port")?
                } else {
                    if is_https { 443 } else { 80 }
                };
                (h, p)
            } else {
                bail!("Invalid IPv6 host in URL: {}", host_port);
            }
        } else if let Some(idx) = host_port.rfind(':') {
            let h = &host_port[..idx];
            let p: u16 = host_port[idx + 1..].parse().context("Invalid port")?;
            (h, p)
        } else {
            (host_port, if is_https { 443 } else { 80 })
        };

        let connect_addr = if host.contains(':') {
            format!("[{}]:{}", host, port)
        } else {
            format!("{}:{}", host, port)
        };
        let tcp_stream = TcpStream::connect(&connect_addr)
            .await
            .with_context(|| format!("Connecting to {}", connect_addr))?;

        let host_header = if (is_https && port == 443) || (is_http && port == 80) {
            if host.contains(':') { format!("[{}]", host) } else { host.to_string() }
        } else if host.contains(':') {
            format!("[{}]:{}", host, port)
        } else {
            format!("{}:{}", host, port)
        };

        let mut req_str = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: nerve-cli/0.2.0\r\nAccept: */*\r\nConnection: close\r\n",
            method, path, host_header
        );

        if let Some(tok) = token {
            req_str.push_str(&format!("Authorization: Bearer {}\r\n", tok));
        }

        if let Some(b) = body {
            req_str.push_str("Content-Type: application/json\r\n");
            req_str.push_str(&format!("Content-Length: {}\r\n\r\n", b.len()));
            req_str.push_str(b);
        } else {
            req_str.push_str("\r\n");
        }

        let resp_bytes = if is_https {
            let server_name = rustls_pki_types::ServerName::try_from(host.to_string())
                .map_err(|e| anyhow::anyhow!("Invalid server name {}: {:?}", host, e))?;

            let mut root_store = rustls::RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let client_cfg = rustls::ClientConfig::builder()
                .with_root_certificates(root_store)
                .with_no_client_auth();

            let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
            let mut tls_stream = connector
                .connect(server_name, tcp_stream)
                .await
                .with_context(|| format!("TLS handshake failed with {}", host))?;

            tls_stream.write_all(req_str.as_bytes()).await?;
            tls_stream.flush().await?;

            let mut buf = Vec::new();
            tls_stream.read_to_end(&mut buf).await?;
            buf
        } else {
            let mut stream = tcp_stream;
            stream.write_all(req_str.as_bytes()).await?;
            stream.flush().await?;

            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await?;
            buf
        };

        let header_end = find_header_end(&resp_bytes).unwrap_or(resp_bytes.len());
        let header_part = String::from_utf8_lossy(&resp_bytes[..header_end]);
        let raw_body = if header_end + 4 <= resp_bytes.len() {
            &resp_bytes[header_end + 4..]
        } else {
            &[]
        };

        let status_code: u16 = header_part
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap_or(500);

        if method.eq_ignore_ascii_case("GET")
            && matches!(status_code, 301 | 302 | 303 | 307 | 308)
        {
            if let Some(loc_line) = header_part
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("location:"))
            {
                let loc = loc_line.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
                if loc.starts_with("http://") || loc.starts_with("https://") {
                    current_url = loc.to_string();
                    continue;
                } else if loc.starts_with('/') {
                    let scheme = if is_https { "https" } else { "http" };
                    current_url = format!("{}://{}{}", scheme, host_header, loc);
                    continue;
                }
            }
        }

        let body_bytes = if header_part.to_lowercase().contains("transfer-encoding: chunked") {
            decode_chunked_bytes(raw_body)
        } else {
            raw_body.to_vec()
        };

        return Ok((status_code, body_bytes));
    }

    bail!("Too many HTTP redirects")
}

/// Lightweight async HTTP 1.1 and HTTPS client supporting certificate validation.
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
            "Not logged in to {}. Run `spine auth login` first.",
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
    let clean_host = host.trim_end_matches('/');

    if let Some(tok) = token {
        // Authenticate via token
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

    println!("Enter password:");
    let mut pwd = String::new();
    std::io::stdin().read_line(&mut pwd)?;
    let clean_pwd = pwd.trim();

    let login_url = format!("{}/api/v1/auth/login", clean_host);
    let payload = serde_json::json!({
        "login": user_str,
        "password": clean_pwd
    });

    let (status, body) = http_request("POST", &login_url, Some(&payload.to_string()), None).await?;
    if status != 200 {
        bail!("Login failed: {}", body);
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
    let creds =
        load_credentials(&target_host)?.context("Not logged in. Run `nerve auth login` first.")?;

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
        bail!("Failed to create repository: {}", body);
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
    println!("  URL:     {}/repo/{}/{}", target_host, repo_owner, repo_name);
    Ok(())
}

pub async fn cmd_repo_clone(
    target: &str,
    dir: Option<&str>,
    host: Option<&str>,
) -> Result<()> {
    let target_host = resolve_forge_host(host);
    let clean = target.trim().trim_matches('/');
    let (owner, repo) = clean
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("Expected <owner>/<repo> (got '{}')", target))?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        bail!("Expected <owner>/<repo> (got '{}')", target);
    }

    let token = load_credentials(&target_host)?.map(|c| c.token);
    let archive_url = format!(
        "{}/api/v1/repos/{}/{}/archive",
        target_host, owner, repo
    );
    let (status, zip_bytes) =
        http_request_bytes("GET", &archive_url, None, token.as_deref()).await?;
    if status != 200 {
        let msg = String::from_utf8_lossy(&zip_bytes);
        bail!("Failed to clone {}/{} (HTTP {}): {}", owner, repo, status, msg);
    }

    let dest_dir = std::path::PathBuf::from(dir.unwrap_or(repo));
    if dest_dir.exists() {
        bail!("Destination '{}' already exists", dest_dir.display());
    }
    std::fs::create_dir_all(&dest_dir)?;

    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("Invalid ZIP archive from server")?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        // Strip top-level `<repo>-<branch>/` directory if present
        let mut comps = enclosed.components();
        let rel_path: std::path::PathBuf = match comps.next() {
            Some(_) => {
                let tail: std::path::PathBuf = comps.collect();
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

    println!("Cloned {}/{} into {}", owner, repo, dest_dir.display());
    Ok(())
}

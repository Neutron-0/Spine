use crate::artifact::ArtifactService;
use crate::auth::mail::MailDelivery;
use crate::auth::pat::hash_pat;
use crate::auth::rate_limit::RateLimiter;
use crate::auth::session::hash_session_token;
use crate::coordinator::CoordinatorClient;
use crate::core::profile::DeploymentProfile;
use crate::core::types::*;
use crate::db::Database;
use crate::packages::{CargoRegistryAdapter, PackageService};
use crate::permissions::PermissionService;
use crate::releases::ReleaseService;
use crate::repository::service::RepositoryService;
use crate::storage::vcs::NativeVcsService;
use axum::{
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::Response,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub profile: DeploymentProfile,
    /// HMAC signing key for capability tickets (resolved from
    /// `SPINE_AUTH_SECRET_KEY`/`SPINE_LFS_SECRET`; never the public
    /// development default under `core-forge-v1` — see `core::auth_secret`).
    pub auth_secret_key: [u8; 32],
    pub db: Arc<dyn Database>,
    pub permissions: Arc<PermissionService>,
    pub repositories: Arc<RepositoryService>,
    pub vcs: Arc<NativeVcsService>,
    pub rate_limiter: Arc<RateLimiter>,
    pub mail: Arc<dyn MailDelivery>,
    pub coordinator: Option<CoordinatorClient>,
    pub artifacts: Arc<ArtifactService>,
    pub releases: Arc<ReleaseService>,
    pub packages: Arc<PackageService>,
    pub cargo: Arc<CargoRegistryAdapter>,
    pub webhooks: Arc<crate::webhook::WebhookService>,
    pub webhook_worker: Arc<crate::webhook::WebhookOutboxWorker>,
    pub workflows: Arc<crate::workflow::WorkflowService>,
    pub scheduler: Arc<crate::workflow::WorkflowScheduler>,
    pub runners: Arc<crate::runner::RunnerService>,
    pub runner_executor: Arc<crate::runner::IsolatedRunnerExecutor>,
    pub search: Arc<crate::search::SearchService>,
    pub discussions: Arc<crate::discussions::DiscussionService>,
    pub discovery: Arc<crate::discovery::DiscoveryService>,
    pub security: Arc<crate::security::SecurityService>,
    pub public_origin: String,
    pub consistency_barrier: Arc<crate::backup::ConsistencyBarrier>,
    pub storage_nodes: Vec<(String, String)>,
    pub active_maintenance: Arc<tokio::sync::Mutex<Option<crate::backup::MaintenanceGuard>>>,
    pub upload_semaphore: Arc<tokio::sync::Semaphore>,
    /// Security (P2-4): per-server bound on concurrent receive-pack
    /// ingestion (the handler materializes pushed packs in RAM).
    pub receive_pack_semaphore: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    pub async fn acquire_upload_permit(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, crate::core::error::ForgeError> {
        self.upload_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                crate::core::error::ForgeError::RateLimited(
                    "Upload concurrency limit reached. Please retry your upload shortly."
                        .to_string(),
                )
            })
    }

    pub fn storage_root(&self) -> &std::path::Path {
        self.vcs.storage_root()
    }

    pub fn with_public_origin(mut self, origin: impl Into<String>) -> Self {
        self.public_origin = origin.into();
        self
    }

    pub fn new_with_defaults(
        db: Arc<dyn Database>,
        storage_root: &std::path::Path,
        coordinator: Option<CoordinatorClient>,
    ) -> Result<Self, anyhow::Error> {
        Self::new_with_profile(
            DeploymentProfile::Development,
            db,
            storage_root,
            coordinator,
        )
    }

    pub fn new_with_profile(
        profile: DeploymentProfile,
        db: Arc<dyn Database>,
        storage_root: &std::path::Path,
        coordinator: Option<CoordinatorClient>,
    ) -> Result<Self, anyhow::Error> {
        let permissions = Arc::new(PermissionService::new(Arc::clone(&db)));
        let repositories = Arc::new(RepositoryService::new(
            Arc::clone(&db),
            Arc::clone(&permissions),
        ));
        let vcs = Arc::new(NativeVcsService::new(storage_root));
        let rate_limiter = Arc::new(RateLimiter::new());
        let mail = Arc::new(crate::auth::DevMailCatcher::new());

        let artifact_store_path = storage_root.join("artifacts");
        let artifact_store = Arc::new(spine_artifact::LocalArtifactStore::new(
            artifact_store_path,
        )?);
        let artifacts = Arc::new(ArtifactService::new(Arc::clone(&db), artifact_store));
        let releases = Arc::new(ReleaseService::new(Arc::clone(&db), Arc::clone(&artifacts)));
        let packages = Arc::new(PackageService::new(Arc::clone(&db), Arc::clone(&artifacts)));
        let cargo = Arc::new(CargoRegistryAdapter::new(Arc::clone(&packages)));

        let ssrf = crate::webhook::SsrfValidator::new(profile != DeploymentProfile::CoreForge);
        let webhooks = Arc::new(crate::webhook::WebhookService::new(
            Arc::clone(&db),
            ssrf.clone(),
        ));
        let webhook_worker = Arc::new(crate::webhook::WebhookOutboxWorker::new(
            Arc::clone(&db),
            ssrf,
        ));
        let scheduler = Arc::new(
            crate::workflow::WorkflowScheduler::new(Arc::clone(&db), Some((*webhooks).clone()))
                .with_profile(profile),
        );
        let workflows = Arc::new(
            crate::workflow::WorkflowService::new(Arc::clone(&db), Some((*webhooks).clone()))
                .with_profile(profile),
        );
        let runners = Arc::new(
            crate::runner::RunnerService::new(Arc::clone(&db), (*scheduler).clone())
                .with_profile(profile),
        );
        let runner_workspace_root = storage_root.join("runner_workspaces");
        let runner_executor = Arc::new(
            crate::runner::IsolatedRunnerExecutor::new(runner_workspace_root).with_profile(profile),
        );

        let search = Arc::new(crate::search::SearchService::new(
            Arc::clone(&db),
            Arc::clone(&permissions),
            storage_root.to_path_buf(),
        ));
        let discussions = Arc::new(crate::discussions::DiscussionService::new(
            Arc::clone(&db),
            Arc::clone(&permissions),
        ));
        let discovery = Arc::new(crate::discovery::DiscoveryService::new(
            Arc::clone(&db),
            Arc::clone(&permissions),
            storage_root.to_path_buf(),
        ));
        let security = Arc::new(crate::security::SecurityService::new(
            Arc::clone(&db),
            Arc::clone(&permissions),
            storage_root.to_path_buf(),
        ));

        let public_origin = std::env::var("FORGE_PUBLIC_ORIGIN")
            .or_else(|_| std::env::var("APP_URL"))
            .unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());

        let consistency_barrier = Arc::new(
            crate::backup::ConsistencyBarrier::new().with_storage_root(vcs.storage_root()),
        );

        // Resolve the capability-ticket signing key (security: P0-2). Under
        // core-forge-v1 an unset/default key is fatal here as well as at
        // server startup, so no AppState can ever carry the forgeable default.
        let configured_secret = std::env::var("SPINE_AUTH_SECRET_KEY")
            .ok()
            .or_else(|| std::env::var("SPINE_LFS_SECRET").ok());
        let auth_secret_key =
            crate::core::resolve_auth_secret_key(&profile, configured_secret.as_deref())
                .map_err(|e| anyhow::anyhow!("capability-ticket signing key error: {}", e))?;

        Ok(Self {
            profile,
            auth_secret_key,
            db,
            permissions,
            repositories,
            vcs,
            rate_limiter,
            mail,
            coordinator,
            artifacts,
            releases,
            packages,
            cargo,
            webhooks,
            webhook_worker,
            workflows,
            scheduler,
            runners,
            runner_executor,
            search,
            discussions,
            discovery,
            security,
            public_origin,
            consistency_barrier,
            storage_nodes: Vec::new(),
            active_maintenance: Arc::new(tokio::sync::Mutex::new(None)),
            upload_semaphore: Arc::new(tokio::sync::Semaphore::new(16)),
            // Security (P2-4): per-server receive-pack concurrency bound.
            receive_pack_semaphore: Arc::new(tokio::sync::Semaphore::new(
                crate::api::routes_git_http::RECEIVE_PACK_MAX_CONCURRENT,
            )),
        })
    }
}

/// Security (P2-1): PAT access class for an API group.
///
/// `PersonalAccessToken::has_scope` was exported but never called by any
/// route or middleware, so any valid PAT — even one issued with only
/// `repo:read` — had full API access. This mapping confines PATs to the
/// repo/package/self-service groups and default-denies everything else;
/// session-cookie authentication is unaffected (handlers enforce their own
/// role checks for those).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatAccess {
    /// PATs may call this endpoint with any valid, unexpired token
    /// (self-service or public endpoints; handlers enforce their own checks).
    AllowAny,
    /// PATs must carry the named scope.
    Scope(&'static str),
    /// PATs are not permitted on this API group.
    Denied,
}

/// Maps a request to the PAT access class for its API group.
///
/// Enforcement model (P2-1): groups with a defined scope vocabulary are
/// scope-checked (admin; repo routes; package/crate/artifact routes; the
/// root-mounted git transports). Privileged/operator groups (runner
/// registration — admin-gated at the route per P0-1; server-side
/// migration) are default-denied for PATs. All other groups are
/// user-scoped self-service APIs whose per-handler ownership/role checks
/// (verified present across groups by the security review) are the gate.
pub fn pat_access_for(method: &axum::http::Method, path: &str) -> PatAccess {
    let is_read = matches!(method, &axum::http::Method::GET | &axum::http::Method::HEAD);
    if path.starts_with("/api/v1/admin") {
        return PatAccess::Scope("admin");
    }
    if path.starts_with("/api/v1/runners") {
        return PatAccess::Denied;
    }
    if path.starts_with("/api/v1/migration") {
        return PatAccess::Denied;
    }
    // Native git smart-http + LFS transport are mounted at the router root
    // (no /api/v1 prefix): /:owner/:repo_git/info/refs, /git-upload-pack,
    // /git-receive-pack, /info/lfs/...
    if path.ends_with("/info/refs") || path.contains("/git-upload-pack") {
        return PatAccess::Scope("repo:read");
    }
    if path.contains("/git-receive-pack") {
        return PatAccess::Scope("repo:write");
    }
    if path.contains("/info/lfs/objects/batch") {
        // Batch negotiation exposes metadata/download actions; uploads go
        // through the object/chunk endpoints below.
        return PatAccess::Scope("repo:read");
    }
    if path.contains("/info/lfs/") {
        return PatAccess::Scope(if is_read { "repo:read" } else { "repo:write" });
    }
    if path == "/api/v1/repos" || path.starts_with("/api/v1/repos/") {
        return PatAccess::Scope(if is_read { "repo:read" } else { "repo:write" });
    }
    if path.starts_with("/api/v1/packages")
        || path.starts_with("/api/v1/crates")
        || path.starts_with("/api/v1/artifacts")
    {
        return PatAccess::Scope(if is_read {
            "packages:read"
        } else {
            "packages:write"
        });
    }
    PatAccess::AllowAny
}

fn pat_forbidden_response(message: String) -> Response {
    let body = serde_json::json!({ "error": message }).to_string();
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| Response::new(axum::body::Body::empty()))
}

pub async fn auth_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let mut resolved_user: Option<User> = None;
    let mut resolved_session: Option<UserSession> = None;

    // 1. Check Authorization header: Bearer <token>
    let auth_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim());

    let pat_header = req
        .headers()
        .get("X-Spine-Token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim());

    // 2. Check Cookie header: spine_session=<token>
    let cookie_token = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|c| {
                let trimmed = c.trim();
                trimmed
                    .strip_prefix("spine_session=")
                    .map(|tok| tok.trim().to_string())
            })
        });

    let now = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);

    if let Some(raw_auth) = auth_header {
        let token_str = raw_auth.strip_prefix("Bearer ").unwrap_or(raw_auth).trim();
        if token_str.starts_with("sp_pat_") || token_str.starts_with("spine_pat_") {
            let p_hash = hash_pat(token_str);
            if let Ok(Some(pat)) = state.db.get_pat_by_hash(&p_hash).await {
                if !pat.revoked && pat.expires_at_nanos >= now {
                    // Security (P2-1): enforce PAT scopes before resolving
                    // the user. Out-of-scope or default-denied requests get
                    // 403 and never reach the handlers.
                    match pat_access_for(req.method(), req.uri().path()) {
                        PatAccess::Scope(required)
                            if !crate::auth::pat::has_scope(&pat.scopes, required) =>
                        {
                            return pat_forbidden_response(format!(
                                "Token lacks required scope '{}' for this endpoint",
                                required
                            ));
                        }
                        PatAccess::Denied => {
                            return pat_forbidden_response(
                                "Personal access tokens are not permitted on this API group"
                                    .to_string(),
                            );
                        }
                        _ => {}
                    }
                    let _ = state.db.update_pat_last_used(&pat.id, now).await;
                    if let Ok(Some(u)) = state.db.get_user_by_id(&pat.user_id).await {
                        resolved_user = Some(u);
                    }
                }
            }
        } else {
            let s_hash = hash_session_token(token_str);
            if let Ok(Some(sess)) = state.db.get_session_by_hash(&s_hash).await {
                if !sess.revoked && sess.expires_at_nanos >= now {
                    if let Ok(Some(u)) = state.db.get_user_by_id(&sess.user_id).await {
                        resolved_user = Some(u);
                        resolved_session = Some(sess);
                    }
                }
            }
        }
    } else if let Some(pat_token) = pat_header {
        let p_hash = hash_pat(pat_token);
        if let Ok(Some(pat)) = state.db.get_pat_by_hash(&p_hash).await {
            if !pat.revoked && pat.expires_at_nanos >= now {
                // Security (P2-1): enforce PAT scopes (see Bearer branch).
                match pat_access_for(req.method(), req.uri().path()) {
                    PatAccess::Scope(required)
                        if !crate::auth::pat::has_scope(&pat.scopes, required) =>
                    {
                        return pat_forbidden_response(format!(
                            "Token lacks required scope '{}' for this endpoint",
                            required
                        ));
                    }
                    PatAccess::Denied => {
                        return pat_forbidden_response(
                            "Personal access tokens are not permitted on this API group"
                                .to_string(),
                        );
                    }
                    _ => {}
                }
                let _ = state.db.update_pat_last_used(&pat.id, now).await;
                if let Ok(Some(u)) = state.db.get_user_by_id(&pat.user_id).await {
                    resolved_user = Some(u);
                }
            }
        }
    } else if let Some(session_token) = cookie_token {
        let s_hash = hash_session_token(&session_token);
        if let Ok(Some(sess)) = state.db.get_session_by_hash(&s_hash).await {
            if !sess.revoked && sess.expires_at_nanos >= now {
                if let Ok(Some(u)) = state.db.get_user_by_id(&sess.user_id).await {
                    resolved_user = Some(u);
                    resolved_session = Some(sess);
                }
            }
        }
    }

    if let Some(user) = resolved_user {
        req.extensions_mut().insert(user);
    }
    if let Some(sess) = resolved_session {
        req.extensions_mut().insert(sess);
    }

    next.run(req).await
}

pub async fn request_id_middleware(req: Request, next: Next) -> Response {
    let req_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let mut resp = next.run(req).await;
    resp.headers_mut().insert(
        header::HeaderName::from_static("x-request-id"),
        header::HeaderValue::from_str(&req_id).unwrap(),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    /// Security regression (P2-1): PAT scope mapping must confine repo-read
    /// tokens to reads, require write scopes for mutations, require admin
    /// for admin routes, and default-deny management API groups.
    #[test]
    fn pat_access_maps_repo_routes_by_method() {
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/repos/alice/proj"),
            PatAccess::Scope("repo:read")
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/repos"),
            PatAccess::Scope("repo:write")
        );
        assert_eq!(
            pat_access_for(&Method::DELETE, "/api/v1/repos/alice/proj"),
            PatAccess::Scope("repo:write")
        );
    }

    #[test]
    fn pat_access_requires_admin_for_admin_routes() {
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/admin/maintenance/acquire"),
            PatAccess::Scope("admin")
        );
    }

    #[test]
    fn pat_access_maps_package_groups() {
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/crates/some-crate/1.0.0/download"),
            PatAccess::Scope("packages:read")
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/packages/alice/artifact/versions"),
            PatAccess::Scope("packages:write")
        );
        assert_eq!(
            pat_access_for(&Method::PUT, "/api/v1/artifacts/alice/x/versions/1.0.0"),
            PatAccess::Scope("packages:write")
        );
    }

    #[test]
    fn pat_access_allows_self_service_and_public_groups() {
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/auth/session"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/user/me"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/health/live"),
            PatAccess::AllowAny
        );
    }

    #[test]
    fn pat_access_denies_privileged_and_operator_groups() {
        // Runner registration is admin-gated at the route (P0-1) and not a
        // PAT flow; server-side migration is an operator feature.
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/runners/register"),
            PatAccess::Denied
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/runners/jobs/acquire"),
            PatAccess::Denied
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/api/v1/migration/run"),
            PatAccess::Denied
        );
    }

    #[test]
    fn pat_access_allows_user_scoped_groups_to_handler_checks() {
        // User-scoped self-service groups reach their per-handler
        // ownership/role checks (verified by the security review); the
        // cross-tenant regression suite depends on PATs reaching these.
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/users/alice"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/orgs/x"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/webhooks/wh_1"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/notifications"),
            PatAccess::AllowAny
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/api/v1/workflows/runs"),
            PatAccess::AllowAny
        );
    }

    /// Security regression (P2-1): the root-mounted git smart-http and LFS
    /// transport must map to repo scopes, not default-deny (PAT-based git
    /// auth is the documented flow).
    #[test]
    fn pat_access_maps_root_level_git_transport() {
        assert_eq!(
            pat_access_for(&Method::GET, "/alice/proj/info/refs"),
            PatAccess::Scope("repo:read")
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/alice/proj/git-upload-pack"),
            PatAccess::Scope("repo:read")
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/alice/proj/git-receive-pack"),
            PatAccess::Scope("repo:write")
        );
        assert_eq!(
            pat_access_for(&Method::POST, "/alice/proj/info/lfs/objects/batch"),
            PatAccess::Scope("repo:read")
        );
        assert_eq!(
            pat_access_for(&Method::GET, "/alice/proj/info/lfs/objects/abc"),
            PatAccess::Scope("repo:read")
        );
        assert_eq!(
            pat_access_for(&Method::PUT, "/alice/proj/info/lfs/objects/abc"),
            PatAccess::Scope("repo:write")
        );
    }

    #[test]
    fn has_scope_enforces_the_mapping() {
        let read_only = vec!["repo:read".to_string()];
        // The P2-1 example: a repo:read-only PAT must not write repos.
        assert!(crate::auth::pat::has_scope(&read_only, "repo:read"));
        assert!(!crate::auth::pat::has_scope(&read_only, "repo:write"));
        assert!(!crate::auth::pat::has_scope(&read_only, "admin"));
        let write_full = vec!["repo:read".to_string(), "repo:write".to_string()];
        assert!(crate::auth::pat::has_scope(&write_full, "repo:write"));
    }
}

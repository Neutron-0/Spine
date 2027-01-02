# AI Engineering Context Document

## Project Overview
Spine is a Rust-native Git alternative with companion forge backends and a Next.js web UI. Two repositories exist:

1. **`C:\vault\Spine\`** — Contains two Rust workspaces:
   - **`git-alternative/`** — The Rust VCS workspace:
     - `spine-core`: primitives (`ObjectId`, `HashAlgorithm`, `FileMode`, `Commit`, `atomic_write_file`)
     - `spine-format`: binary serializers/deserializers for Tree/Commit/AnnotatedTag objects
     - `spine-object-store`: loose + packfile (`.spk`/`.spidx`) content-addressed storage with Zstandard compression
     - `spine-index`: staged file index (`Index`, `IndexEntry`, `StageStatus`)
     - `spine-worktree`: checkout, staging, status, worktrees (`multi.rs`), stash (`stash.rs`)
     - `spine-merge`: 3-way text merge, `MergeState`/`RebaseState`/`CherryPickState`/`RevertState`
     - `spine-history`: `walk_history`, `compute_blame`, bisect, `find_commits_between`
     - `spine-integrity`: `run_fsck` integrity verification
     - `spine-net`: QUIC/TCP+TLS native pack protocol, `SpineUrl`, negotiation, closure validation
     - `spine-journal`: transaction journal for undo/redo
     - `spine-artifact`: LFS-like chunked artifact storage
     - `spine-cluster`: distributed coordination
     - `apps/spine-cli`: the `nerve`/`spine` CLI
     - `apps/spine-daemon`, `apps/spine-storage-node`, `apps/spine-coordinator`
   - **`github-alternative/backend/` (`spine-api`)** — Rust Axum forge backend (REST API, Git Smart HTTP, LFS, SSH, webhooks, workflows, artifacts, packages, search, discovery, maintenance consistency barrier). Upgraded to **`sqlx 0.8.6`** (`runtime-tokio`, `tls-rustls`) for Rust 1.101 compatibility.

2. **`C:\vault\spine-web\`** — Next.js 16 forge UI + REST API with `node:sqlite` transactional store and bidirectional `/spine-sync` bridge (`src/lib/spine-sync/*`).

## Verification Environment (Windows)
```powershell
$env:PATH = "C:\Users\panch\AppData\Local\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin;" + $env:PATH
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "gcc"
$env:RUSTFLAGS = "-C link-arg=-Wl,--stack,8388608"
cargo +stable-x86_64-pc-windows-gnu <command>
```
- MSVC `link.exe` is unavailable; use the GNU toolchain with GCC linker. The env vars above MUST be set in every shell invocation because `.cargo/config.toml` carries MSVC-style `/STACK:8388608` rustflags.
- PowerShell execution policy blocks `npx.ps1`/`npm.ps1` — use `npx.cmd`/`npm.cmd`.
- **`git-alternative/`**: `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo test --workspace` passes.
- **`github-alternative/backend/`**: `cargo clippy --all-targets -- -D warnings` exit 0; unit (3/3) and integration tests pass except 2 of 7 bash-script tests in `maintenance_barrier_endpoint_test` (WSL `/bin/bash` unavailable on Windows host).
- **`spine-web`** (Node 26): `npm.cmd run test:sync` (52/52 pass); `node --test src/lib/server-db-sqlite.test.ts` (8/8 pass); `npx.cmd tsc --noEmit` (0 errors); `npm.cmd run build` (exit 0).
- `cargo fmt --check` has pre-existing unformatted files in `apps/spine-cli/src/lib.rs`, `spine-worktree/src/lib.rs`, `spine-worktree/src/stash.rs` — not regressions.

## Recent Iteration History (see `.agent/AUTONOMOUS_ENGINEERING_LOG.md` for all 260)
- **218** (`spine-web f6a5b05`): SQLite `busy_timeout`, serialized fresh-install/migration init, multi-process concurrency unit tests
- **219 & 222** (`spine-web 3495f28`, `576a7db`): reverse sync bridge (web-UI edits/merges/branches/rollback → native `/spine-sync` objects)
- **220** (`Spine 83420a9`): remove duplicate `tempfile` from non-dev deps in `spine-journal`
- **221** (`spine-web c29b61f`): guard `localStorage.setItem` in settings page
- **223** (`spine-web f591dd3`): deadlock-free (`withRepoLocks`) `/spine-sync` dir move/remove/copy on repo rename/transfer/delete/fork; `loadMeta` ENOENT-only fallback
- **224** (`Spine 5aa765c`): validate `ObjectType::Blob` for `FileMode::Symlink` in closure; fail-closed `--authorized-keys` in `spine-daemon`
- **225 & 226** (`spine-web 4a34515`, `66c8b5d`): lowercased `repoLockKey`, skip redundant `saveMeta`; reject NUL-byte payloads in web commit/file PUT routes
- **227, 228, 232, 238, 247** (`spine-web cef7ad1`, `d206545`, `819c7bb`, `3674ae6`, `66c48b9`): UI `maxLength` caps, `aria-pressed`, theme consistency, draft reset, memoized issue/PR lists, PR refetch guard, `apiFetch` `Content-Type` default restricted to string bodies
- **229** (`Spine c9c4160`): upgrade `sqlx` `0.7.4 → 0.8.6` for Rust 1.101 compatibility and restore zero-warning clippy in `spine-api`
- **230** (`Spine eca22a0`): propagate `CoordinatorStore` errors in `AllocateRepository`
- **231–246** (`Spine 09298ab`..`012ae85`): `spine-api` security & validation — LFS `serde_json` errors, constant-time admin token compare, trimmed artifact names, branch protection validation, query `limit` clamps, secret name regex, **P0** block admin self-scope in `create_pat`, `MAX_PASSWORD_BYTES = 512`, overall upload `timeout_at` deadline
- **248–252** (`Spine c7bae56`..`520dd06`): `consistency_barrier` write permits on 13 missing mutations; `404` for unreadable private repos on `receive-pack`; fail-closed branch protection & LFS lock checks; safe ref-name traversal guard
- **253–260** (`Spine 7bef5ea`..`5a1bd5e`): bounded `RateLimiter`, omit `token_hash` from `list_runners`, cargo publish parser hardening, Unix `0o600` SSH host key, repo permission/provisioning error propagation + read-before-delete, artifact quota overflow/`i64::try_from` fix, RPC I/O timeout + SSH buffer bounds, `website_url` scheme validation, webhook backoff/Host/CRLF + discussion category repo scoping, search UTF-8 panic/symlink/size guards, webhook `N²` fan-out fix

## Remaining Backlog
- **CI / Environment:** Run the 2 bash-script tests in `maintenance_barrier_endpoint_test` on Linux/CI.
- **`spine-web` optional follow-ups:** relational SQLite normalization (if scale warrants it); cross-repo content-addressed blob dedup with GC/reference tracking; JSON-clone mock test infrastructure; optional auto-merge on diverged native pull.
- **`spine-api` optional follow-ups:** continue auditing remaining handlers/services; strict `durability` param parsing in `git_smart_http` if not yet tightened.

## Key Conventions
- Every iteration: focused fix commit, then a docs commit recording the iteration in `.agent/AUTONOMOUS_ENGINEERING_LOG.md`.
- All commits are local only — never push, never rewrite history, never deploy without explicit user authorization.
- Git identity: `Neutron-0 <neutron275u@gmail.com>`.
- Security checks fail closed; private-repo write/delete probes check read access first (`404` before `403`).
- Deserializers must reject trailing bytes, duplicates, and unsafe names; serializers must use checked (non-truncating) casts.
- Cross-repo `/spine-sync` directory operations lock sorted repo keys (`withRepoLocks`) to prevent deadlocks.

## Stop Condition
Session ends on explicit user stop command (e.g. `STOP AUTONOMOUS ENGINEERING` or wrap-up request). This session was stopped by user request after iteration 260.

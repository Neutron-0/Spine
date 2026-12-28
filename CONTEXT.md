# AI Engineering Context Document

## Project Overview
Spine is a Rust-native Git alternative with a companion web forge. Two primary codebases exist:

1. **`git-alternative/`** — The Rust VCS workspace (primary focus of recent iterations):
   - `spine-core`: primitives (`ObjectId`, `HashAlgorithm`, `FileMode`, `Commit`, `atomic_write_file`)
   - `spine-format`: binary serializers/deserializers for Tree/Commit/AnnotatedTag objects
   - `spine-object-store`: loose + packfile (`.spk`/`.spidx`) content-addressed storage with Zstandard compression
   - `spine-index`: staged file index (`Index`, `IndexEntry`, `StageStatus`)
   - `spine-worktree`: checkout, staging, status, worktrees (`multi.rs`), stash (`stash.rs`)
   - `spine-merge`: 3-way text merge, `MergeState`/`RebaseState`/`CherryPickState`/`RevertState`
   - `spine-history`: `walk_history`, `compute_blame`, bisect, `find_commits_between`
   - `spine-integrity`: `run_fsck` integrity verification
   - `spine-net`: QUIC/TCP+TLS native pack protocol, `SpineUrl`, negotiation
   - `spine-journal`: transaction journal for undo/redo
   - `spine-artifact`: LFS-like chunked artifact storage
   - `spine-cluster`: distributed coordination
   - `apps/spine-cli`: the `nerve`/`spine` CLI
   - `apps/spine-daemon`, `apps/spine-storage-node`, `apps/spine-coordinator`

2. **`spine-web/`** (separate directory `C:\vault\spine-web`) — Next.js 16 forge UI + REST API.

## Verification Environment (Windows)
```
$env:PATH = "C:\Users\panch\AppData\Local\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin;" + $env:PATH
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "gcc"
$env:RUSTFLAGS = "-C link-arg=-Wl,--stack,8388608"
cargo +stable-x86_64-pc-windows-gnu <command>
```
- MSVC `link.exe` is unavailable; use the GNU toolchain with GCC linker. The env vars above MUST be set in every shell invocation: the repo `.cargo/config.toml` carries MSVC-style `/STACK:8388608` rustflags that break the GNU linker unless `RUSTFLAGS` overrides them.
- PowerShell execution policy blocks `npx.ps1`/`npm.ps1` — use `npx.cmd`/`npm.cmd`.
- `cargo test --workspace` passes 78 test suites, 0 failures on this environment.
- `cargo fmt --check` has pre-existing unformatted files in `apps/spine-cli/src/lib.rs`, `spine-worktree/src/lib.rs`, `spine-worktree/src/stash.rs` — not regressions.
- spine-web (Node 26): `node --test src/lib/spine-sync/` runs TypeScript tests natively (type stripping; `npm run test:sync`); `npx.cmd tsc --noEmit` + `npm.cmd run build` for type/build gates. spine-web `node_modules` was missing at session start and was restored with `npm.cmd ci`.

## Recent Iteration History (see `.agent/AUTONOMOUS_ENGINEERING_LOG.md` for all 217)
- **211** (`ef37a4a`): content-addressed HTTPS sync **client engine** (`apps/spine-cli/src/ops_sync.rs`) — sync stream codec v1, `SyncClient` (`/spine-sync/*`), pull/push flows with `spine_net` negotiation + `objects/check` dedup, in-process test reference forge (HTTP keep-alive)
- **212** (`spine-web` `3eeeb77`, `Spine` `87f7683`): content-addressed HTTPS sync **server** (`spine-web/src/lib/spine-sync/*` + `/spine-sync/*` routes; `hash-wasm` blake3; `node --test` tests) + opt-in live-forge E2E test in Rust; E2E-verified incl. 12 MiB blob roundtrip
- **213** (`spine-web` `dd3b9f8`): push→web-view **projection bridge** (`flattenCommitTree`, single-transaction db projection with real commit OIDs) + push closure validation + protected-branch enforcement
- **214** (`e61dbbc`): `nerve push` native wiring — protocol probe/auto-detection, `--native-sync`, FF + CAS (`--force-with-lease`) ref updates, JSON fallback
- **215** (`33d0318`): `nerve pull` native wiring — closure fetch + FF checkout (`execute_switch`), diverged branches defer to `nerve merge <remote-tip>` on fetched objects
- **216** (`1b379bc`): `nerve clone` native wiring (history-preserving clone) + fix pre-existing JSON-clone relative-destination bug (`commit_worktree_snapshot` canonicalization)
- **217** (`spine-web` `452878d`): **SQLite transactional persistence** for spine-web via built-in `node:sqlite` (document-in-SQLite behind unchanged `readDb`/`writeDb`/`updateDb`; `BEGIN IMMEDIATE` + explicit version counter + reentrancy guard; one-time `db.json`→`spine.db` migration with backup). Fresh-install live smoke test was interrupted by the session stop (path is unit-covered).

## Remaining Backlog (from log)
- **P1:** True content-addressed HTTPS sync — **COMPLETE** (client 211, server 212, bridge 213, CLI wiring 214–216; all E2E/live-verified). Non-blocking follow-ups: reverse bridge (web edits → synthesized objects); JSON-clone test infrastructure; optional auto-merge on diverged native pull.
- **P1:** `spine-web` transactional DB — **first slice done (217): SQLite document store + migration**. Remaining: live-verify the fresh-install (no db.json) path; relational normalization if needed; cross-repo content-addressed blob dedup (needs GC/reference-tracking design); multi-process concurrency load test.

## Key Conventions
- Every iteration: focused fix commit, then a docs commit recording the iteration in `.agent/AUTONOMOUS_ENGINEERING_LOG.md` before `## 4. Remaining Backlog (For Future Iterations)`.
- All commits are local only — never push, never rewrite history, never deploy.
- Git identity: `Neutron-0 <neutron275u@gmail.com>`.
- Deserializers must reject trailing bytes, duplicates, and unsafe names; serializers must use checked (non-truncating) casts.
- Worktree/stash paths must use `symlink_metadata` and mode-aware helpers (`read_worktree_blob`, `write_checked_out_file`, `disk_mode_matches`, `effective_stage_mode`).

## Stop Condition
Session ends on explicit `STOP AUTONOMOUS ENGINEERING`. This session was closed by user request after iteration 209.
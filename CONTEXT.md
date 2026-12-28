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
- MSVC `link.exe` is unavailable; use the GNU toolchain with GCC linker.
- `cargo test --workspace` passes 78 test suites, 0 failures on this environment.
- `cargo fmt --check` has pre-existing unformatted files in `apps/spine-cli/src/lib.rs`, `spine-worktree/src/lib.rs`, `spine-worktree/src/stash.rs` — not regressions.

## Recent Iteration History (see `.agent/AUTONOMOUS_ENGINEERING_LOG.md` for all 209)
- **204** (`3ad8a69`): linked worktree pointer/branch/removal hardening (`spine-worktree/src/multi.rs`)
- **205** (`c6ccb32`): preserve file modes & symlinks across checkout/status (`spine-worktree/src/lib.rs`)
- **206** (`1ff06b0`): reject trailing bytes & malformed tree entries on decode (`spine-format/src/lib.rs`)
- **207** (`473b32c`): preserve modes & symlinks through stash (`spine-worktree/src/stash.rs`)
- **208** (`ff1a117`): harden pack & pack-index parsing (`spine-object-store/src/pack.rs`, `pack_index.rs`)
- **209** (`f33aad2`): fsck hardening — index/pack errors, symlink ref validation, tree entry type checks, merge-state base validation, journal after-state tips, pack catalog cross-validation (`spine-integrity/src/lib.rs`, `apps/spine-cli/src/lib.rs`)

## Remaining Backlog (from log)
- **P1:** True content-addressed HTTPS sync (`/spine-sync/{refs,fetch,objects/check,push}`) for `nerve` `clone`/`pull`/`push` (>500 files, >10MB, binary blobs, fast-forward/3-way merge on `pull`).
- **P1:** `spine-web` transactional DB (`better-sqlite3`/Postgres) & content-addressed blob deduplication.

## Key Conventions
- Every iteration: focused fix commit, then a docs commit recording the iteration in `.agent/AUTONOMOUS_ENGINEERING_LOG.md` before `## 4. Remaining Backlog (For Future Iterations)`.
- All commits are local only — never push, never rewrite history, never deploy.
- Git identity: `Neutron-0 <neutron275u@gmail.com>`.
- Deserializers must reject trailing bytes, duplicates, and unsafe names; serializers must use checked (non-truncating) casts.
- Worktree/stash paths must use `symlink_metadata` and mode-aware helpers (`read_worktree_blob`, `write_checked_out_file`, `disk_mode_matches`, `effective_stage_mode`).

## Stop Condition
Session ends on explicit `STOP AUTONOMOUS ENGINEERING`. This session was closed by user request after iteration 209.
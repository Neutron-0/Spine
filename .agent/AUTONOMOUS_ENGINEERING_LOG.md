# Autonomous Engineering Log — Spine & Spine-Web

## 1. Project Understanding
- **Workspace 1 (`D:\Vault\Spine`):** Rust-native Git alternative (`git-alternative/`) with content-addressed object store (`spine-object-store`), linear-space diff (`spine-diff`), history/blame/bisect (`spine-history`), worktree/stash (`spine-worktree`), 3-way merge (`spine-merge`), QUIC/TCP+TLS pack protocol (`spine-net`), and the `nerve` / `spine` CLI (`apps/spine-cli`).
- **Workspace 2 (`D:\Vault\spine-web`):** Next.js 16 distributed Git forge UI + REST API (`/api/v1/*`) backing repositories, branches, issues, PRs, notifications, tokens, and `nerve` CLI HTTPS sync.

## 2. Baseline (2026-12-25)
- `D:\Vault\spine-web`: `npx tsc --noEmit` — PASS (0 errors).
- `D:\Vault\Spine\git-alternative`: `cargo test --workspace` — 2 failures in `apps/spine-cli/tests/merge_test.rs` (`test_conflict_resolution_with_legitimate_conflict_marker_content`, `test_conflicted_merge_abort_and_continue`), both asserting `ok == true` on conflicted merge while `Commands::Merge` exits `1`.

## 3. Completed Iterations

### Iteration 1 — P0 Broken Core Workflows
- **Commits:** `Spine` (`3f64aa3`), `spine-web` (`2d7c1f1`)
- Fixed `merge_test.rs` conflict exit-code assertions (`!ok`), detached `HEAD` merge ref updates (`--continue`, fast-forward, 3-way merge), and `merge --abort` cleanup of `theirs`-added files (`apps/spine-cli/src/lib.rs`, `tests/merge_test.rs`).
- Fixed `capability` route 403 for `"read"` operations (`spine-web/.../capability/route.ts`), implemented `nerve fetch` over HTTPS (`cmd_forge_fetch`), stripped `.git` in `parse_forge_remote`, used actual `defaultBranch` in `cmd_repo_clone`, and checked branch-creation HTTP status in `cmd_forge_push`.
- Fixed `spine-web` branch switching when `defaultBranch !== "main"`, branch creation prefix blocking, `isStarred` desync on direct repo navigation, comment/commit-message length caps, and Markdown link/image/formatting rendering (`repo-view.tsx`, `issues/[id]`, `pulls/[id]`, `files`).
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 2 — CLI Ergonomics, Worktrees, & Binary/Path Safety
- **Commit:** `Spine` (`e51cc7e`)
- Added `nerve log [rev] --oneline`, `is_binary` check on 2-revision `nerve diff <rev_a> <rev_b>`, `--stat` support on unstaged `nerve diff` (`unstaged_modified` + `unstaged_deleted`), and `BlameError::BinaryFile` guard in `compute_blame` (`crates/spine-history/src/blame.rs`).
- Added recursive `collect_ref_oids_recursive` for slash-named branches/tags in `Commands::Fetch` and `Commands::Gc`, switched `Log`/`Show`/`Branch` to `get_repo_context()`, added Windows case-insensitive `strip_worktree_prefix` in `Add`/`Reset`/`Restore`, and cleared `unused_mut` warnings.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 3 — `spine-web` PR Diff Accuracy, DB Persistence Errors, & Contribution Graph
- **Commit:** `spine-web` (`e96da42`)
- Fixed `attachPullDiffFiles` (`src/lib/server-db.ts`) to diff `srcTouchedPaths` (aligned with `pulls/[id]/merge`) so advancing `main` no longer causes false deletions/reverse-diffs in PRs.
- Added `throwOnError` to `writeDb` and enabled it in `updateDb` so disk persistence failures surface instead of returning silent HTTP 200.
- Updated `toRepoSummaryItem` to include up to 100 lightweight commit headers (`{ id, author_name, message, relative_date, full_date }`) so `ContributionGraph` renders accurate 52-week commit counts.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 4 — CLI `switch`, `stash_apply` Safety, & `rebase --skip`
- **Commit:** `Spine` (`bb582de`)
- Added `nerve switch -c <name> [start_point]`, `--detach`, unborn `HEAD` branch creation, and linked-worktree `get_repo_context()` in `Commands::Switch` (`apps/spine-cli/src/lib.rs`).
- Added dirty-worktree & untracked collision preflight checks to `stash_apply` (`crates/spine-worktree/src/stash.rs`).
- Fixed `cmd_rebase --skip` (`apps/spine-cli/src/ops_history.rs`) to pass `write_index_to_tree` as `current_tree_id` to `execute_switch` so files added by a skipped commit are cleaned up.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 5 — `spine-web` URL Deep-Linking & File Upload
- **Commit:** `spine-web` (local commit)
- Added `?path=...&file=...` URL state initialization and `history.replaceState` synchronization in `repo-view.tsx`.
- Added in-UI `"Upload"` button in `repo-view.tsx` with 2 MB limit validation and pre-filled commit modal.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

## 4. Remaining Backlog (For Future Iterations)
- **P1:** True content-addressed HTTPS sync (`/spine-sync/{refs,fetch,objects/check,push}`) for `nerve` `clone`/`pull`/`push` (>500 files, >10MB, binary blobs, fast-forward/3-way merge on `pull`).
- **P1:** `nerve branch <name>` / `-d` / `-a` / `-m` flags and `stash apply`/`pop` 3-way merge.
- **P2:** File rename/move & ownership transfer in `repo-view.tsx`, and transactional DB (`better-sqlite3`/Postgres) + content-addressed blob deduplication in `spine-web`.

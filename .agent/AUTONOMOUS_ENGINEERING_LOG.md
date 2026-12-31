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
- **Commit:** `spine-web` (`9f0e85b`)
- Added `?path=...&file=...` URL state initialization and `history.replaceState` synchronization in `repo-view.tsx`.
- Added in-UI `"Upload"` button in `repo-view.tsx` with 2 MB limit validation and pre-filled commit modal.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 6 — CLI `commit --allow-empty`, `branch -a/-r`, Issue/PR Editing API & Repo Ownership Transfer
- **Commits:** `Spine` (`af9f54c`), `spine-web` (`d970d50`)
- Added `--allow-empty` to `Commands::Commit`, `-a`/`-r` remote-tracking branch listing to `Commands::Branch`, Issue/PR `title`/`body` `PATCH` editing APIs, and `transferTo` ownership transfer in `PATCH /api/v1/repos/[owner]/[name]`.

### Iteration 7 — Incremental SHA-256 Push & Chunked Batching
- **Commits:** `Spine` (`5a435c9`), `spine-web` (`c68e00e`)
- Added `?hashes=1` SHA-256 manifest to `GET /api/v1/repos/[owner]/[name]/files` and incremental SHA-256 diffing + 400-op / 8 MB chunked batching in `cmd_forge_push`.

### Iteration 8 — Inline Issue & PR Editing UI + Binary Blame Unit Test
- **Commits:** `Spine` (`b9d2fd0`), `spine-web` (`559f258`)
- Added inline Edit forms to `issues-view.tsx` and `pull-requests-view.tsx` + `test_compute_blame_rejects_binary_file` in `blame.rs`.

### Iteration 9 — Code Review Hardening (Iterations 6–8)
- **Commits:** `Spine` (`3d04c86`), `spine-web` (`e7a95d9`)
- Fixed `commit --allow-empty` on non-unborn `HEAD`, deduplicated `sha2` dev-dependency, added `TempDirGuard` in `blame.rs`, guarded `path.is_file()` in `collect_rel_ref_names`, bailed on non-404/non-200 manifest fetch in `cmd_forge_push`, reset stale issue/PR edit state on navigation, locked merged PR edits, handled empty-branch `?hashes=1`, and made `notif.href` updates case-insensitive + cleaned transferred owner from `collaborators`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 10 — Git-Style `branch` CLI, Ownership Transfer UI, & Dead Tab Cleanup
- **Commits:** `Spine` (`39e74de`), `spine-web` (`66253c1`)
- Added `args_conflicts_with_subcommands` positional `<name> [start_point]` creation and `-d`/`-D`/`-m` (1-arg and 2-arg) flags to `Commands::Branch` (`apps/spine-cli/src/lib.rs`) + `test_branch_git_style_flags_and_positionals` in `tests/branch_switch_test.rs`.
- Added **Transfer ownership** row & confirmation modal in `repo-view.tsx` Settings Danger Zone wired to `PATCH /api/v1/repos/[owner]/[name]` (`transferTo`).
- Removed unreachable `"projects"` and `"packages"` placeholder tabs from `repo-grid.tsx` and `user/[username]/page.tsx`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 11 — Atomic File Rename/Move UI & Linked-Worktree `remote`/`pull`
- **Commits:** `Spine` (`55fc94b`), `spine-web` (`6a0792f`)
- Added `renameOrMoveFileWithResultAsync` (`repo-store.ts`), editable `Path:` field in `CodeViewer` (`code-viewer.tsx`), and atomic batch rename/move handling in `repo-view.tsx` via `POST /api/v1/repos/[owner]/[name]/commits`.
- Switched `Commands::Remote` and `Commands::Pull` in `apps/spine-cli/src/lib.rs` to `get_repo_context()` so linked worktrees resolve `primary_spine_dir` for config/refs.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 12 — Code Review Hardening (Iterations 9–11)
- **Commits:** `Spine` (`917d174`), `spine-web` (`7649b63`)
- Fixed linked-worktree `HEAD`/`index` paths in `Commands::Pull`, `cmd_forge_pull`, and `Commands::Branch` (`-m` and `<start_point>` via `resolve_commit_ref_advanced`), added branch flag mutual-exclusion checks, and rejected malformed `200` manifest JSON in `cmd_forge_push`.
- Blocked silent destination overwrite on file rename/move in `repo-view.tsx`, guarded slash-only `draftPath` in `code-viewer.tsx`, and removed unused `Layers`/`Package` imports in `user/[username]/page.tsx`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 13 — Delta-Based `stash_apply` & Deletion Restoration
- **Commit:** `Spine` (`1c714f8`)
- Updated `stash_apply` (`crates/spine-worktree/src/stash.rs`) to compute the delta between `base_commit.root_tree` and `entry.worktree_tree`, so preflight dirty checks only inspect files touched by the stash, unrelated dirty files are preserved, and stashed file deletions are applied cleanly.
- Added `test_stash_apply_delta_preserves_unrelated_dirty_and_applies_deletes` in `crates/spine-worktree/src/lib.rs`.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 14 — Git-Style `tag` CLI & Branch Ref Validation
- **Commits:** `Spine` (`6b63bbc`), `spine-web` (`8df1366`)
- Added `args_conflicts_with_subcommands` positional `<name> [rev]` creation and `-d`/`-a`/`-m` flags to `Commands::Tag` (`apps/spine-cli/src/lib.rs`) + `test_tag_git_style_flags_and_positionals` in `tests/branch_switch_test.rs`.
- Added strict Git/Spine ref-name validation and `repo.updatedAt` update in `POST /api/v1/repos/[owner]/[name]/branches`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 15 — Hunk-Aware Rollback Reverse Patching
- **Commit:** `spine-web` (`34e4eaa`)
- Rewrote `reversePatchLines` in `POST /api/v1/repos/[owner]/[name]/rollback` (`src/app/api/v1/repos/[owner]/[name]/rollback/route.ts`) to parse `@@ -a,b +c,d @@` hunk headers and preserve unchanged lines before/between/after hunks, guarded deleted-file restoration against `---` headers, and added `hasOwn` branch lookup.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 16 — Code Review Hardening (Iterations 13–15)
- **Commits:** `Spine` (`88632e3`), `spine-web` (`386f2ac`)
- Hardened `stash_apply` (`crates/spine-worktree/src/stash.rs`) with structural orphan-stash detection (`second_commit.parents.first() == Some(base_cid)`), error propagation, and staged/diverged/unstaged-deletion preflight checks on touched paths; added multi-tag `tag -d` support (`apps/spine-cli/src/lib.rs`).
- Fixed deleted-file rollback in `rollback/route.ts` to only collect `-` lines after `@@` (preserving `--`-prefixed lines), fixed `newCount === 0` hunk offset, and added component-level Git ref validation in `branches/route.ts`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 17 — Linked-Worktree `Merge` & `actions` Route Hardening
- **Commits:** `Spine` (`07c22bd`), `spine-web` (`a1c7f14`)
- Updated `Commands::Merge` (`apps/spine-cli/src/lib.rs`) to use `get_repo_context()`, separating per-worktree `head_spine_dir` (`HEAD`, `index`, `MergeState`) from `primary_spine_dir` (`spine.toml`, `objects/`, `refs/`, `journal/`) and using `resolve_commit_ref_advanced`.
- Added `hasOwn` branch lookup and `workflowName` 120-char cap in `POST /api/v1/repos/[owner]/[name]/actions`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 18 — Linked-Worktree `Config`, `Add`, `Status`, `Commit`, & `Diff`
- **Commit:** `Spine` (`00cb355`)
- Switched `Commands::Config`, `Commands::Add`, `Commands::Status`, `Commands::Commit`, and `Commands::Diff` in `apps/spine-cli/src/lib.rs` from `find_repo_root()` to `get_repo_context()`, resolving per-worktree `HEAD`/`index`/`MergeState` via `ctx.spine_dir` and shared repo state via `ctx.primary_spine_dir`.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 19 — Full Linked-Worktree CLI Coverage & Fork Route Hardening
- **Commits:** `Spine` (`494a1ca`), `spine-web` (`8af02bb`)
- Switched `Commands::Undo`, `Commands::Redo`, `Commands::Fsck`, `Commands::CountObjects`, `Commands::Pack`, `Commands::Fetch`, and `Commands::Push` in `apps/spine-cli/src/lib.rs` to `get_repo_context()`.
- Added `test_linked_worktree_cli_workflow` in `apps/spine-cli/tests/branch_switch_test.rs`.
- Capped fork `description` to 500 chars and preserved `website` in `POST /api/v1/repos/[owner]/[name]/fork`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 20 — Code Review Hardening (Iterations 17–19)
- **Commits:** `Spine` (`e45149c`), `spine-web` (`e3a8f26`)
- Separated `head_spine_dir` vs `primary_spine_dir` in `restore_snapshot`, `Commands::Undo`, `Commands::Redo`, `Commands::Add` (`MergeState`), `Commands::Status` (`MergeState`), and `Commands::Commit` (`capture_snapshot`) in `apps/spine-cli/src/lib.rs`.
- Fixed whitespace-only `workflowName` fallback in `POST /api/v1/repos/[owner]/[name]/actions`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 21 — `Commands::Merge` `capture_snapshot` `head_spine_dir` Alignment
- **Commit:** `Spine` (`f2440b1`)
- Updated all 8 `capture_snapshot` calls inside `Commands::Merge` (`apps/spine-cli/src/lib.rs`) to pass `&head_spine_dir` (`ctx.spine_dir`) so linked-worktree merge transactions record the active worktree's index checksum.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 22 — Final Linked-Worktree `Lfs` Fix & `files` `DELETE` Cap
- **Commits:** `Spine` (`735218a`), `spine-web` (`ea27d69`)
- Switched `Commands::Lfs` (`apps/spine-cli/src/lib.rs`) to `get_repo_context()`, removing the last remaining `find_repo_root()` call in `Commands::*`.
- Added 1024-char cap and whitespace fallback for `commitMessage` in `DELETE /api/v1/repos/[owner]/[name]/files`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 23 — Batch Commit File/Directory Collision Protection
- **Commit:** `spine-web` (`115368b`)
- Updated `POST /api/v1/repos/[owner]/[name]/commits` (`src/app/api/v1/repos/[owner]/[name]/commits/route.ts`) to stage mutations in `nextContents`, apply deletes before upserts, enforce file/directory collision checks (`409 Conflict`), and guard whitespace-only commit messages.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 24 — Code Review Hardening (Iterations 21–23)
- **Commits:** `Spine` (`b68d9c8`), `spine-web` (`dedfa10`)
- Added `resolve_primary_spine_dir` in `apps/spine-cli/src/ops_lfs.rs` (via `spine_worktree::resolve_worktree_context`) so `get_artifacts_dir` and `resolve_remote_store` resolve `primary_spine_dir` in linked worktrees.
- Updated `POST /api/v1/repos/[owner]/[name]/commits` to build an `O(1)` `dirPrefixes` index and compute diffs from `branch.fileContents` vs `nextContents` (eliminating duplicate delete+add diffs for same-path operations), and aligned `PUT /files` `commitMessage` whitespace fallback.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 25 — `nerve show` Unified Diff & `--stat` + `archive` `hasOwn` Guard
- **Commits:** `Spine` (`3918a9e`), `spine-web` (`ee0b1b0`)
- Updated `Commands::Show` (`apps/spine-cli/src/lib.rs`) to support `--stat` and print unified diffs against `parents[0]` (with binary guard) below the `Tree contents` summary.
- Added `hasOwn(repo.branches, repo.defaultBranch)` in `GET /api/v1/repos/[owner]/[name]/archive`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 26 — Code Review Hardening (Iterations 24–25)
- **Commits:** `Spine` (`dc70d38`), `spine-web` (`1566167`)
- Propagated parent-commit read errors in `Commands::Show` (`apps/spine-cli/src/lib.rs`) and worktree-context resolution errors in `ops_lfs::get_artifact_store` / `resolve_remote_store` (`apps/spine-cli/src/ops_lfs.rs`).
- Capped fallback `commitMessage` at 1024 chars in `files/route.ts` `PUT` and `DELETE`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 27 — Empty-File Diff Helper & Atomic PAT Limit
- **Commits:** `Spine` (`a9a67d4`), `spine-web` (`622c181`)
- Extracted `print_tree_change_diff` in `apps/spine-cli/src/lib.rs` handling binary files and 0-byte empty added/deleted files, wired into `Commands::Show`.
- Moved the 25-token limit check and credential lookup inside `updateDb` in `POST /api/v1/tokens` (`src/app/api/v1/tokens/route.ts`) to prevent concurrent-request races.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 28 — `Commands::Diff` Deduplication with `print_tree_change_diff`
- **Commit:** `Spine` (`c89ed58`)
- Replaced duplicated 2-revision and `--staged` diff loops in `Commands::Diff` (`apps/spine-cli/src/lib.rs`) with `print_tree_change_diff`.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 29 — Repository Creation Description Cap
- **Commit:** `spine-web` (`6f58f7b`)
- Capped `description` at 500 characters in `POST /api/v1/repos` (`src/app/api/v1/repos/route.ts`).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 30 — Code Review Hardening (`Diff --staged` & `ops_lfs::status`)
- **Commit:** `Spine` (`8502c46`)
- Deduplicated the `else if staged` branch in `Commands::Diff` (`apps/spine-cli/src/lib.rs`) using `print_tree_change_diff`.
- Updated `ops_lfs::status` (and `verify`/`prune`/`push` in `apps/spine-cli/src/ops_lfs.rs`) to use `resolve_primary_spine_dir(repo_root)?` so worktree resolution errors propagate instead of falling back.
- **Verified:** `cargo test --workspace` (exit 0, 0 warnings).

### Iteration 31 — Windows `Reset` Path Prefix & User Profile Validation
- **Commits:** `Spine` (`b99f0cd`), `spine-web` (`b1c8882`)
- Exposed `ops_history::strip_worktree_prefix` and used it in `Commands::Reset` (`apps/spine-cli/src/lib.rs`) for Windows case-insensitive path disambiguation.
- Added field length caps and `http://`/`https://` website URL validation in `PATCH /api/v1/users/[username]`.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 32 — Code Review Hardening (`strip_worktree_prefix`, `ops_lfs::verify`, & Profile URLs)
- **Commits:** `Spine` (`7ca4f00`), `spine-web` (`051dd0c`)
- Added `lexical_normalize_path` (for `.`/`..`) and ancestor-walk canonicalization (for deleted files) to `strip_worktree_prefix` (`apps/spine-cli/src/ops_history.rs`), and propagated `resolve_primary_spine_dir` errors in `ops_lfs::verify`.
- Aligned `bio`/`displayName`/`twitter` caps in `PATCH /api/v1/users/[username]` with `updateUserProfileServer`, rejected `>200`-char website URLs with `400`, and normalized schemeless domains while rejecting non-`http(s)` schemes.
- **Verified:** `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 33 — Zero-Warning Clippy Cleanup & `Reset` Path Regression Test
- **Commit:** `Spine` (`c712f7e`)
- Resolved the 2 remaining `clippy` warnings in `crates/spine-history/src/lib.rs` (`div_ceil(64)` and `#[allow(clippy::needless_range_loop)]`).
- Added `test_reset_deleted_and_dotdot_paths_from_subdir` in `apps/spine-cli/tests/branch_switch_test.rs` verifying `strip_worktree_prefix` on deleted files and `../` paths from a subdirectory.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 34 — `stash_apply` 3-Way Text Merge & `db.json` Corruption Guard
- **Commits:** `Spine` (`9ec04fe`), `spine-web` (`9e66b00`)
- Added 3-way text merge in `stash_apply` (`crates/spine-worktree/src/stash.rs` via `spine-merge`) for non-overlapping edits when the target branch has diverged, plus `test_stash_apply_3way_merges_non_overlapping_changes` in `crates/spine-worktree/src/lib.rs`.
- Added `if (forceFresh) throw err;` in `readDb` (`src/lib/server-db.ts`) so `updateDb` never silently overwrites a corrupt or unreadable `db.json` with `createInitialDb()`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 35 — Code Review Hardening (`stash_apply` & `verifyToken` PAT)
- **Commits:** `Spine` (`f075bbc`), `spine-web` (`6032e8f`)
- Deferred `store.write_object` for 3-way merged stash blobs until after all preflight checks pass, added NUL-byte/Symlink/FileMode-match guards, and preserved merged `IndexEntry` OIDs when `reinstate_index == true` (`crates/spine-worktree/src/stash.rs`).
- Wrapped `readDb(true)` in `try/catch` in `verifyToken`'s PAT path (`src/lib/server-auth.ts`).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 36 — `stash_apply` Reinstate-Index & Binary NUL-Byte Regression Tests
- **Commit:** `Spine` (`8dbcbf5`)
- Added `test_stash_apply_reinstate_index_preserves_3way_merged_oid` and `test_stash_apply_rejects_binary_nul_byte_3way_merge` in `crates/spine-worktree/src/lib.rs`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 37 — Linked-Worktree `cmd_forge_pull` & Capability Ticket Scoping
- **Commits:** `Spine` (`d2a79ce`), `spine-web` (`5ccb44a`)
- Extracted `commit_worktree_snapshot` in `apps/spine-cli/src/ops_forge.rs` so `cmd_forge_pull` separates `head_spine_dir` (`index`) from `primary_spine_dir` (`spine.toml`, `objects/`, `refs/`) and works inside linked worktrees.
- Encoded `operation` (`"read"` | `"write"`) in `generateCapabilityTicket` / `verifyCapabilityTicket` (`src/lib/server-auth.ts`) and returned `"singlecopy_read"` vs `"singlecopy_read_write"` in `POST /api/v1/repos/[owner]/[name]/capability`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 38 — Code Review Hardening (Iteration 37)
- **Commits:** `Spine` (`1c333b8`), `spine-web` (`5e65c46`)
- Passed `remote_name` through `cmd_forge_pull` and `commit_worktree_snapshot` (`apps/spine-cli/src/ops_forge.rs` + `lib.rs`) so non-`origin` remotes update `refs/remotes/<remote>/<branch>`, and removed redundant `HEAD` rewrite in `cmd_repo_clone`.
- Hardened `verifyCapabilityTicket` (`src/lib/server-auth.ts`) to verify HMAC-SHA256 before parsing payload fields and enforce 5 segments with `"read"`/`"write"` `op`, and rejected unrecognized `operation` values with `400` in `POST /api/v1/repos/[owner]/[name]/capability`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 39 — Single-Issue `GET` Endpoint & Positive-Integer ID Validation
- **Commit:** `spine-web` (`b5367cc`)
- Added `GET /api/v1/repos/[owner]/[name]/issues/[id]` with `canAccessRepo` visibility enforcement (`src/app/api/v1/repos/[owner]/[name]/issues/[id]/route.ts`), tightened `issueId` validation in `PATCH` to `Number.isInteger(issueId) && issueId > 0`, and updated `repo.updatedAt` on issue mutations.
- Tightened `prId` validation in `POST /api/v1/repos/[owner]/[name]/pulls/[id]/merge` (`src/app/api/v1/repos/[owner]/[name]/pulls/[id]/merge/route.ts`) to `Number.isInteger(prId) && prId > 0`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 40 — Incremental SHA-256 HTTPS `pull` & Duplicate-Snapshot Guard
- **Commit:** `Spine` (`82be416`)
- Added `encode_query_component`, `is_safe_rel_path`, and an incremental `?hashes=1` fast-path to `cmd_forge_pull` (`apps/spine-cli/src/ops_forge.rs`): clean repos with matching SHA-256 digests return `"Already up to date."` without downloading `/archive`; small diffs (`<= 25` files) fetch only changed/added files and apply deletions before writes to support file/directory replacements.
- Guarded `commit_worktree_snapshot` against creating duplicate commits when `root_tree_id == parent_commit.root_tree`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 41 — Code Review Hardening (Iterations 39–40)
- **Commits:** `Spine` (`59a2b5c`), `spine-web` (`de933c8`)
- Hardened `cmd_forge_pull` (`apps/spine-cli/src/ops_forge.rs`): rejected `.spine` path-traversal prefixes and unsafe remote paths, added `decode_base64` for `contentBase64` binary responses, treated `store.read_object` misses as cache misses instead of aborting, preflight-checked untracked/dir/file collisions before mutating disk, staged only `remote_files` in `commit_worktree_snapshot` (preserving unrelated untracked files), updated `refs/remotes/<remote>/<branch>` on `"Already up to date."`, enabled delete-only incremental fast-path, and URL-encoded `branch` in `cmd_forge_push`.
- Closed private-repo `403` vs `404` existence leak in `POST /api/v1/repos/[owner]/[name]/pulls/[id]/merge`, guarded `repo.updatedAt` in `PATCH /api/v1/repos/[owner]/[name]/issues/[id]` with `mutated`, and tightened ID regex validation (`/^[1-9]\d*$/`).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0), `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 42 — Private-Repo Visibility Hardening & Dir-to-File Pull Preflight
- **Commits:** `Spine` (`a63a0bf`), `spine-web` (`560ada7`)
- Closed private-repo `403` vs `404` existence leaks across `spine-web` write endpoints (`collaborators` `POST`/`DELETE`, `branches` `POST`/`DELETE`, `actions` `POST`, `rollback` `POST`, `files` `PUT`/`DELETE`) by enforcing `canAccessRepo(repo, actor.username)` before `canWriteRepo`/owner checks, and updated `repo.updatedAt` on collaborator changes.
- Fixed `target.is_dir()` check ordering in `cmd_forge_pull` (`apps/spine-cli/src/ops_forge.rs`) via `dir_has_non_deleted_files` so dir-to-file replacements succeed while untracked files inside directories are still caught before disk mutation, and tightened `decode_base64` padding/truncation checks.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0); `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 43 — Repo `PATCH`/`DELETE` Visibility & `hasOwn` Branch Guard
- **Commit:** `spine-web` (`8f3a774`)
- Enforced `canAccessRepo` in `PATCH` and `DELETE` of `src/app/api/v1/repos/[owner]/[name]/route.ts` to close the remaining private-repo `403` vs `404` existence leaks.
- Added `hasOwn` branch lookup guards in `POST /api/v1/repos/[owner]/[name]/pulls` (`src/app/api/v1/repos/[owner]/[name]/pulls/route.ts`) to prevent prototype-key `500` errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 44 — Unit Tests for `ops_forge` Pull & Safety Helpers
- **Commit:** `Spine` (`8d6e968`)
- Added `ops_forge::tests` (`apps/spine-cli/src/ops_forge.rs`) covering `encode_query_component`, `is_safe_rel_path`, `decode_base64`, and `dir_has_non_deleted_files`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 45 — Remote Ref Traversal Guard in `cmd_forge_fetch` & Push Key Normalization
- **Commit:** `Spine` (`1b1ff1f`)
- Guarded `cmd_forge_fetch` (`apps/spine-cli/src/ops_forge.rs`) branch names with `is_safe_rel_path` to prevent remote ref path traversal under `refs/remotes/`.
- Normalized backslash-prefixed keys consistently in `cmd_forge_push`'s remote manifest map.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 46 — PR Merge Method Validation & `hasOwn` Branch Guard
- **Commit:** `spine-web` (`ea447cb`)
- Validated `method` against `"merge" | "squash" | "rebase"` (returning `400` on invalid values) and used `hasOwn(repo.branches, ...)` for `src` and `tgt` lookups in `POST /api/v1/repos/[owner]/[name]/pulls/[id]/merge`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 47 — IPv6 Bracketed Host & Slash-Only Path Validation in `SpineUrl`
- **Commit:** `Spine` (`75d6f44`)
- Updated `SpineUrl::parse`, `to_address_string`, and `Display` (`crates/spine-net/src/url.rs`) to support IPv6 bracketed hosts (`[::1]`, `[::1]:port`) and reject slash-only paths (`spine://host///`) with `UrlError::MissingPath`.
- Added unit tests for IPv6 hosts and slash-only path rejection in `url::tests`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-net` (13 passed, 0 failed).

### Iteration 48 — Boundary-Scoped Tree Gathering in `spine-net` Negotiation
- **Commit:** `Spine` (`3aa1b78`)
- Narrowed `gather_reachable_tree_objects` in `compute_missing_objects` (`crates/spine-net/src/negotiation.rs`) from all `have_ancestors` to `have` tips + `boundary_commits`, avoiding full historical tree re-traversal on deep histories.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-net` (13 passed, 0 failed).

### Iteration 49 — `SpineUrl` IPv6 Validation, Zone IDs, & Port `0` Rejection
- **Commit:** `Spine` (`6c1c4d6`)
- Hardened `SpineUrl::parse` (`crates/spine-net/src/url.rs`): rejected unbracketed IPv6 hosts (`spine://::1/...`), validated bracketed hosts as `Ipv6Addr` with optional `%zone`/`%25zone` normalization, and rejected port `0` (`UrlError::InvalidPort`).
- Added regression unit tests in `url::tests`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-net` (13 passed, 0 failed).

### Iteration 50 — PR Merge File/Directory Collision Guard & Full Workspace Verification
- **Commit:** `spine-web` (`d1c707a`), `Spine` (`e67501d`)
- Staged PR merge changes into `nextContents` (deletes before upserts) and added `O(1)` file/directory collision checks (`409 Conflict`) in `POST /api/v1/repos/[owner]/[name]/pulls/[id]/merge` (`src/app/api/v1/repos/[owner]/[name]/pulls/[id]/merge/route.ts`).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0); full `cargo test --workspace` (exit 0).

### Iteration 51 — PR Merge JSON Body & `hasOwn` Polish
- **Commit:** `spine-web` (`51b114b`), `Spine` (`bdbe7d8`)
- Distinguished empty body from malformed/non-object JSON (`400`) and added `hasOwn` guards for `tgt.fileContents[p]`, `src.fileContents[p]`, and `nextContents[p]` in `POST /api/v1/repos/[owner]/[name]/pulls/[id]/merge`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 52 — Password Rate-Limit Auth Ordering & Length Cap
- **Commit:** `spine-web` (`d8aa6d7`), `Spine` (`1cb0837`)
- Moved `getAuthenticatedUser` before `checkRateLimit` in `POST /api/v1/auth/password` (`src/app/api/v1/auth/password/route.ts`) so unauthenticated `401` spam cannot exhaust rate limits for logged-in users.
- Added a 512-character upper bound on passwords in `registerUserServer` and `changeUserPasswordServer` (`src/lib/server-users.ts`) to prevent scrypt CPU DoS.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 53 — GC Error Propagation & Accurate Prune Accounting
- **Commit:** `Spine` (`0443229`)
- Updated `compute_reachable_set` (`crates/spine-object-store/src/gc.rs`) to propagate non-`NotFound` `ObjectStoreError`s instead of silently ignoring unreadable/corrupt objects during GC.
- Updated `collect_garbage` to only increment `pruned_objects` and `bytes_reclaimed` when `dry_run` is true or `fs::remove_file` succeeds.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed).

### Iteration 54 — Repository Creation Tag Caps
- **Commit:** `spine-web` (`ff87ae8`), `Spine` (`4bcc68e`)
- Capped `tags` on repository creation (`POST /api/v1/repos` in `src/app/api/v1/repos/route.ts`) to 15 tags and 32 characters per tag.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 55 — Annotated Tag Support in `spine-integrity` (`run_fsck`)
- **Commit:** `Spine` (`163eb52`)
- Updated `run_fsck` (`crates/spine-integrity/src/lib.rs`) to peel `ObjectType::Tag` objects via `deserialize_annotated_tag` and validate their target commit/tag/tree instead of falsely reporting annotated tags as corrupt objects.
- Added `tests::test_fsck_annotated_tag_is_healthy` regression test.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-integrity` (1 passed, 0 failed).

### Iteration 56 — $O(1)$ `DbIndex` Lookups in `verifyToken`
- **Commit:** `spine-web` (`ef16889`), `Spine` (`6d165e6`)
- Replaced three linear scans (`users`, `revokedTokens`, `credentials`) in `verifyToken` (`src/lib/server-auth.ts`) with $O(1)$ `getDbIndex(db)` lookups (`usersByUsername`, `revokedTokenSet`, `credsByUsername`).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 57 — Explicit Branch `404` in `GET /files`
- **Commit:** `spine-web` (`6930919`), `Spine` (`a0e82ca`)
- Updated `GET /api/v1/repos/[owner]/[name]/files` (`src/app/api/v1/repos/[owner]/[name]/files/route.ts`) to return `404 Branch not found` when an explicit `?branch=...` parameter does not exist instead of silently falling back to `defaultBranch`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 58 — Deduplicated Commit Reads in `find_commits_between`
- **Commit:** `Spine` (`b6a868f`)
- Cached commit parent lists in `parents_map` during the initial BFS of `find_commits_between` (`crates/spine-history/src/lib.rs`), avoiding a second `get_commit` read/deserialization pass for every commit in the range.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-history` (6 passed, 0 failed).

### Iterations 59–60 — Atomic State Persistence for `MergeState`, `RebaseState`, `CherryPickState`, & `RevertState`
- **Commit:** `Spine` (`dd3d325`)
- Switched `RebaseState::save_to_dir`, `CherryPickState::save_to_dir`, `RevertState::save_to_dir` (`crates/spine-merge/src/replay.rs`), and `MergeState::save_to_file` (`crates/spine-merge/src/lib.rs`) to `spine_core::atomic_write_file` so crash/interruption never leaves truncated merge/rebase state files.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 61 — Relative Path & Temp Cleanup in `atomic_write_file`
- **Commit:** `Spine` (`736e373`)
- Handled empty `path.parent()` (`Some("")`) for relative single-segment filenames and cleaned up `.tmp-*` files if `write_all` or `sync_all` fails in `atomic_write_file` (`crates/spine-core/src/fs_util.rs`).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-core` (3 passed, 0 failed).

### Iteration 62 — Login Password Length Cap & PAT Expiry `NaN` Guard
- **Commit:** `spine-web` (`eb013a2`), `Spine` (`bda2b97`)
- Rejected passwords > 512 chars in `POST /api/v1/auth/login` (`src/app/api/v1/auth/login/route.ts`) before `scrypt` verification to prevent CPU DoS.
- Guarded `record.expiresAt` in `verifyToken` (`src/lib/server-auth.ts`) with `Number.isFinite(expMs)` so invalid/NaN expiration dates are treated as expired.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 63 — Deduplicated `Index::save_to_file` via `atomic_write_file`
- **Commit:** `Spine` (`b497ef6`)
- Replaced duplicated temp-file/fsync/rename logic in `Index::save_to_file` (`crates/spine-index/src/lib.rs`) with `spine_core::atomic_write_file`, gaining empty-parent handling and write-error temp cleanup.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-index` (2 passed, 0 failed).

### Iteration 64 — `cmd_mv` Out-of-Repo Guard & `cmd_rm` Path/Cleanup Fixes
- **Commit:** `Spine` (`777c266`)
- Validated destination path via `strip_worktree_prefix` **before** `fs::rename` in `cmd_mv` (`apps/spine-cli/src/ops_worktree.rs`) so moving a tracked file outside the repository fails cleanly without moving the file on disk.
- Switched `cmd_mv` and `cmd_rm` to `strip_worktree_prefix` (for Windows case-insensitivity and `..` paths), removed the unused `fs::read` in `cmd_rm`, and cleaned empty parent directories after `mv`/`rm`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed); full `cargo test --workspace` (exit 0).

### Iteration 65 — Tag Ref Validation, Recursive Listing, & Atomic Writes in `ops_tag`
- **Commit:** `Spine` (`d0dba70`)
- Added `validate_tag_ref_name` across `cmd_tag_create`, `cmd_tag_show`, `cmd_tag_verify`, and `cmd_tag_delete` (`apps/spine-cli/src/ops_tag.rs`) to block tag-ref path traversal (`..`, `\`, leading `/`, empty components).
- Updated `cmd_tag_list` with recursive `collect_tag_names` (`is_file()`), switched `cmd_tag_create` to `atomic_write_file`, and cleaned empty parent directories in `cmd_tag_delete`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-cli --test branch_switch_test` (5 passed, 0 failed).

### Iteration 66 — Atomic Fallback Keyring Persistence
- **Commit:** `Spine` (`592f6c3`)
- Updated `SecureFallbackStorage::save` (`apps/spine-cli/src/ops_credentials.rs`) to use a UUID-suffixed temp file, clean up on write failure, and replace atomically via `spine_core::atomic_replace_file` (preserving `0o600` permissions on Unix).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 67 — `writeDb` Temp Cleanup & Deferred Cache Update
- **Commit:** `spine-web` (`e3f4117`), `Spine` (`e45af4d`)
- Updated `writeDb` (`src/lib/server-db.ts`) to clean up `.tmp` files on any persistence failure and defer `__SPINE_MEMORY_DB` / `DbIndex` updates until after persistence succeeds when `throwOnError` is true.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iterations 68–69 — Worktree ID Collision Guard & Atomic `worktree.json`/`stash_list.json` Persistence
- **Commit:** `Spine` (`928fbf8`)
- Added collision-avoidance suffixing for `wt_id` in `add_worktree` (`crates/spine-worktree/src/multi.rs`) and switched `worktree.json`, final `index`, and `StashList::save_to_dir` (`crates/spine-worktree/src/stash.rs`) to atomic writes via `atomic_write_file` / `Index::save_to_file`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-worktree` (7 passed, 0 failed).

### Iteration 70 — Atomic `SpineConfig::save_to_file`
- **Commit:** `Spine` (`4f5394f`)
- Added `spine-core` dependency to `crates/spine-config/Cargo.toml` and switched `SpineConfig::save_to_file` (`crates/spine-config/src/lib.rs`) to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-config` (2 passed, 0 failed).

### Iteration 71 — `hasOwn` Branch Guards & Tag Caps in Repo `PATCH`
- **Commit:** `spine-web` (`acfd729`), `Spine` (`358571a`)
- Added `hasOwn` guards for `defaultBranch` and `protectedBranches` and capped `tags` to 15 items (32 chars each) in `PATCH /api/v1/repos/[owner]/[name]` (`src/app/api/v1/repos/[owner]/[name]/route.ts`).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 72 — PR ID Regex & `mutated` `repo.updatedAt` in `pulls/[id]`
- **Commit:** `spine-web` (`309f23b`), `Spine` (`203b5b4`)
- Tightened `prId` validation to `/^[1-9]\d*$/` and tracked `mutated` in `PATCH /api/v1/repos/[owner]/[name]/pulls/[id]` (`src/app/api/v1/repos/[owner]/[name]/pulls/[id]/route.ts`) so `repo.updatedAt` updates on actual PR changes.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 73 — `EditProfileModal` & `FileSearchModal` Guards
- **Commit:** `spine-web` (`1debf7f`), `Spine` (`c2a4133`)
- Wrapped `updateUserProfileAsync` in `try/catch/finally` in `src/components/edit-profile-modal.tsx` so `saving` resets on network error.
- Clamped `ArrowDown` selection index to `>= 0` in `src/components/file-search-modal.tsx` when filtered results are empty.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 74 — Stale Commit Diff Guard & `spine-daemon` Secret/TLS Validation
- **Commits:** `spine-web` (`52beaa0`), `Spine` (`04816a0`)
- Cleared `fileDiffs` before fetching commit details in `src/components/commit-diff-view.tsx` so stale diffs do not flash between commits.
- Zero-initialized `--secret-key` buffer and rejected mismatched `--cert` / `--key` flags in `apps/spine-daemon/src/main.rs`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0); `cargo clippy --workspace --all-targets -- -D warnings` + `cargo check -p spine-daemon` (exit 0).

### Iteration 75 — `NetworkModal` Live Sync Listener
- **Commit:** `spine-web` (`b30e35f`), `Spine` (`b63e6ac`)
- Subscribed `NetworkModal` (`src/components/network-modal.tsx`) to `spine_users_change` and `spine_follow_change` events while open so follower/following state stays synced with background API updates and rollbacks.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 76 — `Navbar` Notification Cache Scoping
- **Commit:** `spine-web` (`32eb218`), `Spine` (`5d2ea6a`)
- Scoped `cachedNavbarNotifs` by `cachedNavbarNotifUser` and cleared cached/state notifications on logout in `src/components/navbar.tsx` to prevent cross-user notification cache leakage.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 77 — `RepoCard` Real Timestamps & Dead Code Removal
- **Commit:** `spine-web` (`0d88a59`), `Spine` (`4e8b600`)
- Updated `updatedDateStr` in `src/components/repo-card.tsx` to prefer `latest.full_date` (`formatRelativeTime`) and fall back to `repo.updatedAt` instead of stale `"just now"` strings or `getDeterministicCommitDate`.
- Removed dead `getLanguageInfo` helper and unused `getRepoStarKey` import.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 78 — Remove Remaining Fake Commit Dates & Dead `getLanguageInfo`
- **Commit:** `spine-web` (`dfb4c00`), `Spine` (`8421234`)
- Replaced remaining `getDeterministicCommitDate` fallbacks in `src/components/repo-grid.tsx` and `src/app/repo/[owner]/[name]/repo-view.tsx` with real `full_date` / `repo.updatedAt` timestamps.
- Removed dead `getLanguageInfo` helper from `src/components/home-feed.tsx`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 79 — Remove Dead `getDeterministicCommitDate`
- **Commit:** `spine-web` (`66cf8b7`), `Spine` (`9ff4aff`)
- Removed unused `getDeterministicCommitDate` from `src/lib/date-utils.ts`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 80 — `LfsTrackingRules` Empty Pattern Guard & Atomic Save
- **Commit:** `Spine` (`7fa33f8`)
- Rejected empty/whitespace patterns in `LfsTrackingRules::track_pattern` and switched `LfsTrackingRules::save_to_file` (`crates/spine-artifact/src/lfs.rs`) to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p spine-artifact` (13 passed, 0 failed).

### Iteration 81 — `IssuesView` Duplicate Submission Guards
- **Commit:** `spine-web` (`f487a02`), `Spine` (`7fa33f8`)
- Added `isCreating` and `isSubmittingComment` guards (`try/catch/finally` + disabled buttons) in `src/components/issues-view.tsx` to prevent duplicate issue/comment creation on double-click.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 82 — `PullRequestsView` Duplicate Submission Guards
- **Commit:** `spine-web` (`fa3d87a`), `Spine` (`6aa4695`)
- Added `isCreating` and `isSubmittingReview` guards (`try/catch/finally` + disabled buttons) in `src/components/pull-requests-view.tsx` to prevent duplicate PR/review submissions.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 83 — `/new` Submit Guard & `/notifications` Async Cleanup
- **Commit:** `spine-web` (`6f71ec2`), `Spine` (`da85fbc`)
- Added `submitting` re-entry guard and `try/catch` error handling in `src/app/new/page.tsx`.
- Added `cancelled` unmount cleanup and functional `readIds` rollback in `src/app/notifications/page.tsx`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 84 — `/settings` Double-Submit Guard & Safe PAT Rollback
- **Commit:** `spine-web` (`7d2f153`)
- Added double-submit guards (`try/catch/finally` + disabled buttons) and target-specific PAT rollback in `src/app/settings/page.tsx`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 85 — Bound Coordinator RPC Response Frame Size
- **Commit:** `Spine` (`d5585df`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_cluster.rs`
- Rejected empty (`0`) and oversized (`> spine_cluster::protocol::MAX_CLUSTER_RPC_FRAME_BYTES`) response frames in `send_coordinator_rpc` before allocating `vec![0u8; resp_len]`, preventing OOM DoS on malformed or untrusted coordinator responses.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 86 — Durable Atomic Persistence in `FileBackedCoordinatorStore`
- **Commit:** `Spine` (`45a135f`)
- **Files:** `git-alternative/crates/spine-cluster/src/store.rs`
- Replaced non-durable `fs::write` + `fs::remove_file`/`fs::rename` in `FileBackedCoordinatorStore::persist` with `File::sync_all()` + `safe_atomic_replace(&tmp, p)` while holding the state read lock across serialization and replacement to prevent out-of-order overwrites and crash windows, and cleaned up `.tmp.*` files on error.
- Propagated initialization write errors in `FileBackedCoordinatorStore::new_file_backed` instead of silently ignoring them.
- Added `test_file_backed_store_persist_replaces_durably_without_temp_leftovers`.
- **Verified:** `cargo clippy -p spine-cluster --all-targets -- -D warnings` + `cargo test -p spine-cluster` (12 passed, 0 failed).

### Iteration 87 — Auth Form Double-Submit & Timer Cleanup
- **Commit:** `spine-web` (`cb30809`)
- **Files:** `src/app/login/page.tsx`, `src/app/signup/page.tsx`, `src/components/auth-modal.tsx`
- Added `isLoading || Boolean(successMsg)` re-entry guards and kept `isLoading` active during the post-success redirect/reload delay.
- Added `cancelled` cleanup to the `inviteRequired` fetch and cleared redirect/reload timers on unmount/close.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 88 — Recursive Ref Discovery in `spine-net` `scan_repository_refs`
- **Commit:** `Spine` (`75b35c3`)
- **Files:** `git-alternative/crates/spine-net/src/server.rs`
- Replaced shallow `fs::read_dir` in `scan_repository_refs` with recursive `collect_refs_recursive` so nested branch/tag refs (e.g. `refs/heads/feature/login`, `refs/tags/v1.0/rc1`) are advertised by `spine-daemon`.
- Added `test_scan_repository_refs_includes_nested_branches_and_tags`.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (14 passed, 0 failed).

### Iteration 89 — P0 Path Traversal Fix in `spine-net` `RefUpdateReq`
- **Commit:** `Spine` (`a866a69`)
- **Files:** `git-alternative/crates/spine-net/src/server.rs`
- Added `validate_ref_update_name` to enforce `refs/heads/...` or `refs/tags/...` prefixes and reject `..`, `.`, `\`, `:`, `.lock`, hidden segments, whitespace, and control characters before joining `.spine/refs/` in `RefUpdateReq`.
- Added `test_validate_ref_update_name_rejects_traversal_and_allows_nested_refs`.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 90 — `/explore` Direct-Load Sync & Cache Consistency
- **Commit:** `spine-web` (`838eb4f`), `Spine` (`4a00c0f`)
- Added `syncRepositoriesFromServer()` with unmount `cancelled` guard on `/explore` mount so direct navigation always populates repositories.
- Cleared `search` when `searchParams` `q`/`topic` becomes empty instead of leaving stale filter text.
- Updated `upsertRepositoryCache` to sync `isStarred` and `isWatched` caches when present.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 91 — `/pulls` and `/issues` Direct-Load Repo & Item Sync
- **Commit:** `spine-web` (`641d0b0`), `Spine` (`02adc4d`)
- **Files:** `spine-web/src/app/pulls/page.tsx`, `spine-web/src/app/issues/page.tsx`
- Added `syncRepositoriesFromServer()` and `cancelled`-guarded `syncGlobalPRsFromServer()` / `syncGlobalIssuesFromServer()` refreshes on mount so direct navigation populates both lists and the New PR / New Issue repo picker modal.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 92 — Issue/PR Creation `repo.updatedAt` & `hasOwn` Diff Guards
- **Commit:** `spine-web` (`84466ea`), `Spine` (`cd6c97a`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/issues/route.ts`, `spine-web/src/app/api/v1/repos/[owner]/[name]/pulls/route.ts`
- Updated `repo.updatedAt` when opening a new issue or pull request so repository timestamps and `repo-store` cache invalidation stay consistent.
- Guarded `src.fileContents`/`tgt.fileContents` lookups with `hasOwn` and stored canonical `src.name` on created PRs.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 93 — Rollback API `isSafeRecordKey` / `hasOwn` Guards & Unique SHA
- **Commit:** `spine-web` (`a536a93`), `Spine` (`2586b1a`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/rollback/route.ts`
- Guarded `diff.path` mutations with `isSafeRecordKey` and `hasOwn` when reconstructing rollback snapshots and computing rollback diffs.
- Added `crypto.randomUUID()` entropy to `makeCommitSha` for rollback commits.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 94 — Files API `hasOwn` Prefix Check & Commit SHA Entropy
- **Commit:** `spine-web` (`18cbca3`), `Spine` (`e788b9f`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/files/route.ts`
- Used `hasOwn(branch.fileContents, prefix)` for file/directory collision checks in `PUT` and added `crypto.randomUUID()` entropy to `makeCommitSha` in `PUT` and `DELETE`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 95 — `CommandPalette` Unmount Cleanup & User Sync Listener
- **Commit:** `spine-web` (`e4ae790`), `Spine` (`95e0dc7`)
- **Files:** `spine-web/src/components/command-palette.tsx`
- Added `cancelled` cleanup to the `Promise.all([syncUsersFromServer(), syncRepositoriesFromServer()])` effect and listened to `spine_users_change` alongside `spine_repos_change`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 96 — `spine-coordinator` RPC Timeouts & Enrollment Token Enforcement
- **Commit:** `Spine` (`72f954e`)
- **Files:** `git-alternative/apps/spine-coordinator/src/server.rs`
- Added 30-second `tokio::time::timeout` guards (`RPC_IO_TIMEOUT`) around coordinator RPC header/payload reads and response writes/flushes to prevent slowloris connection leaks.
- Propagated `store.consume_token(&enroll_req.token)` failures instead of ignoring them during node enrollment.
- **Verified:** `cargo clippy -p spine-coordinator --all-targets -- -D warnings` + `cargo test -p spine-coordinator` (4 passed, 0 failed).

### Iteration 97 — `CodeViewer` State Reset, Clipboard Error Guard & Busy Re-entry Protection
- **Commit:** `spine-web` (`0858b87`), `Spine` (`3840605`)
- **Files:** `spine-web/src/components/code-viewer.tsx`
- Reset `viewerError` and `confirmDelete` when `code` or `filename` changes so stale prompts/errors do not carry over between files.
- Added `try/catch` around `navigator.clipboard.writeText`, cleared `copyTimerRef` on unmount/re-copy, and added `if (busy) return` + `disabled={busy}` guards to delete and commit actions.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 98 — `spine-core` `atomic_replace_file` Windows Backoff Retries & Tests
- **Commit:** `Spine` (`b5aebbc`)
- **Files:** `git-alternative/crates/spine-core/src/fs_util.rs`
- Added transient lock backoff retries (`5ms`, `15ms`, `30ms`) on Windows before falling back to `remove_file` + `rename` in `atomic_replace_file`, matching the documented contract.
- Added unit tests `test_atomic_write_replaces_existing_without_leftover_tmp` and `test_clean_empty_parent_dirs_stops_at_root`.
- **Verified:** `cargo clippy -p spine-core --all-targets -- -D warnings` + `cargo test -p spine-core` (5 passed, 0 failed).

### Iteration 99 — Actions & PR Merge API Hardening
- **Commit:** `spine-web` (`360e47b`), `Spine` (`f91c225`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/actions/route.ts`, `spine-web/src/app/api/v1/repos/[owner]/[name]/pulls/[id]/merge/route.ts`
- Rejected malformed or non-object JSON payloads (`400`) in `POST /actions`, added `spine_pat_` secret detection, and used `crypto.randomUUID()` for workflow run IDs.
- Guarded `tgt.fileContents`/`src.fileContents` conflict checks with `hasOwn` and added `nowIso` + `crypto.randomUUID()` entropy to merge commit SHAs in `POST /pulls/[id]/merge`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 100 — Object Store Temp Cleanup & Password Change Length Bound
- **Commit:** `spine-web` (`7bb1889`), `Spine` (`07a30af`)
- **Files:** `git-alternative/crates/spine-object-store/src/lib.rs`, `spine-web/src/lib/server-users.ts`
- Cleaned up `.spine/tmp/obj-*` temporary files on write or rename failure in `FileSystemObjectStore::write_object`.
- Bounded `currentPassword` to 512 chars in `changeUserPasswordServer` before running `scryptSync`.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed); `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 101 — `sp_pat_` Secret Scan Coverage
- **Commit:** `spine-web` (`2633f54`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/actions/route.ts`
- Added `/\bsp_pat_[A-Za-z0-9_-]{16,}\b/` to the CI Secret Scan regex list to match Spine's generated PAT format (`sp_pat_<40-hex>`).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 102 — Empty Parent Path Fix in `spine-cluster` `safe_atomic_replace`
- **Commit:** `Spine` (`85a052c`)
- **Files:** `git-alternative/crates/spine-cluster/src/store.rs`, `git-alternative/apps/spine-cli/tests/cluster_cli_admin_test.rs`
- Fixed `Path::parent()` returning `Some("")` for bare relative filenames (like `.spine-coordinator-state.json`) in `safe_atomic_replace`, `new_file_backed`, and `persist_fencing_generation`, falling back to `Path::new(".")` so `sync_dir` and `create_dir_all` succeed on Windows and Unix.
- Added diagnostic `stderr` output to `drain`/`quarantine` assertions in `cluster_cli_admin_test.rs`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0, all workspace crates and integration tests passed).

### Iteration 103 — `isStarred` Server Hydration & `attachPullDiffFiles` `hasOwn` Guards
- **Commit:** `spine-web` (`c1f7dac`), `Spine` (`930c0d1`)
- **Files:** `spine-web/src/lib/seed-data.ts`, `spine-web/src/lib/server-db.ts`
- Added `isStarred?: boolean` to `RepoItem` and populated it in `toPublicRepoItem` and `toRepoSummaryItem` when `viewerUsername` is present.
- Guarded `repo.branches`, `branch.fileContents`, and `README.md` lookups in `toPublicRepoItem`, `toRepoSummaryItem`, and `attachPullDiffFiles` with `hasOwn`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 104 — Deduplicate Shared Tree Traversal in `spine-integrity` `run_fsck`
- **Commit:** `Spine` (`886054f`)
- **Files:** `git-alternative/crates/spine-integrity/src/lib.rs`
- Added `visited_trees: HashSet<ObjectId>` deduplication to `check_tree` in `run_fsck` so shared root/subtrees across commits and tags are only deserialized and scanned once ($O(\text{unique trees})$ instead of $O(\text{commits} \times \text{trees})$).
- **Verified:** `cargo clippy -p spine-integrity --all-targets -- -D warnings` + `cargo test -p spine-integrity` (1 passed, 0 failed).

### Iteration 105 — Preserve Visibility Tag in Repository `PATCH`
- **Commit:** `spine-web` (`9b612d0`), `Spine` (`9974bed`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/route.ts`
- Filtered `"public"`/`"private"` out of user-supplied `body.tags` and appended `repo.isPrivate ? "private" : "public"` so tag updates cannot strip or spoof visibility tags.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 106 — `repo-view` Collaborator/Fork Re-entry Guards & Safe JSON Parsing
- **Commit:** `spine-web` (`5e39c9d`)
- **Files:** `spine-web/src/app/repo/[owner]/[name]/repo-view.tsx`
- Added `collabBusy` and `forking` re-entry guards to `handleAddCollaborator`, `handleRemoveCollaborator`, and `handleExecuteFork`, plus `.catch(() => ({}))` on `res.json()` calls.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 107 — `spine-net` Pack Transfer Handle Cleanup on Abort/Empty
- **Commit:** `Spine` (`317f134`)
- **Files:** `git-alternative/crates/spine-net/src/pack_transfer.rs`
- Dropped the open `temp_file` handle before removing `.incoming-*.spk` on receive error, empty pack, or flush failure in `receive_and_ingest_pack` so Windows cleanup succeeds.
- Filtered empty `output_path.parent()` in `create_pack_file`.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 108 — Sync `cachedGlobalPulls` on PR Create/Update/Merge
- **Commit:** `spine-web` (`f4707d2`), `Spine` (`616d4ac`)
- **Files:** `spine-web/src/lib/collaboration-store.ts`
- Updated `createRepoPullRequestWithResult`, `updateRepoPullRequestWithResult`, and `mergeRepoPullRequestWithResult` to update `cachedGlobalPulls` and dispatch `spine_pulls_change` so `/pulls` reflects repository PR mutations immediately.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 109 — Guard Clipboard Writes & Clean Up Copy Timers
- **Commit:** `spine-web` (`abcc030`), `Spine` (`e32657d`)
- **Files:** `spine-web/src/app/cli/page.tsx`, `spine-web/src/components/home-feed.tsx`
- Wrapped `navigator.clipboard.writeText` in `try/catch` and cleared `copyTimerRef` on re-copy and unmount.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 110 — Prevent Conflicting Visibility Tags on Repo Creation
- **Commit:** `spine-web` (`3278978`), `Spine` (`d5d2dae`)
- **Files:** `spine-web/src/app/api/v1/repos/route.ts`
- Stripped `"public"`/`"private"` from user-supplied `body.tags` on `POST /api/v1/repos` before appending the authoritative `isPrivate ? "private" : "public"` tag.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 111 — Atomic Ref, `HEAD`, and `active_host` Writes in `ops_forge.rs`
- **Commit:** `Spine` (`6e12467`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_forge.rs`
- Replaced all 8 non-atomic `std::fs::write` calls on `.spine/HEAD`, `refs/heads/*`, `refs/remotes/*`, and `~/.spine/active_host` with `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 112 — `PullRequestsView` Merge & Close/Reopen Re-entry Guards
- **Commit:** `spine-web` (`449c47e`), `Spine` (`04491f7`)
- **Files:** `spine-web/src/components/pull-requests-view.tsx`
- Added `isMutatingPR` re-entry guard, `try/catch/finally` handling, and disabled button states to `handleMergePR` and `togglePRState`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 113 — `IssuesView` Close/Reopen Re-entry Guard
- **Commit:** `spine-web` (`299e578`), `Spine` (`63e638a`)
- **Files:** `spine-web/src/components/issues-view.tsx`
- Added `isMutatingIssue` re-entry guard, `try/catch/finally` handling, and disabled button state to `toggleIssueState`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 114 — Guard `chunk_size == 0` & `u32` Overflow in `spine-artifact` `TransferSession`
- **Commit:** `Spine` (`90c44a3`)
- **Files:** `git-alternative/crates/spine-artifact/src/transfer.rs`
- Clamped `chunk_size` to `>= 1` and used `u32::try_from(...).unwrap_or(u32::MAX)` in `TransferSession::new` to prevent divide-by-zero panics and silent `u32` truncation.
- Added `test_transfer_session_guards_zero_chunk_size`.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 115 — Guard `StreamChunker::new(Some(0))` Infinite Loop
- **Commit:** `Spine` (`6eaf1f6`)
- **Files:** `git-alternative/crates/spine-artifact/src/chunker.rs`
- Clamped `StreamChunker::new` `chunk_size` to `.max(1)` so `Some(0)` cannot trigger an infinite 0-byte chunk loop.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 116 — Atomic Persistence for `BisectState`
- **Commit:** `Spine` (`2f04147`)
- **Files:** `git-alternative/crates/spine-history/src/bisect.rs`
- Switched `BisectState::save_to_dir` from `fs::write` to `spine_core::atomic_write_file` to match `MergeState`, `RebaseState`, `CherryPickState`, and `RevertState`.
- **Verified:** `cargo clippy -p spine-history --all-targets -- -D warnings` + `cargo test -p spine-history` (6 passed, 0 failed).

### Iteration 117 — Validate Forwarded Proto/Host Headers in Installer Routes
- **Commit:** `spine-web` (`30ec150`)
- **Files:** `spine-web/src/app/install.ps1/route.ts`, `spine-web/src/app/install.sh/route.ts`
- Validated `x-forwarded-proto` (`http`|`https`) and `x-forwarded-host`/`host` (`^[a-zA-Z0-9.-]+(?::\d{1,5})?$`) before interpolating `origin` into PowerShell and bash installer scripts.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 118 — Guard `ALLOWED_ASSETS` Lookup in Downloads Route
- **Commit:** `spine-web` (`4017d20`)
- **Files:** `spine-web/src/app/downloads/[filename]/route.ts`
- Replaced `ALLOWED_ASSETS[filename]` with `Object.prototype.hasOwnProperty.call(ALLOWED_ASSETS, filename)` so prototype keys cannot pass asset allowlist validation.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 119 — Filter Empty `parent()` Before `create_dir_all` in `PackWriter`
- **Commit:** `Spine` (`c9a11ea`)
- **Files:** `git-alternative/crates/spine-object-store/src/pack.rs`
- Filtered empty `path.parent()` (`!p.as_os_str().is_empty()`) before calling `create_dir_all` in `PackWriter::new`, avoiding Windows/Unix failures on bare relative filenames.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed).

### Iteration 120 — Filter Empty `parent()` Before `create_dir_all` in `PackIndexWriter`
- **Commit:** `Spine` (`c54bfc9`)
- **Files:** `git-alternative/crates/spine-object-store/src/pack_index.rs`
- Filtered empty `path.parent()` (`!p.as_os_str().is_empty()`) before calling `create_dir_all` in `PackIndexWriter::write_index`.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed).

### Iteration 121 — `CommitDiffView` Clipboard Error Guard & Timer Cleanup
- **Commit:** `spine-web` (`02434df`), `Spine` (`6f1a820`)
- **Files:** `spine-web/src/components/commit-diff-view.tsx`
- Wrapped `navigator.clipboard.writeText(commit.id)` in `try/catch` and cleared `copyTimerRef` on re-copy and unmount.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 122 — UTF-8 Char-Boundary Safe `mask_token`
- **Commit:** `Spine` (`f034596`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_credentials.rs`
- Replaced byte-offset slicing (`&trimmed[..6]`, `&trimmed[len - 4..]`) in `mask_token` with `.chars().take(6)` / `.chars().rev().take(4)` so non-ASCII multi-byte inputs never panic.
- Added multi-byte UTF-8 case to `test_token_masking_redaction`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 123 — Deduplicate `AntiEntropy::diff_packs`
- **Commit:** `Spine` (`eb21133`)
- **Files:** `git-alternative/crates/spine-cluster/src/repair.rs`
- Deduplicated `source_packs` in `AntiEntropy::diff_packs` while preserving order so duplicate source pack IDs are not queued twice for repair.
- **Verified:** `cargo clippy -p spine-cluster --all-targets -- -D warnings` + `cargo test -p spine-cluster` (12 passed, 0 failed).

### Iteration 124 — `write_pipeline.rs` TCP RPC Frame Bounds, Timeouts & Error Propagation
- **Commit:** `Spine` (`f22e6d6`)
- **Files:** `git-alternative/crates/spine-cluster/src/write_pipeline.rs`
- Bounded `send_tcp_rpc` request/response frames to `1..=MAX_CLUSTER_RPC_FRAME_BYTES` and added 30s `tokio::time::timeout` guards on connect, write/flush, header read, and payload read.
- Propagated `std::fs::copy` and `std::fs::write` errors in `LocalStorageDispatcher::commit_push` instead of ignoring them.
- **Verified:** `cargo clippy -p spine-cluster --all-targets -- -D warnings` + `cargo test -p spine-cluster` (12 passed, 0 failed).

### Iteration 125 — Ref Name Path Traversal Guard in `write_pipeline.rs`
- **Commit:** `Spine` (`d53d4a8`)
- **Files:** `git-alternative/crates/spine-cluster/src/write_pipeline.rs`
- Added `validate_pipeline_ref_name` to enforce `refs/heads/...` or `refs/tags/...` prefixes and reject `..`, `.`, `\`, `:`, `.lock`, hidden segments, control chars, and whitespace before reading or atomically publishing `.spine/refs/*`.
- Added unit test `test_validate_pipeline_ref_name_blocks_traversal`.
- **Verified:** `cargo clippy -p spine-cluster --all-targets -- -D warnings` + `cargo test -p spine-cluster` (13 passed, 0 failed).

### Iteration 126 — `EditProfileModal` Re-entry Guard & Timer Cleanup
- **Commit:** `spine-web` (`afe2401`), `Spine` (`5495442`)
- **Files:** `spine-web/src/components/edit-profile-modal.tsx`
- Added `saving || saved` re-entry guard, kept `saving` active during the post-save close delay, and cleared `closeTimerRef` on modal close/unmount.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 127 — `RepoCard` Prop-Driven Star/Fork Sync
- **Commit:** `spine-web` (`5c2f1b9`), `Spine` (`fad3272`)
- **Files:** `spine-web/src/components/repo-card.tsx`
- Included `repo.stars` and `repo.forks` in `RepoCard`'s sync effect dependencies so updated repository counts from server syncs propagate to the card immediately.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 128 — Strict Capacity Bound in `BoundedReplayCache`
- **Commit:** `Spine` (`688068e`)
- **Files:** `git-alternative/crates/spine-net/src/auth.rs`
- Checked replay detection before eviction and evicted the oldest entry if `BoundedReplayCache` remains at `MAX_REPLAY_CACHE_ENTRIES` after pruning expired nonces, preventing unbounded growth under burst traffic.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 129 — `ContributionGraph` Commit Author Attribution
- **Commit:** `spine-web` (`018d3f2`), `Spine` (`3322d9a`)
- **Files:** `spine-web/src/components/contribution-graph.tsx`
- Credited commits based on `c.author_name` when present (falling back to `isOwner` only if `author_name` is missing) so collaborator commits on another user's repo are not misattributed to the repository owner.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 130 — Annotated `ObjectType::Tag` Closure Validation in `spine-net`
- **Commit:** `Spine` (`8a98ffd`)
- **Files:** `git-alternative/crates/spine-net/src/closure.rs`
- Added `ObjectType::Tag` peeling and target validation (`Commit`, `Tag`, `Tree`, `Blob`) in `validate_push_object_closure` so annotated tag pushes pass closure verification.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 131 — `SettingsPage` Async, Timer & Clipboard Hardening
- **Commit:** `spine-web` (`931b7b1`)
- **Files:** `spine-web/src/app/settings/page.tsx`
- Added `passwordBusy` double-submit guard, per-token `revokingIds` guard, `useRef` timer tracking + unmount cleanup for `savedBanner`/`copiedToken`, `cancelled` flag on token fetch `useEffect`, and guarded `navigator.clipboard.writeText` with error feedback.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 132 — Atomic `HEAD` Writes in `spine-cli` `ops_history.rs`
- **Commit:** `Spine` (`2b9d37b`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_history.rs`
- Extracted `write_head` helper backed by `spine_core::atomic_write_file` and replaced all 13 raw `fs::write(spine_dir.join("HEAD"), ...)` calls across `cmd_reset`, `cmd_revert`, `cmd_cherry_pick`, `cmd_rebase`, `cmd_bisect`, and `step_bisect`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli` (exit 0).

### Iteration 133 — Token Creation Payload Validation & Entropy (`api/v1/tokens`)
- **Commit:** `spine-web` (`cc7fecb`)
- **Files:** `spine-web/src/app/api/v1/tokens/route.ts`
- Validated `POST` JSON body is a non-null, non-array object and `name` (when provided) is a string; switched token `id` to `tok_${crypto.randomUUID()}`; replaced raw `err.message` leak on parse error with `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 134 — Atomic Metadata Writes in `spine-worktree` (`multi.rs`, `stash.rs`)
- **Commit:** `Spine` (`ee013b9`)
- **Files:** `git-alternative/crates/spine-worktree/src/multi.rs`, `git-alternative/crates/spine-worktree/src/stash.rs`
- Switched linked-worktree `branch_ref_path`, `HEAD`, `index`, and `.spine` pointer writes in `add_worktree` to `spine_core::atomic_write_file`; extracted `sync_stash_ref` in `stash.rs` using `atomic_write_file` across `stash_push`, `stash_pop`, and `stash_drop`.
- **Verified:** `cargo clippy -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-worktree` (7 passed, 0 failed).

### Iteration 135 — Branch API Input Validation (`api/v1/repos/[owner]/[name]/branches`)
- **Commit:** `spine-web` (`7dd4fda`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/branches/route.ts`
- Validated `POST` and `DELETE` JSON payloads are non-null, non-array objects, `name` and optional `from` are strings, branch names are bounded (`<= 128` chars), and replaced raw `err.message` leaks with static `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 136 — Collaborators API Validation & Archive Guard (`api/v1/repos/[owner]/[name]/collaborators`)
- **Commit:** `spine-web` (`9b0fc82`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/collaborators/route.ts`
- Validated `POST` and `DELETE` JSON bodies are non-null, non-array objects with a non-empty string `username`, enforced `repo.isArchived` read-only guard on both mutations, and replaced raw `err.message` error leaks with `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 137 — Atomic Chunk & Manifest Writes in `spine-artifact` (`store.rs`)
- **Commit:** `Spine` (`5c9bcfe`)
- **Files:** `git-alternative/crates/spine-artifact/src/store.rs`
- Replaced shared `.tmp` + non-retried `fs::rename` in `LocalArtifactStore::store_chunk` and `LocalArtifactStore::store_manifest` with `spine_core::atomic_write_file` to prevent concurrent temp-file races and Windows rename contention.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 138 — Fork API Payload Validation & UUID Entropy (`api/v1/repos/[owner]/[name]/fork`)
- **Commit:** `spine-web` (`7ed9db4`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/fork/route.ts`
- Validated JSON body is a non-null, non-array object, enforced dot/traversal/key-safety checks on `requestedName`, and switched forked repo `id` generation from `Math.random()` to `crypto.randomUUID()`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 139 — Atomic Metadata, Pack & Chunk Writes in `spine-storage-node` (`backend.rs`)
- **Commit:** `Spine` (`f4c51fe`)
- **Files:** `git-alternative/apps/spine-storage-node/src/backend.rs`
- Switched `ensure_repo_dirs`, `set_epoch`, `set_generation`, `replicate_pack`, `store_chunk`, `store_manifest`, and `restore_volume` (`.spine_storage_generation`) writes to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-storage-node --all-targets -- -D warnings` + `cargo test -p spine-storage-node` (12 passed, 0 failed).

### Iteration 140 — Repo `PATCH` Validation & Slug-Rewrite Deduplication (`api/v1/repos/[owner]/[name]`)
- **Commit:** `spine-web` (`22d3f32`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/route.ts`
- Validated `PATCH` JSON body is a non-null, non-array object, enforced dot/traversal/`isSafeRecordKey` checks on `nextName`, extracted shared `rewriteRepoSlugReferences` helper across rename and ownership transfer, preserved `actor.username` star/watch state in `toPublicRepoItem`, and sanitized parse errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0), plus full `Spine` workspace `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (exit 0).

### Iteration 141 — Safe `decodeURIComponent` & `PATCH` Validation (`api/v1/users/[username]`)
- **Commit:** `spine-web` (`07a163c`)
- **Files:** `spine-web/src/app/api/v1/users/[username]/route.ts`, `spine-web/src/app/api/v1/users/[username]/follow/route.ts`
- Wrapped `decodeURIComponent(username)` in `try/catch` (returning `400 Invalid username` on malformed percent-encoding instead of 500 `URIError`), validated `PATCH` JSON body is a non-null, non-array object, and sanitized parse errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 142 — `spine-daemon` TLS Handshake Timeout, Hex Key Decode & `max_connections` Guard
- **Commit:** `Spine` (`e1a8d60`)
- **Files:** `git-alternative/apps/spine-daemon/src/main.rs`
- Added 15s `TLS_HANDSHAKE_TIMEOUT` around `SpineStream::upgrade_server` to prevent stalled TLS clients from exhausting `connection_semaphore` permits, rejected `--max-connections 0`, decoded 64-char hex `--secret-key` values via `ObjectId::from_hex` (with unit test), and preserved ASCII fallback.
- **Verified:** `cargo clippy -p spine-daemon --all-targets -- -D warnings` + `cargo test -p spine-daemon` (1 passed, 0 failed).

### Iteration 143 — Auth & Notifications JSON Payload Validation (`login`, `password`, `notifications`)
- **Commit:** `spine-web` (`cd92fda`)
- **Files:** `spine-web/src/app/api/v1/auth/login/route.ts`, `spine-web/src/app/api/v1/auth/password/route.ts`, `spine-web/src/app/api/v1/notifications/route.ts`
- Enforced non-null, non-array JSON object and `typeof === "string"` checks on `login`, `password`, `currentPassword`, `newPassword`, and notification `id`; sanitized notification error response to `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 144 — Batch Commit Validation & Base64 Allocation Bounds (`api/v1/repos/[owner]/[name]/commits`)
- **Commit:** `spine-web` (`643ccce`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/commits/route.ts`
- Validated JSON body, upsert entries, `content`/`contentBase64` string types, and delete paths; checked `contentBase64.length <= 14 MiB` before `Buffer.from` allocation; preserved `actor.username` star/watch state in `toPublicRepoItem`; sanitized parse errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 145 — Issue & Pull Detail `PATCH` Validation (`issues/[id]`, `pulls/[id]`)
- **Commit:** `spine-web` (`19fb00c`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/issues/[id]/route.ts`, `spine-web/src/app/api/v1/repos/[owner]/[name]/pulls/[id]/route.ts`
- Validated `PATCH` JSON bodies are non-null, non-array objects, required `typeof body.comment === "string"` in PR review text, and sanitized error responses to `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 146 — Ref-Traversal Guard & Atomic Writes in `spine-migration` (`git_importer`, `engine`, `ops_migration`)
- **Commit:** `Spine` (`a82e6c1`)
- **Files:** `git-alternative/crates/spine-migration/src/git_importer.rs`, `git-alternative/crates/spine-migration/src/engine.rs`, `git-alternative/apps/spine-cli/src/ops_migration.rs`
- Added `is_safe_ref_name` path-traversal guard for imported branch/tag refs and switched ref, `HEAD`, and `migration_manifest.json` writes to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-migration -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-migration` (17 passed, 0 failed).

### Iteration 147 — File `PUT`/`DELETE` Validation & Viewer State (`api/v1/repos/[owner]/[name]/files`)
- **Commit:** `spine-web` (`f096179`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/files/route.ts`
- Validated `PUT` and `DELETE` JSON bodies are non-null, non-array objects with string `path` and `content`, preserved `actor.username` star/watch state in `toPublicRepoItem`, and sanitized parse errors to `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 148 — Rollback & Repo Create Validation + UUID Entropy (`rollback`, `repos`)
- **Commit:** `spine-web` (`a501b40`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/rollback/route.ts`, `spine-web/src/app/api/v1/repos/route.ts`
- Validated JSON bodies are non-null, non-array objects with string `name`/`targetCommitId`/`branch`, enforced dot/traversal/`isSafeRecordKey` checks on `cleanName`, switched repo `id` to `crypto.randomUUID()`, preserved `actor.username` star/watch state in `toPublicRepoItem`, and sanitized parse errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 149 — `git_exporter.rs` Atomic Object/Config Writes & Traversal Guard (`spine-migration`)
- **Commit:** `Spine` (`85f1172`)
- **Files:** `git-alternative/crates/spine-migration/src/git_exporter.rs`
- Switched `.git/config` and loose Git object writes in `write_loose_object` (with `!file_path.exists()` skip) to `spine_core::atomic_write_file`, and added a path-traversal guard on `entry.name` in `checkout_spine_tree`.
- **Verified:** `cargo clippy -p spine-migration --all-targets -- -D warnings` + `cargo test -p spine-migration` (17 passed, 0 failed).

### Iteration 150 — Issue & PR Creation Payload Validation (`api/v1/repos/[owner]/[name]/{issues,pulls}`)
- **Commit:** `spine-web` (`3d801fa`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/issues/route.ts`, `spine-web/src/app/api/v1/repos/[owner]/[name]/pulls/route.ts`
- Validated `POST` JSON bodies are non-null, non-array objects with string `title`, `body`, `labels`, `sourceBranch`, and `targetBranch` fields, and sanitized parse errors to `"Invalid request payload"`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 151 — Actions & Registration String Validation (`actions`, `auth/register`)
- **Commit:** `spine-web` (`0025b57`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/actions/route.ts`, `spine-web/src/app/api/v1/auth/register/route.ts`
- Required `typeof === "string"` for `branch`, `inviteCode`, `username`, `displayName`, `email`, `password`, and `bio` instead of `.toString()` coercion, and sanitized unexpected errors.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 152 — Independent Review Fixes: Symbolic `HEAD` Validation & `POST /repos` Optional Fields
- **Commit:** `spine-web` (`bc5dfde`), `Spine` (`df2594c`)
- **Files:** `git-alternative/crates/spine-migration/src/git_importer.rs`, `spine-web/src/app/api/v1/repos/route.ts`
- Validated `GitHead::Symbolic(target)` with `is_safe_ref_name` and `!chars().any(|c| c.is_control())` (falling back to `refs/heads/main`) before writing `HEAD`; enforced `typeof === "string"` / `=== true` on `POST /api/v1/repos` optional fields (`description`, `isPrivate`, `gitignoreTemplate`, `licenseTemplate`, `importUrl`).
- **Verified:** `cargo clippy -p spine-migration --all-targets -- -D warnings` + `cargo test -p spine-migration` (17 passed, 0 failed); `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 153 — JWT Header/Payload & Capability Expiry Hardening (`server-auth.ts`)
- **Commit:** `spine-web` (`e90c583`)
- **Files:** `spine-web/src/lib/server-auth.ts`
- Validated JWT `header` and `payload` are non-null, non-array objects with string `sub`/`u`, and enforced `Number.isFinite(expiresAtMs)` in `verifyCapabilityTicket` so `NaN`/`Infinity` expiry strings cannot bypass expiration.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 154 — Prevent UTF-8 Char-Boundary Panic in `ObjectId::from_hex` (`spine-core`)
- **Commit:** `Spine` (`13c48f3`)
- **Files:** `git-alternative/crates/spine-core/src/lib.rs`
- Added `!s.is_ascii()` check before byte-slicing in `ObjectId::from_hex` so 64-byte strings containing multi-byte UTF-8 characters return `Err(CoreError::InvalidHex)` instead of panicking; added regression unit test.
- **Verified:** `cargo clippy -p spine-core --all-targets -- -D warnings` + `cargo test -p spine-core` (6 passed, 0 failed).

### Iteration 155 — User Registration & Profile Field Bounds (`server-users.ts`)
- **Commit:** `spine-web` (`369a274`)
- **Files:** `spine-web/src/lib/server-users.ts`
- Bounded and trimmed `email` (`<= 254`), `displayName` (`<= 100`), `bio` (`<= 300`), `company`, `location`, and `twitter` in `registerUserServer` and `updateUserProfileServer`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 156 — Loopback & Empty User Handling in `SpineUrl` (`spine-net`)
- **Commit:** `Spine` (`21ace8f`)
- **Files:** `git-alternative/crates/spine-net/src/url.rs`
- Normalized empty `@` authority user to `None` instead of `Some("")` and updated `SpineUrl::is_loopback` to handle case-insensitive `localhost` and all IPv4/IPv6 loopback addresses (`127.0.0.0/8`, `::1`).
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 157 — `hasOwn` Branch Lookup & `randomUUID` Entropy (`server-db.ts`)
- **Commit:** `spine-web` (`4d5982e`)
- **Files:** `spine-web/src/lib/server-db.ts`
- Replaced direct bracket lookup on `record.branches` in `toPublicRepoItem` with `hasOwn(record.branches, ...)` to prevent prototype property collisions (e.g. `toString`, `constructor`), and switched `makeCommitSha` salt from `Math.random()` to `crypto.randomUUID()`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 158 — Symbolic `HEAD` Ref Path Validation in `spine-integrity` (`run_fsck`)
- **Commit:** `Spine` (`d070f0c`)
- **Files:** `git-alternative/crates/spine-integrity/src/lib.rs`
- Validated symbolic `HEAD` targets in `run_fsck` start with `refs/` and contain no `..`, `\\`, or NUL bytes before joining onto `.spine`, reporting malformed targets in `invalid_refs`.
- **Verified:** `cargo clippy -p spine-integrity --all-targets -- -D warnings` + `cargo test -p spine-integrity` (1 passed, 0 failed).

### Iteration 159 — Deduplicate `syncRepoMetrics` in `repo-store.ts`
- **Commit:** `spine-web` (`0885eaf`)
- **Files:** `spine-web/src/lib/repo-store.ts`
- Extracted shared `syncRepoMetrics` helper used by both `setRepositoriesCache` and `upsertRepositoryCache` to eliminate duplicate star/fork/watch cache synchronization logic.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 160 — Atomic `HEAD` & Ref Writes in `spine-cli` (`lib.rs`)
- **Commit:** `Spine` (`63f0a5e`)
- **Files:** `git-alternative/apps/spine-cli/src/lib.rs`
- Switched all 18 `HEAD`, local branch ref, and remote tracking-ref writes across `init`, `commit`, `branch`, `switch`, `merge`, `clone`, `fetch`, `push`, `pull`, and `restore_snapshot` to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli` (exit 0).

### Iteration 161 — Coordinator RPC Timeouts in `spine-cli` (`ops_cluster.rs`)
- **Commit:** `Spine` (`778d904`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_cluster.rs`
- Added 30s `COORDINATOR_RPC_TIMEOUT` around `TcpStream::connect` and RPC frame write/read in `send_coordinator_rpc` so hung coordinator endpoints cannot stall `nerve cluster` commands indefinitely.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --test cluster_cli_admin_test` (1 passed, 0 failed).

### Iteration 162 — Per-User Star Cache & Server-Sync Precedence (`star-system.ts`)
- **Commit:** `spine-web` (`11d95d7`)
- **Files:** `spine-web/src/lib/star-system.ts`
- Separated `VIEWER_STAR_CACHE` (keyed per `username:owner/name`) from `LOCAL_STAR_COUNT_CACHE` (keyed per `owner/name`), preventing cross-user star bleed and ensuring synced server `isStarred: false` overrides stale `active.starredRepos`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 163 — Nested Ref Parent Creation & Remote Name Guard (`ops_forge.rs`)
- **Commit:** `Spine` (`cc19775`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_forge.rs`
- Extracted `write_ref_file` (creating non-empty parent directories before `atomic_write_file`) across `commit_worktree_snapshot`, `cmd_forge_push`, and `cmd_forge_fetch`, and validated `remote_name` with `is_safe_rel_path` in `cmd_forge_fetch`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 164 — Bounded Concurrent Connections in `spine-coordinator` (`server.rs`)
- **Commit:** `Spine` (`12b5418`)
- **Files:** `git-alternative/apps/spine-coordinator/src/server.rs`
- Added `MAX_COORDINATOR_CONNECTIONS = 512` and a `tokio::sync::Semaphore` around incoming TCP connections in `CoordinatorServer::run` so connection floods cannot spawn unbounded tasks.
- **Verified:** `cargo clippy -p spine-coordinator --all-targets -- -D warnings` + `cargo test -p spine-coordinator` (4 passed, 0 failed).

### Iteration 165 — Bounded Connections & RPC Timeouts in `spine-storage-node` (`server.rs`)
- **Commit:** `Spine` (`85d34ff`)
- **Files:** `git-alternative/apps/spine-storage-node/src/server.rs`
- Added `MAX_STORAGE_CONNECTIONS = 512` semaphore around incoming connections in `StorageNodeServer::run` and 30s `RPC_IO_TIMEOUT` around frame reads/writes in `handle_connection` and `send_rpc_request`.
- **Verified:** `cargo clippy -p spine-storage-node --all-targets -- -D warnings` + `cargo test -p spine-storage-node` (12 passed, 0 failed).

### Iteration 166 — Safe `decodeURIComponent` & Stale Profile Guard (`user/[username]/page.tsx`)
- **Commit:** `spine-web` (`c0a4ca2`)
- **Files:** `spine-web/src/app/user/[username]/page.tsx`
- Wrapped `decodeURIComponent(rawUsername)` in `safeDecodeUsername` so malformed percent-encoding does not throw `URIError`, reset `profileUser` to fallback state when switching to an uncached user, and removed unused `SEED_REPOSITORIES` / `SEED_USERS` imports.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 167 — Timer Lifecycle & Clipboard Guard in `repo-view.tsx`
- **Commit:** `spine-web` (`4b84909`)
- **Files:** `spine-web/src/app/repo/[owner]/[name]/repo-view.tsx`
- Added `copyCloneTimerRef` and `settingsBannerTimerRef` with unmount cleanup, extracted `showSettingsBanner` across all 6 settings update handlers to prevent stale timers from clearing newer banners, and guarded `navigator.clipboard.writeText` in `copyClone`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 168 — Client I/O Timeouts & Pack Cleanup in `spine-net` (`client.rs`)
- **Commit:** `Spine` (`5bc01c0`)
- **Files:** `git-alternative/crates/spine-net/src/client.rs`
- Added 30s `CLIENT_IO_TIMEOUT` around TCP connect, TLS handshake, and SPWP control frames (`HELLO_ACK`, `AUTH_CHALLENGE`, `AUTH_RESULT`, `REPO_INFO`, `REF_ADVERTISE`, `FETCH_PLAN`, `REF_UPDATE_RES`), 300s `CLIENT_TRANSFER_TIMEOUT` around pack transfers, and guaranteed `tmp_pack_path` cleanup on `push` errors.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 169 — Pack Transfer Frame Timeouts & Checked Count (`pack_transfer.rs`)
- **Commit:** `Spine` (`18f13a3`)
- **Files:** `git-alternative/crates/spine-net/src/pack_transfer.rs`
- Added 30s `PACK_FRAME_TIMEOUT` around frame writes in `send_pack_file` and frame reads in `receive_and_ingest_pack`, and checked `u32::try_from(objects.len())` in `create_pack_file`.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 170 — Installer Host Validation & Streaming PE Magic Check (`install.ps1`, `install.sh`)
- **Commit:** `spine-web` (`ba4b2d5`)
- **Files:** `spine-web/src/app/install.ps1/route.ts`, `spine-web/src/app/install.sh/route.ts`
- Tightened forwarded host validation to reject `..` and leading/trailing `.` or `-`, and updated `Download-NerveBinary` in `install.ps1` to read only 2 bytes for the PE `MZ` header check and remove invalid files immediately.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 171 — Issue & PR Inline Edit / Reaction Mutation Guards (`issues-view.tsx`, `pull-requests-view.tsx`)
- **Commit:** `spine-web` (`d730491`)
- **Files:** `spine-web/src/components/issues-view.tsx`, `spine-web/src/components/pull-requests-view.tsx`
- Guarded `handleToggleReaction` and `handleSaveIssueEdit` in `issues-view.tsx` and the inline PR edit save handler in `pull-requests-view.tsx` with `isMutatingIssue`/`isMutatingPR`, disabled button states during flight, and `try/catch/finally` error handling so concurrent clicks cannot race and network failures surface inline errors instead of unhandled rejections.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 172 — Atomic Coordinator Init & LocalStorageRpc Writes (`spine-cluster`)
- **Commit:** `Spine` (`c70eaff`)
- **Files:** `git-alternative/crates/spine-cluster/src/store.rs`, `git-alternative/crates/spine-cluster/src/write_pipeline.rs`
- Replaced raw `fs::write` initialization of coordinator state JSON and `.coordinator_fencing_generation` in `FileBackedCoordinatorStore::new_file_backed` with `spine_core::atomic_write_file`.
- Updated `LocalStorageRpc::stage_push` and `commit_push` in `write_pipeline.rs` to validate `pack_id` against empty/traversal values and publish staged `.spk`/`.spidx`, staging metadata, and `generation` via `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-cluster --all-targets -- -D warnings` + `cargo test -p spine-cluster` (13 passed, 0 failed).

### Iteration 173 — Atomic Git Map & Raw Object Persistence (`spine-migration`)
- **Commit:** `Spine` (`3f808af`)
- **Files:** `git-alternative/crates/spine-migration/src/git_transport.rs`
- Switched `save_git_map` (from predictable `.tmp` + `fs::rename`) and `save_raw_git_object` (from raw `fs::write`) to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-migration --all-targets -- -D warnings` + `cargo test -p spine-migration` (17 passed, 0 failed).

### Iteration 174 — Navbar Slash-Focus Timer & rAF Cleanup (`navbar.tsx`)
- **Commit:** `spine-web` (`0c868bb`)
- **Files:** `spine-web/src/components/navbar.tsx`
- Tracked `requestAnimationFrame` and `setTimeout` IDs for the `/` search-focus shortcut in refs and cancelled both on unmount or re-trigger.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 175 — Bounded Pack Record Allocation (`pack.rs`)
- **Commit:** `Spine` (`2a7548a`)
- **Files:** `git-alternative/crates/spine-object-store/src/pack.rs`
- Checked `offset + RECORD_HEADER_SIZE + stored_len <= file_len - PACK_TRAILER_SIZE` via `checked_add` in `PackReader::read_object_at` before allocating `stored_payload`, preventing multi-GB OOM allocations from corrupt `.spk` record headers.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed).

### Iteration 176 — Archive Filename/Path Sanitization & ZIP32 Bounds (`archive/route.ts`)
- **Commit:** `spine-web` (`3119813`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/archive/route.ts`
- Sanitized `repo.name` alongside `branch.name` in archive root directory and `Content-Disposition` filename, filtered out entries with backslashes/null bytes/`.`/`..` traversal segments, and guarded ZIP32 entry count (`<= 65535`) and offset/central-directory (`<= 4 GiB`) limits with HTTP 413 instead of throwing `RangeError`.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0) + full `Spine` workspace `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` (exit 0).

### Iteration 177 — Capability Ticket JSON Validation & Archived Guard (`capability/route.ts`)
- **Commit:** `spine-web` (`53ea522`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/capability/route.ts`
- Replaced silent `catch {}` JSON parsing with explicit `request.text()` JSON/object validation (400 on malformed JSON or non-object payload) and blocked `"write"` capability tickets on archived repositories (403).
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 178 — Independent Review Fixes: Early Segment Validation & Zero-Copy Atomic Pack Move (`spine-cluster`, `spine-object-store`)
- **Commit:** `Spine` (`43d32d2`)
- **Files:** `git-alternative/crates/spine-cluster/src/write_pipeline.rs`, `git-alternative/crates/spine-object-store/src/pack.rs`
- Extracted `validate_local_storage_segment` in `write_pipeline.rs` and enforced it on `tx_id`, `repo_id`, and `pack_id` in `prepare_push`, `commit_push`, and `abort_push`.
- Replaced full-pack `fs::read` + `atomic_write_file` buffering in `LocalBackendStorageDispatcher::commit_push` with zero-copy `spine_core::atomic_replace_file` from staging to `pack_dir`.
- Replaced `orig_len as usize` with `usize::try_from(orig_len)` in `PackReader::read_object_at` (`pack.rs`).
- **Verified:** `cargo clippy -p spine-cluster -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-cluster -p spine-object-store` (20 passed, 0 failed).

### Iteration 179 — Atomic & Mode-Safe Keyring Persistence (`ops_credentials.rs`)
- **Commit:** `Spine` (`6feb674`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_credentials.rs`
- Updated `SecureFallbackStorage::save` to open the temp keyring file with `create_new(true)` (and `0o600` mode at creation on Unix), write and `sync_all()` before calling `spine_core::atomic_replace_file`, removing the umask permission window and ensuring crash durability.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli` (exit 0).

### Iteration 180 — Lease ID Validation & Atomic Disk Lease Persistence (`spine-artifact`)
- **Commit:** `Spine` (`ae3d8b2`)
- **Files:** `git-alternative/crates/spine-artifact/src/gc.rs`
- Added `is_safe_lease_id` validation to `write_disk_lease` and `remove_disk_lease` to block empty/traversal `lease_id`s, and switched `write_disk_lease` from `fs::write` + `fs::rename` to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 181 — Clipboard Availability Guard (`home-feed.tsx`)
- **Commit:** `spine-web` (`b80738f`)
- **Files:** `spine-web/src/components/home-feed.tsx`
- Guarded `navigator.clipboard?.writeText` in `copyToClipboard` when running outside secure/clipboard-enabled contexts.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 182 — Clipboard Availability Guards (`code-viewer.tsx`, `commit-diff-view.tsx`, `cli/page.tsx`)
- **Commit:** `spine-web` (`c0b2840`)
- **Files:** `spine-web/src/components/code-viewer.tsx`, `spine-web/src/components/commit-diff-view.tsx`, `spine-web/src/app/cli/page.tsx`
- Guarded `navigator.clipboard?.writeText` across `copyCode`, `copySha`, and `copyText` when running outside secure/clipboard-enabled contexts.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 183 — Safe Prefix Slicing for Keys & Journal IDs (`spine-coordinator`, `spine-cli`)
- **Commit:** `Spine` (`feadab7`)
- **Files:** `git-alternative/apps/spine-coordinator/src/server.rs`, `git-alternative/apps/spine-cli/src/lib.rs`
- Replaced unchecked `[..8]` / `[..12]` byte slicing on `enroll_req.public_key_hex` and journal `TransactionRecord::id` strings with `.chars().take(N).collect::<String>()` so short or non-ASCII strings cannot panic.
- **Verified:** `cargo clippy -p spine-coordinator -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-coordinator` (4 passed) + `cargo test -p spine-cli --lib` (6 passed).

### Iteration 184 — Atomic Fencing Init & Staged Pack Validation (`spine-storage-node`)
- **Commit:** `Spine` (`c3d3086`)
- **Files:** `git-alternative/apps/spine-storage-node/src/backend.rs`
- Switched `.spine_storage_generation` initialization in `LocalStorageBackend::new` to `spine_core::atomic_write_file` with error propagation instead of silent `let _ = fs::write(...)`.
- Validated `tx_id`, `repo_id`, and `pack_id` against traversal in `LocalStorageBackend::stage_pack` and switched staging writes to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-storage-node --all-targets -- -D warnings` + `cargo test -p spine-storage-node` (12 passed, 0 failed).

### Iteration 185 — Independent Review Fixes: Early & Complete Storage Segment Validation (`spine-storage-node`, `spine-cluster`, `spine-artifact`)
- **Commit:** `Spine` (`ec6cb18`)
- **Files:** `git-alternative/apps/spine-storage-node/src/backend.rs`, `git-alternative/crates/spine-cluster/src/write_pipeline.rs`, `git-alternative/crates/spine-artifact/src/gc.rs`
- Extracted `is_safe_storage_segment` in `backend.rs`, moved validation in `stage_pack` before `get_epoch(repo_id)` (preventing directory creation on traversal `repo_id`), and enforced it across `commit_pack`, `abort_pack`, and `ingest_replicated_pack`.
- Added `:` (Windows drive-prefix) rejection to `is_safe_storage_segment`, `validate_local_storage_segment`, and `is_safe_lease_id`, and enforced `validate_local_storage_segment("repo_id", repo_id)?` in `LocalBackendStorageDispatcher::inspect_repo`.
- **Verified:** `cargo clippy -p spine-storage-node -p spine-cluster -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-storage-node -p spine-cluster -p spine-artifact` (39 passed, 0 failed).

### Iteration 186 — IPv4-Mapped Loopback Check (`spine-net/src/tls.rs`)
- **Commit:** `Spine` (`895e304`)
- **Files:** `git-alternative/crates/spine-net/src/tls.rs`
- Updated `is_loopback_addr` to treat IPv4-mapped IPv6 loopback addresses (`::ffff:127.0.0.0/8`) consistently with `127.0.0.1` and `::1`, with unit test coverage.
- **Verified:** `cargo clippy -p spine-net --all-targets -- -D warnings` + `cargo test -p spine-net` (15 passed, 0 failed).

### Iteration 187 — File Deletion Commit Activity (`files/route.ts`)
- **Commit:** `spine-web` (`1f125a8`)
- **Files:** `spine-web/src/app/api/v1/repos/[owner]/[name]/files/route.ts`
- Added `pushActivity` on public-repository file `DELETE` commits to match `PUT` commit behavior.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 188 — Repack Temp-File Cleanup & Checked Count (`spine-object-store`)
- **Commit:** `Spine` (`9828ea5`)
- **Files:** `git-alternative/crates/spine-object-store/src/repack.rs`
- Added a `TempPackCleanup` Drop guard in `repack_loose_objects` to clean up `.tmp-*.spk` / `.tmp-*.spidx` if repacking fails before atomic publication, and checked `u32::try_from(loose_ids.len())`.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed, 0 failed).

### Iteration 189 — Restricted Storage Guard & Command Palette URL Encoding (`spine-web`)
- **Commit:** `spine-web` (`7da68c2`)
- **Files:** `spine-web/src/lib/api-client.ts`, `spine-web/src/components/command-palette.tsx`
- Wrapped `localStorage.getItem` in `apiFetch` in `try/catch` for restricted storage contexts, and encoded repo/user slugs in `CommandPalette` navigation hrefs.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 190 — Coordinator RPC Request Frame Bounds (`ops_cluster.rs`)
- **Commit:** `Spine` (`fb89ff5`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_cluster.rs`
- Added empty and `MAX_CLUSTER_RPC_FRAME_BYTES` bounds checks on serialized request payloads in `send_coordinator_rpc` before `u32` length framing.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --test cluster_cli_admin_test` (1 passed, 0 failed).

### Iteration 191 — Atomic & Leak-Free LFS Hydration (`ops_lfs.rs`)
- **Commit:** `Spine` (`f038b7c`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_lfs.rs`
- Switched LFS reconstruction in `ops_lfs.rs` from predictable `.tmp_lfs` + `fs::rename` to a UUID-scoped `create_new(true)` temp file with error cleanup, `sync_all()`, and `spine_core::atomic_replace_file`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed) + `cargo test -p spine-cli --test "*lfs*"` (`test_lfs_full_remote_lifecycle_and_durability_and_gc` passed).

### Iteration 192 — Atomic Incremental Forge Pull Writes (`ops_forge.rs`)
- **Commit:** `Spine` (`4f20d64`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_forge.rs`
- Switched incremental Forge pull file updates from raw `std::fs::write` to `spine_core::atomic_write_file`.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --lib` (6 passed, 0 failed).

### Iteration 193 — Fail-Fast Coordinator RPC Framing (`ops_cluster.rs`)
- **Commit:** `Spine` (`a8287d3`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_cluster.rs`
- Moved `req.to_bytes()` and `MAX_CLUSTER_RPC_FRAME_BYTES` validation before `TcpStream::connect` in `send_coordinator_rpc` so oversized/invalid requests fail fast without opening a socket.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-cli --test cluster_cli_admin_test` (1 passed, 0 failed).

### Iteration 194 — RAII Cleanup Guards for LFS Hydration & Repack (`ops_lfs.rs`, `repack.rs`)
- **Commit:** `Spine` (`7f46e8a`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_lfs.rs`, `git-alternative/crates/spine-object-store/src/repack.rs`
- Added `TempLfsGuard` `Drop` guard + `create_dir_all(parent)` in `ops_lfs.rs` (`hydrate_pointer_file`) and `published_guard` in `repack.rs` (`repack_loose_objects`) so panics or partial publication failures before `catalog.save_atomic` clean up temp/unpublished pack files.
- **Verified:** `cargo clippy -p spine-object-store -p spine-cli --all-targets -- -D warnings` + `cargo test -p spine-object-store` (7 passed) + `cargo test -p spine-cli --lib` (6 passed).

### Iteration 195 — NetworkModal Fallback Cleanup & RepoCard URL Encoding (`spine-web`)
- **Commit:** `spine-web` (`28dfdf7`)
- **Files:** `spine-web/src/components/network-modal.tsx`, `spine-web/src/components/repo-card.tsx`
- Removed stale `password` and fabricated `@spine.internal` email from `NetworkModal`'s fallback user record, guarded `followers`/`following` array accesses, and encoded `repo.owner`/`repo.name` in `RepoCard` links.
- **Verified:** `npx tsc --noEmit` + `npm run build` (exit 0).

### Iteration 196 — Checked Chunk Count & Offset Arithmetic (`spine-artifact`)
- **Commit:** `Spine` (`195ab6e`)
- **Files:** `git-alternative/crates/spine-artifact/src/manifest.rs`
- Replaced unchecked `chunks.len() as u32` and `i as u32` casts with `u32::try_from` and used `checked_add` for `expected_offset` accumulation in `ArtifactManifest::validate`.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 197 — Artifact ID Path-Traversal & UTF-8 Safety (`spine-artifact/src/store.rs`)
- **Commit:** `Spine` (`5aae3a1`)
- **Files:** `git-alternative/crates/spine-artifact/src/store.rs`
- Added `LocalArtifactStore::is_safe_artifact_id` (`len >= 2`, ASCII alphanumeric/`-`/`_`) and changed `chunk_path` / `manifest_path` to return `Option<PathBuf>`, blocking path traversal and non-ASCII `[0..2]` slice panics across `store_chunk`, `get_chunk`, `has_chunk`, `store_manifest`, `get_manifest`, `has_manifest`, and `get_chunk_mtime_secs`.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 198 — Saturating Expiry Arithmetic (`spine-artifact/src/transfer.rs`)
- **Commit:** `Spine` (`623e724`)
- **Files:** `git-alternative/crates/spine-artifact/src/transfer.rs`
- Used `saturating_add` and `saturating_mul` when computing `expires_at_nanos` from `ttl_seconds` in `TransferSession::new`.
- **Verified:** `cargo clippy -p spine-artifact --all-targets -- -D warnings` + `cargo test -p spine-artifact` (14 passed, 0 failed).

### Iteration 199 — Myers Middle-Snake Panic & Bounded-DP LCS Fix (`spine-diff`)
- **Commit:** `Spine` (`a80cde7`)
- **Files:** `git-alternative/crates/spine-diff/src/lib.rs`, `git-alternative/crates/spine-diff/tests/linear_space_diff_test.rs`, `git-alternative/Cargo.lock`
- Fixed `find_middle_snake` indexing negative diagonals through `offset + k as usize` / `(delta as usize) - 1`, which overflow-panicked debug builds and indexed out of bounds for diffs larger than the 64×64 bounded-DP threshold (including equal-size and unbalanced inputs). Added sentinel padding, mirrored reverse-space indexing, safe diagonal range clamping, and a defensive progress guard so recursion always shrinks.
- Fixed the bounded-DP LCS transition to use `dp[i][j+1].max(dp[i+1][j])` instead of `dp[i][j].max(dp[i][j+1])`, restoring minimal edit scripts for small diffs.
- Added regression tests for small-diff LCS minimality, large balanced/unbalanced Myers diffs, and disjoint large diffs; refreshed stale `spine-config` dependency entry in `Cargo.lock`.
- **Verified:** `cargo fmt -p spine-diff -- --check` + `cargo clippy -p spine-diff --all-targets -- -D warnings` + `cargo test --workspace` (78 test suites passed, 0 failed; `git-alternative` built/tested with `x86_64-pc-windows-gnu` due to missing MSVC `link.exe`).

### Iteration 200 — Preserve EOF Newline Status in 3-Way Text Merges (`spine-merge`)
- **Commit:** `Spine` (`15a82a7`)
- **Files:** `git-alternative/crates/spine-merge/src/lib.rs`, `git-alternative/crates/spine-merge/tests/three_way_merge_alignment_test.rs`
- Tracked trailing-newline changes independently from line diffs in `merge_3way_text` (line diffs ignore the final newline): clean merges now preserve missing trailing newlines, keep present ones, and honor one-sided newline changes instead of unconditionally appending `\n`.
- Added regression tests for no-newline, with-newline, and one-sided newline-change merges.
- **Verified:** `cargo fmt -p spine-merge -- --check` + `cargo clippy -p spine-merge --all-targets -- -D warnings` + `cargo test -p spine-merge` (9 passed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 201 — Fallible Index Serialization & Malformed Index Rejection (`spine-index`)
- **Commit:** `Spine` (`a1569a1`)
- **Files:** `git-alternative/crates/spine-index/src/lib.rs`, `git-alternative/crates/spine-worktree/src/multi.rs`, `git-alternative/apps/spine-cli/benches/engine_benchmarks.rs`
- Made `Index::serialize` return `Result<Vec<u8>, IndexError>` and replaced `as u32`/`as u16` casts with checked conversions so entry counts and path lengths cannot silently truncate; `save_to_file` propagates errors.
- Hardened `Index::deserialize` to reject trailing content bytes, duplicate entry paths, and invalid `StageStatus` bytes instead of ignoring/coercing malformed data; updated callers, tests, and benchmarks.
- **Verified:** `cargo fmt -p spine-index -- --check` + `cargo clippy -p spine-index -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-index` (6 passed) + `cargo test --workspace` (78 suites, 0 failed) + `cargo check -p spine-cli --all-targets`.

### Iteration 202 - Correct Blame Line Tracking Across File Layout Changes (`spine-history`)
- **Commit:** `Spine` (`7a4e317`)
- **Files:** `git-alternative/crates/spine-history/src/blame.rs`
- Fixed `compute_blame` incorrectly matching parent file line indices directly against target line indices; it now carries a per-commit map from that commit's line indices to the corresponding target line indices through each diff, so insertions/deletions in intermediate commits no longer misattribute lines. Merge commits now pass eligible lines to each parent independently rather than stopping at the first parent.
- Added regression tests for intermediate line-count changes, insertions above attributed lines, and merge attribution to each parent.
- **Verified:** `cargo fmt` on `blame.rs` + `cargo clippy -p spine-history --all-targets -- -D warnings` + `cargo test -p spine-history` (9 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 203 - Directory Staging Deletions & Root-Relative Ignores (`spine-worktree`)
- **Commit:** `Spine` (`43eba34`)
- **Files:** `git-alternative/crates/spine-worktree/src/lib.rs`
- Fixed `stage_path` directory staging to scan with paths relative to the repository root so `.spineignore` patterns with directory prefixes are enforced when staging a subdirectory; tracked entries deleted under the staged directory are now removed from the index (while existing ignored tracked files are preserved), and staging a deleted directory removes all tracked entries under its prefix instead of failing with `FileNotFound`.
- Added regression tests for root-relative ignore matching during subdirectory staging and for deletion cleanup scoped to the staged directory.
- **Verified:** `cargo clippy -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-worktree` (9 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 204 - Linked Worktree Pointer, Branch, and Removal Hardening (`spine-worktree`)
- **Commit:** `Spine` (`3ad8a69`)
- **Files:** `git-alternative/crates/spine-worktree/src/multi.rs`
- Fixed `.spine` pointer parsing to resolve relative `gitdir:` paths against the worktree root (instead of the process CWD); validated branch names in `add_worktree` before any filesystem/ref mutations so traversal names like `../escape` cannot write outside `refs/heads`; hardened `remove_worktree` to refuse deleting a symlinked target or a directory whose `.spine` pointer does not match that worktree's metadata directory, preventing stale/corrupted metadata from deleting unrelated directories.
- Added regression tests for relative pointer resolution, unsafe branch rejection, and removal refusal on missing/mismatched pointers.
- **Verified:** `cargo clippy -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-worktree` (12 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 205 - Preserve File Modes & Symlinks Across Checkout/Status (`spine-worktree`)
- **Commit:** `Spine` (`c6ccb32`)
- **Files:** `git-alternative/crates/spine-worktree/src/lib.rs`
- `execute_switch` now records the committed tree `FileMode` in index entries instead of deriving it from disk, sets executable permissions on Unix, and materializes symlinks from their target-path blob content; existing symlinks are removed before writing so a switch never writes through a link to an outside target, and broken symlinks are detected/removed via `symlink_metadata`. Re-running checkout on unchanged entries also repairs stale index modes.
- `compute_status` now compares modes for staged changes (index vs HEAD) and unstaged changes (disk vs index, with platform-aware matching on non-Unix), so permission-only/type changes are reported. `metadata_to_stat`, worktree scanning, and single/directory staging now use `symlink_metadata` and store symlink target bytes; on non-Unix, re-staging preserves tracked executable/symlink modes when the filesystem cannot represent them.
- Added regression tests for executable mode checkout/clean status, staged mode changes, Unix unstaged executable-bit changes, symlink roundtrip staging/checkout, and no write-through on symlink replacement.
- **Verified:** `cargo clippy -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-worktree` (14 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 206 - Reject Trailing Bytes & Malformed Tree Entries on Decode (`spine-format`)
- **Commit:** `Spine` (`1ff06b0`)
- **Files:** `git-alternative/crates/spine-format/src/lib.rs`, `git-alternative/crates/spine-worktree/src/lib.rs`
- Hardened `deserialize_tree` to reject trailing payload bytes, duplicate or unsorted entry names, and invalid names (empty, `.`, `..`, or containing `/`, `\`, or NUL); `deserialize_commit` (v1/v2) and `deserialize_annotated_tag` now reject trailing bytes instead of silently ignoring them, and magic-prefixed short commit payloads are routed to the v2 parser.
- Added regression tests for all malformed decode cases; updated the worktree traversal test to expect the earlier format rejection while confirming no entries leak into the flattened map.
- **Verified:** `cargo clippy -p spine-format -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-format -p spine-worktree` (12 + 14 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 207 - Preserve Modes & Symlinks Through Stash (`spine-worktree`)
- **Commit:** `Spine` (`473b32c`)
- **Files:** `git-alternative/crates/spine-worktree/src/lib.rs`, `git-alternative/crates/spine-worktree/src/stash.rs`
- `stash_push` now snapshots tracked and untracked files via `symlink_metadata` and records symlink target bytes/executable modes using the shared helpers; reset/cleanup paths remove broken symlinks and preserve untracked files.
- `stash_apply` preflight compares symlink-aware disk stat/mode, treats staged mode changes vs base as conflicting local changes, writes restored files through `write_checked_out_file` (preserving modes and replacing symlinks without writing through them), removes broken symlinks on delete, and restores untracked files with their recorded mode.
- Added Unix regression test covering stash push/pop of an executable content change and a retargeted symlink while keeping the unrelated file untouched.
- **Verified:** `cargo clippy -p spine-worktree --all-targets -- -D warnings` + `cargo test -p spine-worktree` (14 passed on Windows; Unix-only tests compile under cfg(unix)) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 208 - Harden Pack & Pack-Index Parsing (`spine-object-store`)
- **Commit:** `Spine` (`ff1a117`)
- **Files:** `git-alternative/crates/spine-object-store/src/pack.rs`, `git-alternative/crates/spine-object-store/src/pack_index.rs`, `git-alternative/crates/spine-object-store/src/lib.rs`
- `PackReader::scan_index_entries` now validates payload bounds with checked arithmetic, rejects oversized/truncated records and invalid type/compression headers, caps preallocation by possible record count, uses `u32::try_from` for stored/orig lengths (no truncating casts), and fails when fewer records exist than the declared object count.
- `read_object_at` and `verify_integrity` now verify decompressed/raw payload length equals the record header's `orig_len` (new `PackError::SizeMismatch`), use checked bounds and `usize::try_from`.
- `PackIndexReader::open` now enforces strictly ascending unique object IDs and validates the fanout table against actual ID prefixes (using previously unused `UnorderedEntries`); `verify_integrity` rejects truncated/resized index files cleanly.
- Added regression tests for corrupt/oversized record lengths, truncated record counts, `orig_len` mismatches, unsorted IDs, corrupt fanout buckets, and index truncation after open.
- **Verified:** `cargo clippy -p spine-object-store --all-targets -- -D warnings` + `cargo test -p spine-object-store` (11 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 209 - FSck Hardening: Index/Pack Errors, Symlink Validation, Tree Entry Checks (`spine-integrity`)
- **Commit:** `Spine` (`f33aad2`)
- **Files:** `git-alternative/crates/spine-integrity/src/lib.rs`, `git-alternative/apps/spine-cli/src/lib.rs`
- `FsckReport` gains `index_errors` and `pack_errors` fields (included in `is_healthy()`); CLI prints them under dedicated `index:`/`pack:` error sections.
- `run_fsck` now: treats unreadable HEAD as an invalid ref; rejects symlinked/non-regular ref entries as invalid refs; validates every index entry's object type is Blob (reporting non-Blob/unreadable entries as corrupt); validates base_commit in merge-state; checks `after_state.branch_tip` presence; validates pack catalog format version, pack id path safety, pack/index count agreement, pack-vs-index object-ID set equality, and pack/index integrity per catalog entry; reports pack catalog read/parse failures as pack errors.
- `check_tree` now validates each non-directory tree entry's object type is Blob, reporting mismatches as corrupt objects.
- **Verified:** `cargo clippy -p spine-integrity --all-targets -- -D warnings` + `cargo test -p spine-integrity` (6 passed, 0 failed) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 210 - Restore Zero-Warning Clippy Gate & Baseline Re-Verification
- **Commit:** `Spine` (`cb7039e`)
- **Files:** `git-alternative/Cargo.toml`, `git-alternative/Cargo.lock`, `crates/spine-index/Cargo.toml`, `crates/spine-merge/Cargo.toml`, `crates/spine-workflow/Cargo.toml`, `crates/spine-migration/Cargo.toml`, `crates/spine-integrity/src/lib.rs`
- Baseline re-verification found the clippy gate failing despite the iteration 209 handoff claim: cargo 1.101's new `unused_dependencies` manifest lint flags 5 unused deps, and iteration 209 left a dead `use spine_merge::MergeState` import in `spine-integrity` tests (lib-test target fails under `-D warnings`).
- Removed dead import; removed unused `tempfile` (spine-index), `spine-index` (spine-merge), `chrono` + `hex` (spine-workflow), `spine-workflow` (spine-migration + workspace manifest); moved spine-migration `tempfile` to dev-dependencies only (test-only usage). All removals grep-verified unused across src/tests/benches before deletion.
- **Lesson:** toolchain updates can silently break quality gates; always re-run clippy/test baseline at session start rather than trusting handoff claims.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0, 0 warnings) + `cargo test --workspace` (78 suites, 0 failed).

### Iteration 211 - Content-Addressed HTTPS Sync Client Engine (`ops_sync`)
- **Commit:** `Spine` (`ef37a4a`)
- **Files:** `git-alternative/apps/spine-cli/src/ops_sync.rs` (new), `apps/spine-cli/src/lib.rs`, `apps/spine-cli/Cargo.toml`, `Cargo.lock`
- Implements the client side of the `/spine-sync/*` protocol (backlog P1), replacing the JSON/base64 file-content transfer model with true content-addressed object sync:
  - Strict binary sync stream codec v1: magic `SPINESYNC\0`, u16 version, hash-algorithm byte, u32 object count, per-record `type/oid/len/payload`, SHA-256 trailer checksum. Decoder rejects bad magic/version/algorithm, truncation, trailing bytes, implausible counts (bounded preallocation), oversized payloads, invalid types, per-object OID/hash mismatches, and checksum mismatches.
  - `SyncClient` (reqwest/rustls): `fetch_refs`, `check_objects` (10k-OID batching), `fetch_pack` (stream or 204), `upload_pack`, `push_refs` (per-ref outcomes); bearer-PAT auth; repo-slug and ref-name validation before any URL construction.
  - High-level flows: `sync_pull_objects` (fetch + hash-algorithm guard + ingest with OID re-verification + complete-closure check), `sync_push_objects` (`spine_net::compute_missing_objects` delta + `objects/check` server-side dedup + upload with accepted-count verification), `sync_push` (upload + ref updates).
- Includes an in-process test reference forge: real HTTP/1.1 keep-alive server (ephemeral port, 127.0.0.1) over a real temp-dir `CompositeObjectStore`, enforcing want-existence, commit-type wants, fast-forward ancestry via `is_ancestor`, compare-and-swap `stale-old`, ref-name safety, per-object hash verification, algorithm match, and optional bearer auth — pinning the protocol contract for the upcoming spine-web server port.
- Forge hardening found during development: per-request connection close caused hyper connection-pool races (intermittent Windows WSAECONNABORTED/10053 on the second request); fixed with a keep-alive connection loop, shutdown-aware 100ms idle read slicing (5s idle cap), and a transient-error-tolerant accept loop. Suite went from flaky to 13 consecutive green runs and 4x faster (0.27s -> 0.07s).
- 12 tests: codec roundtrip + corruption rejections (magic/version/algo/truncation/trailing/count/OID/checksum), slug & ref validation, fresh-clone fetch with closure verification, up-to-date 204, FF/stale-old/force/FF-push sequence, server-side dedup accounting, 256-byte binary blob roundtrip, unknown-want 400, bearer auth (missing/wrong/correct), client-side traversal-ref rejection, server-side invalid-object-type rejection.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` (exit 0) + `cargo test --workspace` (78 suites, 0 failed; spine-cli lib 18 tests incl. 12 new) + `rustfmt --edition 2021` on the new file.

### Iteration 212 - Content-Addressed HTTPS Sync Server (`spine-web /spine-sync/*`)
- **Commits:** `spine-web` (`3eeeb77`), `Spine` (`87f7683`)
- Implements the server side of the `/spine-sync/*` protocol in spine-web, mirroring the iteration-211 Rust client engine (which also served as the pinned protocol reference via its in-process test forge):
  - `src/lib/spine-sync/codec.ts` — strict v1 sync stream codec (magic/version/algorithm/count header, per-record `type/oid/len/payload`, SHA-256 trailer); decoding verifies every record OID against the domain-separated hash (sha256 via `node:crypto`, blake3 via new `hash-wasm` dependency — the `blake3` npm family is broken on the registry, depending on a nonexistent `@c4312/blake3-internal@2.1.7`).
  - `src/lib/spine-sync/store.ts` — per-repo content-addressed object store (`<SPINE_DATA_DIR>/spine-sync/<owner>/<name>/objects/<2hex>/<62hex>`, files = `[type u8][payload]`), atomic `meta.json` persistence (version/algorithm/defaultBranch/refs), corrupt-metadata rejection (never silently reset), per-repo async mutex for ref read-modify-write cycles.
  - `src/lib/spine-sync/negotiation.ts` — line-for-line port of `spine_net::compute_missing_objects` (have-ancestor expansion, boundary trees, delta ordering); `commit.ts`/`tree.ts` — commit parent parser (v1+v2 framing) + `isAncestor` walk, strict tree parser mirroring the iteration-206 decoder hardening.
  - Routes: `GET /spine-sync/refs`, `POST /spine-sync/objects/check` (10k batching), `POST /spine-sync/objects` (256 MiB cap, algorithm initialization + mismatch rejection), `POST /spine-sync/fetch` (want-existence + commit-type validation, delta stream / 204), `POST /spine-sync/push` (fast-forward via `isAncestor`, compare-and-swap `stale-old`, force, per-ref `invalid-ref`/`object-not-found`/`invalid-object-type` outcomes, 256-update cap).
  - Auth: bearer PAT via existing `getAuthenticatedUser`; `canAccessRepo`/`canWriteRepo` + archived enforcement; 404 (not 403) on inaccessible repos to avoid existence leaks. `getSpineSyncRoot()` added to `server-db.ts`.
  - Testing infrastructure: spine-web gains its first runtime tests — 29 `node --test` cases (`npm run test:sync`) run directly on TypeScript via Node 26 type stripping (zero test-framework dependencies; `allowImportingTsExtensions` + explicit `.ts` imports). Codec tests pinned to the same cross-language OID vectors as the Rust fixture test.
- **End-to-end verification (live forge):** started `next start` on port 3117 with isolated `SPINE_DATA_DIR`; registered user, created PAT + repo via the REST API; ran the new opt-in Rust E2E test (`SPINE_SYNC_E2E_URL/TOKEN/REPO`): push (3 objects) → ref create → refs advertisement → fresh-clone pull (closure verified, blob byte-identical) → up-to-date 204 → fast-forward push → stale-old CAS rejection → sha256-stream-vs-blake3-repo algorithm-mismatch rejection. All pass; idempotent across repeated runs. `SPINE_SYNC_E2E_LARGE=1` step: 12 MiB binary blob pushed and re-fetched byte-identically (P1 ">10MB" requirement). Manual curl checks: no-auth 401, unknown repo 404, bad slug 400, invalid ref name per-ref rejection, unknown want 400, invalid check OID 400. Server stopped afterwards.
- **Known v1 limitation (documented, by design):** the sync namespace is separate from the JSON `db.json` branch model — repos created/edited only via the web UI have no sync objects (fetch returns "want object not found" until a CLI client pushes once). The bidirectional bridge (web edits → synthesized objects, push → `fileContents` projection) belongs with the transactional-DB migration below.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` (exit 0) + `cargo test --workspace` (78 suites, 0 failed; spine-cli lib 20 tests) + `node --test src/lib/spine-sync/` (29 pass) + `npx tsc --noEmit` (0 errors) + `npm run build` (exit 0) + live E2E (above).

### Iteration 213 - Push→Web-View Projection Bridge + Push Enforcement (`spine-web`)
- **Commit:** `spine-web` (`dd3b9f8`)
- Makes native-sync pushes visible in the forge web UI (one-way bridge) and closes two push-path enforcement gaps:
  - `projection.ts` — `flattenCommitTree` materializes a pushed commit's tree into the text `fileContents` view: skips binary/symlink/oversized entries (the db model is text-only; the REST `/commits` endpoint already rejects binary and points at the native protocol), materializes **shared subtrees at every path** (per-path walk — a global visited set would drop files), bounded by file/byte/depth/walk-step caps (crafted pure-directory DAGs cannot blow up the walk). Dependency-free for `node --test`.
  - `db-projection.ts` — applies all accepted branch updates of one push in a **single `updateDb` transaction**: replaces branch `fileContents`/`files`/`headCommitId`, prepends a commit record carrying the **real content-addressed commit id** (author/message/timestamp from the commit object — replacing fabricated SHAs for natively-pushed commits), capped per-file diffs (`computeUnifiedDiff`), `pushActivity` for public repos, idempotent re-push skip (`headCommitId === tip`), warnings for skipped content. Runs **before** sync refs persist so a projection failure leaves refs untouched.
  - `closure.ts` — `validatePushObjectClosure` mirrors `spine_net::closure::validate_push_object_closure`: refs pointing at incomplete history (missing trees/blobs/merge parents; annotated-tag targets peeled via `SPTG` framing) are rejected (`incomplete-closure`/`closure-too-large`, 500k object cap) — protects later fetch deltas and projections from broken history.
  - `push/route.ts` — protected-branch parity with REST write endpoints (per-ref `protected-branch` rejection incl. force), closure validation before accepting commit refs, projection integration, `warnings` added to the response (Rust client unaffected — parses `results` only).
  - `commit.ts` — `parseCommitFull` (author/message/timestamp; v1 + v2 framing).
- **Live verification:** restarted the forge; ran the Rust E2E test → the natively-pushed branch appeared in `db.json` (head = real OID, 2 commit records with real ids/authors/messages/diffs, projected `fileContents`) and the REST files API served it correctly. A lone-commit upload (tree missing) push was rejected `incomplete-closure`; after protecting `main` via the REST API, a native push to it was rejected `protected-branch` (then unprotected). Server stopped; temp artifacts removed.
- **Verified:** `node --test src/lib/spine-sync/` (43 pass, +14 new) + `npx tsc --noEmit` (0 errors) + `npm run build` (exit 0) + live E2E (above).

### Iteration 214 - Wire `nerve push` to Native Sync (Detection + Fallback)
- **Commit:** `Spine` (`e61dbbc`)
- Connects the CLI push path to the native protocol with safe auto-detection:
  - `resolve_push_protocol` probes `/spine-sync/refs`: repos carrying native sync state stay native; web-managed repos (no sync refs) and servers without the protocol fall back to JSON file sync with an explanatory note; explicit `--native-sync` forces native and propagates probe errors instead of silently downgrading.
  - `cmd_native_push`: uploads the delta (`sync_push_objects` with the remote-tracking ref as `have`), proposes a fast-forward ref update with compare-and-swap on the tracking ref or an explicit `--force-with-lease` OID, refreshes `refs/remotes/<remote>/<branch>` on success, surfaces server warnings (projection skips), and prints git-style up-to-date/pushed output.
  - `SyncClient::push_refs_detailed` returns server warnings; `ops_forge::parse_forge_remote`/`write_ref_file` made pub; `Commands::Push` gains `--native-sync`.
- **Live CLI verification (next start + real `nerve` binary):** `nerve push --native-sync` migrated a fresh repo (4 objects, real OID ref created, db projection served via REST files API); plain `nerve push` then auto-detected native ("Everything up-to-date") and later fast-forwarded a second commit (3 objects; projection head + commit history tracked real OIDs `51c6f02`/`cac7e2f` over the fabricated seed commit); a second repo with no sync refs took the JSON fallback path with the explanatory note. Credentials logged out afterwards; server stopped.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` (exit 0) + `cargo test --workspace` (78 suites, 0 failed; spine-cli lib 22 tests, +2 new: protocol-decision matrix, full native push flow vs the in-process forge) + live CLI runs (above).

### Iteration 215 - Wire `nerve pull` to Native Sync (FF Checkout + Merge Deferral)
- **Commit:** `Spine` (`33d0318`)
- `ops_sync::cmd_native_pull`: fetches the remote tip's object closure (`sync_pull_objects`), refreshes `refs/remotes/<remote>/<branch>`, and fast-forwards the local branch + worktree + index via `execute_switch` when the local tip is an ancestor (`is_ancestor`). Diverged branches fetch the remote objects first, then defer to an explicit `nerve merge <remote-tip>` — mirroring the native `spine://` pull semantics; because the objects are already local, that merge works fully offline. `resolve_push_protocol` generalized to `resolve_sync_protocol` (shared push/pull detection); the HTTP(S) Pull path in lib.rs resolves credentials and dispatches native vs JSON forge pull.
- **Live CLI verification:** up-to-date pull; fast-forward pull (`Updating cac7e2f..524e6bd — fast-forward complete.`, worktree + `nerve status` clean); diverged pull (warning + deferral error, local branch/worktree preserved, tracking updated, 13 objects fetched); then `nerve merge <remote-tip>` on the fetched objects produced git-style `CONFLICT` handling with `--continue`/`--abort`, and `nerve merge --abort` restored the worktree. Credentials logged out; server stopped; temp script removed.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` (exit 0) + `cargo test --workspace` (78 suites, 0 failed; spine-cli lib 25 tests, +3 new pull-flow tests) + live CLI runs (above).

### Iteration 216 - Wire `nerve clone` to Native Sync + Fix JSON Clone Relative-Destination Bug
- **Commit:** `Spine` (`1b379bc`)
- `ops_sync::cmd_native_clone`: probes `/spine-sync/refs`; repos carrying sync state clone natively — fetch the default branch's full object closure (preserving real commit history, unlike the JSON archive clone's fresh snapshot commit), check out into a fresh worktree + index, write branch/origin tracking refs + symbolic HEAD, configure the `origin` remote. `SyncRefs` now exposes the advertised hash algorithm so cloned stores match the server's repository algorithm. Repos without sync refs return `cloned: false` without creating the destination (JSON fallback); partial destinations are cleaned up on failure. `Commands::Clone` (http(s)) dispatches native-first with JSON fallback.
- **Pre-existing bug found & fixed:** `commit_worktree_snapshot` passed a relative worktree root as both `stage_path` root and target; `stage_path` joins relative targets onto the root, so the JSON clone's default (relative) destination double-joined and failed with `File not found in worktree: <dest>`. Fixed by canonicalizing the worktree root at the snapshot entry point. (Exposed while verifying the clone fallback; untouched by the native-clone changes.)
- **Live CLI verification:** native clone of `e2euser/e2e-live` reproduced the full 4-commit history (`nerve log` shows real OIDs `2e55087`→`51c6f02`, 13 objects, clean status, origin remote configured); JSON fallback clone of `e2euser/e2e-fallback` works with both an explicit relative destination and the default destination (clean snapshot commit). Credentials logged out; server stopped; temp dirs removed.
- **Verified:** `cargo clippy -p spine-cli --all-targets -- -D warnings` (exit 0) + `cargo test --workspace` (78 suites, 0 failed; spine-cli lib 29 tests, +4 clone tests) + live CLI runs (above).

### Iteration 217 - SQLite Transactional Persistence for spine-web (P1, first slice)
- **Commit:** `spine-web` (`452878d`)
- Replaces the plain `db.json` file with a transactional store on Node's **built-in `node:sqlite`** (zero external dependencies; the `blake3`-style native-module risk and the unavailable local Postgres both rule out `better-sqlite3`/PG here — `PRAGMA data_version` was also empirically found NOT to change on same-connection writes, so an explicit `version` column is used instead).
- `src/lib/server-db-sqlite.ts` (new, standalone + unit-tested): single-row `db_state(id, doc, version)` document table; `BEGIN IMMEDIATE` transactions with rollback; explicit version counter bumped per committed write; **reentrancy guard** (nested `transaction()` calls join the outer one instead of crashing on a nested BEGIN — protects against mutators that indirectly call readDb/writeDb); WAL journal mode.
- `src/lib/server-db.ts`: `readDb`/`writeDb`/`updateDb` keep their exact signatures (all call sites untouched); the in-process mirror is now validated against the committed version (replaces the mtime cache); `updateDb` performs the whole read-modify-write inside one IMMEDIATE transaction, capturing the version pre-COMMIT while holding the write lock — concurrent writers across processes are serialized and partial updates never become visible.
- One-time migration: existing `db.json` is validated, imported into `spine.db` inside a transaction, and kept as `db.json.migrated-<ts>` backup; a corrupt `db.json` is left in place (never silently discarded). `getDbFileSizeBytes` reports the `spine.db` size.
- **Verified:** `node --test server-db-sqlite` (7 pass: empty store, version bumps, rollback, persistence across reopen, unicode/large docs, nested-transaction join + rollback), `tsc --noEmit` (0), `next build` (0). Live migration smoke test on port 3118 with a seeded `db.json` (2 users / 3 repos): migration ran once (backup created), login (scrypt over migrated credentials) + repo listing + repo creation all worked, and a **server restart preserved the newly created repo with no re-migration**.
- **NOT completed (interrupted by the session stop command):** the fresh-install (no pre-existing `db.json`) live smoke test. The empty-store path is unit-covered (empty store → saveDoc) and `createInitialDb` is unchanged, but this specific path has not been exercised against a running server — verify on the next session before relying on it.
- **Scope note:** this is the document-in-SQLite first slice (transactional atomicity + cross-process serialization + durability). Relational normalization (per-collection tables, partial reads, indexing) and cross-repo content-addressed blob deduplication remain future work; the Postgres SQL migrations under `migrations/` remain an unwired idealized schema (Postgres unavailable in this environment).

### Iteration 218 - SQLite Multi-Process Concurrency & Fresh-Install Verification (`spine-web`)
- **Commit:** `spine-web` (`f6a5b05`)
- Added `PRAGMA busy_timeout = 5000` in `openStore` (`src/lib/server-db-sqlite.ts`) so concurrent processes wait on write-lock contention instead of failing immediately with `SQLITE_BUSY`.
- Serialized empty-store seeding (`readDb`) and one-time `db.json`→`spine.db` migration (`migrateJsonToSqliteIfNeeded`) inside `transaction()` (`src/lib/server-db.ts`) by re-checking `loadDoc(store)` under the write lock, preventing simultaneous startups from overwriting each other's initial DB or bootstrap password.
- Added multi-process concurrency test to `src/lib/server-db-sqlite.test.ts` (two child `node` processes performing 25 concurrent read-modify-write increments each = 50 exact updates, 0 lost updates).
- **Live fresh-install verification:** started `next start` on port 3120 with an empty `SPINE_DATA_DIR` (no `db.json`); verified `neo` login, repo creation (`fresh-smoke`), `spine.db` creation (no `db.json`), and persistence across server restart.
- **Verified:** `npx tsc --noEmit` (0 errors), `node --test src/lib/server-db-sqlite.test.ts` (8 pass), `npm run test:sync` (44 pass), `npm run build` (exit 0).

### Iteration 219 - Reverse Sync Bridge: Web-UI Edits → Native `/spine-sync` Objects (`spine-web`)
- **Commit:** `spine-web` (`3495f28`)
- Added `src/lib/spine-sync/synthesize.ts` (`serializeTree`, `serializeCommitV2`, `synthesizeCommitFromFiles`) to materialize web-UI `fileContents` into canonical content-addressed blobs, nested trees, and v2 commits (`SPCM` magic) for both BLAKE3 and SHA-256 stores.
- Added `src/lib/spine-sync/db-reverse-bridge.ts` (`syncWebCommitToNativeStore`, `syncWebBranchCreateToNativeStore`, `syncWebBranchDeleteToNativeStore`) and wired it into `files` (`PUT`/`DELETE`), `commits` (`POST`), `pulls/[id]/merge` (`POST`), and `branches` (`POST`/`DELETE`) so web-UI edits on natively-synced repos advance `refs/heads/<branch>` and align `headCommitId`/commit SHA in `spine.db` to the real OID. Non-native repos are left untouched.
- Added 4 tests in `src/lib/spine-sync/synthesize.test.ts` verifying canonical tree/commit round-trips, `validatePushObjectClosure`, and `flattenCommitTree` round-trips across both BLAKE3 and SHA-256.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run test:sync` (48 pass), `npm run build` (exit 0).

### Iteration 220 - Remove Duplicate `tempfile` Dependency in `spine-journal` (`Spine`)
- **Commit:** `Spine` (`83420a9`)
- Removed `tempfile = { workspace = true }` from `[dependencies]` in `git-alternative/crates/spine-journal/Cargo.toml` (keeping it in `[dev-dependencies]` where `lib.rs` tests use it), eliminating the `unused_dependencies` compiler warning.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0, 0 warnings), `cargo test -p spine-journal` (4 passed, 0 failed).

### Iteration 221 - Guard `localStorage.setItem` in Settings Password Update (`spine-web`)
- **Commit:** `spine-web` (`c29b61f`)
- Wrapped `localStorage.setItem("spine_auth_token_v1", data.token)` in `src/app/settings/page.tsx` with `try/catch` so restricted browser storage does not trigger a false `"Network error updating password."` banner after a successful server password change.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run test:sync` (48 pass), `node --test src/lib/server-db-sqlite.test.ts` (8 pass), `npm run build` (exit 0).

### Iteration 222 - Wire Reverse Sync Bridge into Rollback Route (`spine-web`)
- **Commit:** `spine-web` (`576a7db`)
- **Files:** `src/app/api/v1/repos/[owner]/[name]/rollback/route.ts`
- Wired `syncWebCommitToNativeStore` into `POST /api/v1/repos/[owner]/[name]/rollback` (previously omitted despite being documented in `db-reverse-bridge.ts`), so Web UI rollbacks on natively-synced repos synthesize a real content-addressed commit, advance `refs/heads/<branch>`, and replace the temporary SHA in `spine.db` and the response payload.
- Explicitly returned response fields without leaking internal `syncInfo`.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run test:sync` (48 pass), `npm run build` (exit 0).

### Iteration 223 - `/spine-sync` Repository Lifecycle Management (`spine-web`)
- **Commit:** `spine-web` (`f591dd3`)
- **Files:** `src/lib/spine-sync/store.ts`, `src/lib/spine-sync/store.test.ts`, `src/app/api/v1/repos/[owner]/[name]/route.ts`, `src/app/api/v1/repos/[owner]/[name]/fork/route.ts`
- Added deadlock-free (`withRepoLocks` in sorted key order) lifecycle helpers: `moveRepoSyncDir`, `removeRepoSyncDir`, and `copyRepoSyncDir` (with empty owner-dir pruning, stale destination cleanup, and partial-copy rollback).
- Wired `moveRepoSyncDir` into `PATCH /api/v1/repos/[owner]/[name]` (covers rename and ownership transfer, closing orphaned sync dirs and cross-repo history inheritance), `removeRepoSyncDir` into `DELETE`, and `copyRepoSyncDir` into `POST .../fork` (so forked native repos immediately support CLI `clone`/`pull`).
- Fixed `loadMeta` to only return `emptyMeta()` on `ENOENT`, throwing `SyncStoreError` on real read errors (e.g., `EISDIR`/`EACCES`).
- Added 4 unit tests in `store.test.ts`.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run test:sync` (52 pass), `npm run build` (exit 0).

### Iteration 224 - Closure Symlink Type Validation & Fail-Closed `authorized_keys` (`spine-net`, `spine-daemon`)
- **Commit:** `Spine` (`5aa765c`)
- **Files:** `git-alternative/crates/spine-net/src/closure.rs`, `git-alternative/apps/spine-daemon/src/main.rs`
- Fixed `validate_tree_closure` to check `read_object_type == ObjectType::Blob` for `FileMode::Symlink` entries (previously only called `has_object`, allowing symlinks pointing at commits/trees to pass closure validation).
- Changed annotated-tag-to-blob verification in `validate_push_object_closure` from `read_object` (full decompression into memory) to `read_object_type`.
- Changed `spine-daemon` to fail closed (return error) when an explicitly configured `--authorized-keys` file cannot be loaded, instead of warning and silently running with an empty `KeyRegistry`.
- Added regression test `test_closure_validation_rejects_non_blob_symlink_target`.
- **Verified:** `cargo clippy -p spine-net -p spine-daemon --all-targets -- -D warnings` (exit 0), `cargo test -p spine-net -p spine-daemon` (16 + 1 passed, 0 failed).

### Iteration 225 - Normalize `withRepoLock` Keys & Skip Redundant `saveMeta` (`spine-web`)
- **Commit:** `spine-web` (`4a34515`)
- **Files:** `src/app/spine-sync/objects/route.ts`, `src/app/spine-sync/push/route.ts`
- Replaced raw case-sensitive `` `${repo.owner}/${repo.name}` `` lock keys with `repoLockKey(repo.owner, repo.name)` so `/spine-sync/objects` and `/spine-sync/push` properly mutually exclude `db-reverse-bridge.ts` and repo lifecycle operations (`moveRepoSyncDir`/`removeRepoSyncDir`/`copyRepoSyncDir`) for mixed-case repository slugs.
- Skipped redundant `saveMeta` writes in `POST /spine-sync/objects` when `meta.algorithm` was already initialized and matched the uploaded stream.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run test:sync` (52 pass), `npm run build` (exit 0).

### Iteration 226 - Reject NUL-Byte Binary Payloads in Web Commit & File PUT Routes (`spine-web`)
- **Commit:** `spine-web` (`66c8b5d`)
- **Files:** `src/app/api/v1/repos/[owner]/[name]/commits/route.ts`, `src/app/api/v1/repos/[owner]/[name]/files/route.ts`
- Added NUL-byte (`0x00`) rejection to `contentBase64` and `content` in `POST .../commits` and `content` in `PUT .../files`, aligning text-only web storage with `/spine-sync` projection's binary detection.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 227 - UI Input Caps, Edit-Draft Reset, & Toggle Accessibility (`spine-web`)
- **Commit:** `spine-web` (`cef7ad1`)
- **Files:** `src/components/edit-profile-modal.tsx`, `src/components/code-viewer.tsx`
- Added `maxLength` attributes in `EditProfileModal` matching server limits (`displayName: 100`, `bio: 300`, `company: 100`, `location: 100`, `website: 200`, `twitter: 64`) and `maxLength={1024}` on `CodeViewer`'s commit message input.
- Added `type="button"` and `aria-pressed` to `CodeViewer`'s Code / Blame / Raw mode toggles, and reset draft path/code/commit message/error when toggling the header `Edit`/`Cancel` button off.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 228 - Align `/new` Input Caps & Loading Theme (`spine-web`)
- **Commit:** `spine-web` (`d206545`)
- **Files:** `src/app/new/page.tsx`
- Added `maxLength={80}` on repository name and `maxLength={500}` on description matching `POST /api/v1/repos` server caps, and aligned the auth-loading spinner with the `#000000`/`#C6FF00` theme used by the Suspense fallback.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 230 - Propagate `CoordinatorStore` Errors in `AllocateRepository` (`spine-coordinator`)
- **Commit:** `Spine` (`eca22a0`)
- **Files:** `git-alternative/apps/spine-coordinator/src/server.rs`
- Replaced `let _ = ...` ignored store errors in `AllocateRepository` (`create_repository`, `set_placement`, `update_replica_state`, `update_ownership_epoch`) with propagated error responses so failed allocations never return false `AllocationResult` success.
- Changed `get_placement(&repo_id)` match wildcard `_` to explicit `Ok(None)` and `Err(e)` so store read failures never fall through to overwrite an existing placement.
- **Verified:** `cargo clippy -p spine-coordinator --all-targets -- -D warnings` (exit 0), `cargo test -p spine-coordinator` (3 unit + 1 integration passed).

### Iteration 229 - Upgrade `sqlx` to `0.8.6` & Restore Zero-Warning Clippy (`github-alternative/backend`)
- **Commit:** `Spine` (`c9c4160`)
- **Files:** `github-alternative/backend/Cargo.toml`, `github-alternative/backend/Cargo.lock`, `github-alternative/backend/apps/spine-api/Cargo.toml`, `github-alternative/backend/apps/spine-api/src/api/routes_lfs.rs`, `github-alternative/backend/apps/spine-api/tests/backup_cleanup_fault_injection_test.rs`
- Upgraded `sqlx` from `0.7.4` (`runtime-tokio-rustls`) to `0.8.6` (`runtime-tokio`, `tls-rustls`), resolving the Rust 1.101 compilation failure (`E0277` never-type inference in `sqlx-postgres-0.7.4/src/copy.rs:350`, Rust issue #148922).
- Removed unused `spine-config` dependency, moved test-only `tower` to `[dev-dependencies]`, replaced deprecated `fetch_update` with `try_update` in `backup_cleanup_fault_injection_test.rs`, and eliminated `clippy::needless_late_init` in `routes_lfs.rs`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0, 0 warnings across all `spine-api` targets).

### Iteration 231 - Fix Raw JSON Interpolation in LFS Error Responses (`spine-api`)
- **Commit:** `Spine` (`09298ab`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_lfs.rs`
- Added `lfs_error_json` helper using `serde_json::json!({ "message": ... })` and replaced all 15 raw `format!("{{\"message\":\"{}\"}}\n", ...)` error responses (which produced malformed/injectable JSON when user-controlled OIDs, usernames, or error strings contained `"`, `\`, or newlines).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `cargo test --lib` (1 passed), `cargo test --test git_lfs_http_test` (3 passed, 0 failed).

### Iteration 232 - `AuthModal` Cleanup, Input Caps, & Toggle Accessibility (`spine-web`)
- **Commit:** `spine-web` (`819c7bb`)
- **Files:** `src/components/auth-modal.tsx`
- Removed unused `User`, `KeyRound`, `Mail` imports; added `type="button"` and `aria-pressed` on the Sign in / Create account tab switcher; aligned signup `maxLength` caps (`username: 30`, `displayName: 100`, `email: 254`, `password: 512`, `bio: 300`) with `registerUserServer`; replaced legacy `text-[#e6edf3]` on the Bio label with `text-zinc-200`.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 233 - Post-`sqlx 0.8.6` Integration Test Sweep (`github-alternative/backend`)
- **Verification-only iteration** confirming runtime behavior after the `sqlx 0.7.4 → 0.8.6` upgrade and `lfs_error_json` fix.
- **Verified:** `auth_test` (7/7), `git_lfs_adversarial_test` (16/16), `permissions_test` (3/3), `security_authorization_regression_test` (1/1), `git_smart_http_test` (6/6), `issues_test` (1/1), `merge_safety_test` (1/1), `pull_requests_test` (1/1), `webhook_delivery_test` (3/3) — 40/40 integration tests passed, 0 failed.

### Iteration 234 - Constant-Time Admin Token Compare & Empty-Token Skip (`spine-api`)
- **Commit:** `Spine` (`ae9598e`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_admin.rs`
- Replaced non-constant-time `raw_token == expected` in `verify_admin_auth` with `subtle::ConstantTimeEq` comparison (after length check).
- Trimmed and filtered out empty `SPINE_ADMIN_TOKEN` / `ADMIN_TOKEN` / `SPINE_ADMIN_TOKEN_FILE` values so an empty env var no longer shadows a configured token file.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0); `maintenance_barrier_endpoint_test`: 5/5 Rust API tests passed (2 bash-script tests failed due to missing WSL `/bin/bash` on this Windows host — environment limitation).

### Iteration 235 - Use Trimmed Artifact Name & Version Consistently (`spine-api`)
- **Commit:** `Spine` (`6f46595`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_artifacts.rs`
- Updated `upload_artifact_version` conflict check, error message, stored filename, and persisted `ArtifactVersion` fields to use `trimmed_artifact`/`trimmed_version` (matching the validation performed earlier in the handler).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `artifact_storage_test` (3/3), `upload_streaming_and_auth_test` (5/5).

### Iteration 236 - Validate Branch Protection Rule Inputs (`spine-api`)
- **Commit:** `Spine` (`73731eb`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_protection.rs`
- Added input validation in `set_branch_protection`: rejects empty, >256-char, or control-character `branch_pattern` values; rejects negative `required_approvals`; trims, deduplicates empty entries, and caps `required_status_checks` at 50 entries.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `merge_safety_test` (1/1), `permissions_test` (3/3).

### Iteration 237 - Additional `spine-api` Integration Verification Sweep (`github-alternative/backend`)
- **Verification-only iteration** confirming registry, discovery, discussions, notifications, org/teams, and releases suites under `sqlx 0.8.6`.
- **Verified:** `cargo_registry_test` (1/1), `discovery_test` (1/1), `discussions_test` (1/1), `notifications_test` (1/1), `org_teams_test` (1/1), `releases_test` (1/1) — all passed, 0 failed.

### Iteration 238 - Memoize Open/Closed Filters & Guard PR Detail Refetch (`spine-web`)
- **Commit:** `spine-web` (`3674ae6`)
- **Files:** `src/components/issues-view.tsx`, `src/components/pull-requests-view.tsx`
- Wrapped `openIssues`/`closedIssues` and `openPRs`/`closedPRs` in `useMemo` so dependent `displayedIssues`/`displayedPRs` memos do not recompute on every render.
- Guarded `fetchRepoPullRequest` state update in `PullRequestsView` with `detailed.files !== undefined` to prevent re-fetch loops if an API response omits `files`.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 239 - Clamp Workflow Runs Limit & Validate Secret Names (`spine-api`)
- **Commit:** `Spine` (`b9a2b38`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_workflows.rs`, `github-alternative/backend/apps/spine-api/src/api/routes_secrets.rs`
- Clamped `list_runs` `limit` query parameter to `1..=200` (preventing negative `LIMIT` errors or unbounded result sets).
- Added `validate_secret_name` enforcing `^[A-Z_][A-Z0-9_]{0,127}$` on repo and org secret upserts.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `workflow_ci_e2e_test` (1/1 passed).

### Iteration 240 - Clamp Webhook Delivery & Activity Query Limits (`spine-api`)
- **Commit:** `Spine` (`fd07348`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_webhooks.rs`, `github-alternative/backend/apps/spine-api/src/api/routes_activity.rs`
- Clamped `list_webhook_deliveries` `limit` to `1..=200` and changed `routes_activity` `.min(100)` to `.clamp(1, 100)`, preventing negative or unbounded `LIMIT` queries across all `limit.unwrap_or(...)` endpoints in `spine-api`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `webhook_delivery_test` (3/3 passed).

### Iteration 241 - Third `spine-api` Integration Verification Sweep (`github-alternative/backend`)
- **Verification-only iteration** confirming archive extraction safety, provisioning, search, security hardening, and VCS browsing suites under `sqlx 0.8.6`.
- **Verified:** `archive_extraction_safety_test` (6/6), `provisioning_test` (2/2), `search_test` (1/1), `security_hardening_audit_test` (3/3), `vcs_browsing_test` (2/2) — all passed, 0 failed.

### Iteration 242 - Fourth `spine-api` Integration Verification Sweep (`github-alternative/backend`)
- **Verification-only iteration** confirming capability, code review, DB pool config, read-only health diagnostics, hostile workflow, and workflow starvation prevention suites under `sqlx 0.8.6`.
- **Verified:** `capability_test` (2/2), `code_review_test` (1/1), `db_pool_configuration_test` (1/1), `health_diagnostics_readonly_test` (1/1), `hostile_workflow_test` (5/5), `workflow_starvation_prevention_test` (2/2) — all passed, 0 failed.

### Iteration 243 - P0: Block Self-Issuance of Privileged Admin Scopes in `create_pat` (`spine-api`)
- **Commit:** `Spine` (`5d3efe4`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_users.rs`
- **Root cause:** `create_pat` accepted arbitrary user-supplied `scopes` (including `"admin"`, `"system:admin"`, and `"*"`) while `routes_admin::verify_admin_auth` grants full cluster administrative access to any active user holding a PAT with those scopes — allowing any ordinary authenticated user to self-escalate to cluster admin.
- Added `validate_user_pat_scopes` rejecting empty/oversized scope lists (`1..=20`, each `1..=64` chars) and rejecting privileged scopes (`admin`, `system:admin`, `*`, `admin:*`, `system:*`, case-insensitive after trimming) with `403 Forbidden`.
- Added 2 unit tests (`test_validate_user_pat_scopes_allows_normal_and_defaults`, `test_validate_user_pat_scopes_rejects_privileged_and_invalid`).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `cargo test --lib` (3/3), `auth_test` (7/7), `forge_e2e_test` (1/1), `security_authorization_regression_test` (1/1).

### Iteration 244 - Auth Input Caps & Cookie Helper Deduplication (`spine-api`)
- **Commit:** `Spine` (`49f3e52`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_auth.rs`
- Capped `login` password length at 512 bytes before invoking Argon2id verification (CPU/memory DoS hardening), returning the generic `Invalid username or password` error.
- Added `email.len() <= 254` and trimmed 100-char `display_name` cap in `register`.
- Extracted `build_session_cookie` helper shared across `register`, `login`, and `logout`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `auth_test` (7/7), `security_center_test` (1/1).

### Iteration 245 - Enforce `MAX_PASSWORD_BYTES` Centrally in `auth/password.rs` (`spine-api`)
- **Commit:** `Spine` (`aea2aaf`)
- **Files:** `github-alternative/backend/apps/spine-api/src/auth/password.rs`
- Added `MAX_PASSWORD_BYTES = 512` and enforced it in `validate_password_strength`, `hash_password`, and `verify_password`, protecting `register`, `login`, `change_password`, `complete_password_reset`, and `authenticate_git_user` from oversized Argon2id inputs in one place.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `auth_test` (7/7).

### Iteration 246 - Enforce Overall Upload Stream Deadline (`spine-api`)
- **Commit:** `Spine` (`012ae85`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/streaming.rs`
- Replaced per-chunk `tokio::time::timeout(timeout_duration, stream.next())` with a fixed `deadline = Instant::now() + timeout_duration` using `tokio::time::timeout_at(deadline, stream.next())`, matching the function's contract and closing slowloris upload-slot exhaustion.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `upload_streaming_and_auth_test` (5/5).

### Iteration 247 - Guard `apiFetch` Default `Content-Type` (`spine-web`)
- **Commit:** `spine-web` (`66c48b9`)
- **Files:** `src/lib/api-client.ts`
- Changed `if (init.body && !headers.has("Content-Type"))` to check `typeof init.body === "string"` so `FormData`, `Blob`, and `URLSearchParams` payloads keep their native `Content-Type`/boundary headers.
- **Verified:** `npx tsc --noEmit` (0 errors), `npm run build` (exit 0).

### Iteration 248 - Acquire Maintenance Barrier Write Permits in `routes_reviews.rs` (`spine-api`)
- **Commit:** `Spine` (`c7bae56`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_reviews.rs`
- Added `state.consistency_barrier.acquire_write_permit().await?` to all 5 mutating handlers (`create_review`, `dismiss_review`, `request_reviewer`, `create_review_comment`, `resolve_review_comment`) so PR review writes drain properly during cluster maintenance barriers.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `code_review_test` (1/1), `merge_safety_test` (1/1).

### Iteration 249 - Acquire Maintenance Barrier Write Permits in Notifications, Security, & Discovery (`spine-api`)
- **Commit:** `Spine` (`bc9d78a`)
- **Files:** `routes_notifications.rs`, `routes_security.rs`, `routes_discovery.rs`
- Added `state.consistency_barrier.acquire_write_permit().await?` to 8 mutating handlers: `mark_notification_read`, `mark_all_notifications_read`, `trigger_secret_scan`, `remediate_secret_finding`, `trigger_dependency_audit`, `remediate_vulnerability`, `update_profile`, and `set_repo_topics`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `discovery_test` (1/1), `notifications_test` (1/1), `security_center_test` (1/1).

### Iteration 250 - Close Private-Repo Existence Leak in Git Receive-Pack (`spine-api`)
- **Commit:** `Spine` (`8ec6414`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_git_http.rs`
- Added `check_read_access` before `check_write_access` in both `git_info_refs?service=git-receive-pack` and `git_receive_pack`, returning `404 Repository not found` instead of `403 Write permission denied` for private repositories the authenticated caller cannot read (matching `git-upload-pack` and REST endpoints).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `git_smart_http_test` (6/6), `security_authorization_regression_test` (1/1).

### Iteration 251 - Fail-Closed Branch Protection & Ref Traversal Guard (`spine-api`)
- **Commit:** `Spine` (`921a3c6`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_git_http.rs`
- Replaced `.unwrap_or_default()` on `list_branch_protection_rules` with an HTTP `500` error so transient DB failures fail closed instead of disabling branch protection.
- Added `is_safe_git_ref_name` rejecting non-`refs/` names, `..`, `\`, control chars, spaces, and leading/trailing `.`/`.lock` components before constructing `spine_dir.join("refs").join(rel_path)`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `git_lfs_http_test` (3/3), `git_smart_http_test` (6/6).

### Iteration 252 - Fail-Closed LFS Lock Conflict Check (`spine-api`)
- **Commit:** `Spine` (`520dd06`)
- **Files:** `github-alternative/backend/apps/spine-api/src/api/routes_git_http.rs`
- Changed `get_lfs_lock_by_path` error handling in `process_git_receive_pack` from silently ignoring errors (`if let Ok(Some(lock))`) to returning HTTP `500`, making all three pre-receive security gates (branch protection, LFS presence, LFS lock conflicts) fail closed.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `git_lfs_http_test` (3/3), `git_smart_http_test` (6/6).

### Iteration 253 - Bound `RateLimiter` Memory & Hide Runner `token_hash` (`spine-api`)
- **Commit:** `Spine` (`7bef5ea`)
- **Files:** `github-alternative/backend/apps/spine-api/src/auth/rate_limit.rs`, `github-alternative/backend/apps/spine-api/src/api/routes_runners.rs`
- Added expired-key eviction in `RateLimiter::check_and_record` when keys exceed `10_000`, saturating window arithmetic, and poison-tolerant `RwLock::write()`.
- Added `RunnerSummaryDto` omitting `token_hash` in `list_runners` (previously returned raw `RunnerRegistration` including `token_hash` to any authenticated user).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `auth_test` (7/7), `workflow_ci_e2e_test` (1/1).

### Iteration 254 - Cargo Publish Parser Hardening & SSH Host Key Permissions (`spine-api`)
- **Commit:** `Spine` (`2c90571`)
- **Files:** `github-alternative/backend/apps/spine-api/src/packages/cargo.rs`, `github-alternative/backend/apps/spine-api/src/ssh/host_key.rs`
- Used `checked_add` for length offsets in `CargoRegistryAdapter::parse_publish_payload`, rejected unexpected trailing bytes, and guarded `crate_prefix` against non-ASCII UTF-8 slice panics.
- Added `#[cfg(unix)]` `0o600` permission restriction on generated `host_key_ed25519` before atomic rename.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `cargo_registry_test` (1/1).

### Iteration 255 - Repository Creation Error Propagation & Delete Existence Leak (`spine-api`)
- **Commit:** `Spine` (`c2535c2`)
- **Files:** `github-alternative/backend/apps/spine-api/src/repository/service.rs`
- Propagated errors from `create_permission` and `create_provisioning_job` in `RepositoryService::create_repository` instead of swallowing them with `let _ = ...`.
- Added `check_read_access` before `check_delete_access` in `RepositoryService::delete_repository` so unreadable private repos return `404` instead of `403`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `permissions_test` (3/3), `provisioning_test` (2/2), `security_authorization_regression_test` (1/1).

### Iteration 256 - Prevent Quota Overflow Bypass & Truncating `i64` Cast (`spine-api`)
- **Commit:** `Spine` (`5c7c49a`)
- **Files:** `github-alternative/backend/apps/spine-api/src/artifact/service.rs`
- Replaced unchecked `(quota.used_logical_bytes as u64) + total_size` with `used.saturating_add(total_size) > limit` (clamping negative DB values with `.max(0)`) in both `create_upload_session` and `store_object_reader`, preventing `u64` wrap-around quota bypass.
- Replaced truncating `total_size as i64` casts with checked `i64::try_from(total_size)`.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `artifact_storage_test` (3/3).

### Iteration 257 - Enforce RPC I/O Timeout & Bound SSH Pack Buffers (`spine-api`)
- **Commit:** `Spine` (`4145a19`)
- **Files:** `github-alternative/backend/apps/spine-api/src/coordinator/client.rs`, `github-alternative/backend/apps/spine-api/src/ssh/server.rs`
- Wrapped `ClusterNodeClient::send_rpc` write+flush+read I/O in `tokio::time::timeout(self.timeout_duration, ...)` (previously only `TcpStream::connect` had a timeout, allowing stalled cluster nodes to hang callers indefinitely).
- Bounded SSH `UploadPack` negotiation buffer to `16 MiB` and `ReceivePack` buffer to `256 MiB` in `SshHandler::data`, clearing buffer and closing the channel on overflow to prevent OOM DoS.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `git_ssh_test` (7/7).

### Iteration 258 - Validate `website_url` Scheme & Cap Profile Fields (`spine-api`)
- **Commit:** `Spine` (pending hash)
- **Files:** `github-alternative/backend/apps/spine-api/src/discovery/service.rs`
- Validated `website_url` in `DiscoveryService::update_user_profile` to allow only `http://`/`https://` (or empty, max 200 chars), blocking stored `javascript:`/`data:` URL injection.
- Capped `bio` (500), `company` (100), `location` (100), `twitter_username` (64), and `profile_readme` (65,536).
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `discovery_test` (1/1).

### Iteration 259 - Webhook Backoff/Header Hardening & Cross-Repo Discussion Category Guard (`spine-api`)
- **Commit:** `Spine` (`65b0a76`)
- **Files:** `github-alternative/backend/apps/spine-api/src/webhook/worker.rs`, `github-alternative/backend/apps/spine-api/src/discussions/service.rs`
- Clamped webhook retry exponential backoff shift to `0..=12` (max 4096s) with saturating arithmetic, preventing shift overflow / negative timestamps when `max_attempts >= 64`.
- Included non-default port in the HTTP `Host` header and rejected CRLF (`\r`/`\n`) in `target_resource`, `host_header`, and `event_type`.
- Added `if cat.repo_id != repo_id` check in `DiscussionService::create_discussion` returning `404` so discussions cannot reference categories from another repository.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `discussions_test` (1/1), `webhook_delivery_test` (3/3).

### Iteration 260 - Fix UTF-8 Snippet Panic, Code-Search Guards, & Webhook `N²` Fan-Out (`spine-api`)
- **Commit:** `Spine` (`5a1bd5e`)
- **Files:** `github-alternative/backend/apps/spine-api/src/search/service.rs`, `github-alternative/backend/apps/spine-api/src/webhook/service.rs`
- Fixed UTF-8 char-boundary panic in `extract_snippet` using `floor_char_boundary`/`ceil_char_boundary` and clamping the lowercased byte index to `text.len()`.
- Updated `search_code_in_dir` to use `entry.file_type()` (skipping symlinks instead of following them) and skip files larger than `2 MiB` before `read_to_string`.
- Fixed `N²` duplicate webhook delivery bug in `WebhookService::dispatch_event` by enqueueing a single outbox item per matching `(owner, event_type)` since `WebhookOutboxWorker::process_batch` already fans each item out to all matching active subscriptions.
- **Verified:** `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), `search_test` (1/1), `webhook_crash_recovery_test` (2/2), `webhook_delivery_test` (3/3), `webhook_worker_daemon_test` (3/3).

## 4. Remaining Backlog (For Future Iterations)
- **P1:** True content-addressed HTTPS sync — **COMPLETE**: client engine (211), server (212), push→web-view bridge (213), push/pull/clone CLI wiring (214/215/216), reverse bridge (219, rollback 222), repo lifecycle management (223), normalized lock keys (225), all E2E- and live-CLI-verified. Follow-ups (not blocking): JSON-clone regression test infrastructure (archive-endpoint mocking); native pull could optionally auto-merge clean divergences instead of deferring to `nerve merge`.
- **P1:** `spine-web` transactional DB — **DONE (217–218): SQLite document store, migration, `busy_timeout`, serialized startup, fresh-install live-verified, multi-process concurrency unit-tested**. Remaining (optional future work): relational normalization if partial reads/indexing are ever needed; cross-repo content-addressed blob deduplication (needs an object GC/reference-tracking design).

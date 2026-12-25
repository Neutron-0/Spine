# Autonomous Engineering Log — Spine & Spine-Web

## 1. Project Understanding
- **Workspace 1 (`D:\Vault\Spine`):** Rust-native Git alternative (`git-alternative/`) with content-addressed object store (`spine-object-store`), linear-space diff (`spine-diff`), history/blame/bisect (`spine-history`), worktree/stash (`spine-worktree`), 3-way merge (`spine-merge`), QUIC/TCP+TLS pack protocol (`spine-net`), and the `nerve` / `spine` CLI (`apps/spine-cli`).
- **Workspace 2 (`D:\Vault\spine-web`):** Next.js 16 distributed Git forge UI + REST API (`/api/v1/*`) backing repositories, branches, issues, PRs, notifications, tokens, and `nerve` CLI HTTPS sync.

## 2. Baseline (2026-12-25)
- `D:\Vault\spine-web`: `npx tsc --noEmit` — PASS (0 errors).
- `D:\Vault\Spine\git-alternative`: `cargo test --workspace` — 2 failures in `apps/spine-cli/tests/merge_test.rs` (`test_conflict_resolution_with_legitimate_conflict_marker_content`, `test_conflicted_merge_abort_and_continue`), both asserting `ok == true` on conflicted merge while `Commands::Merge` exits `1` (standard Git behavior). All other workspace crates & tests passed.

## 3. Prioritized Backlog

### Iteration 1 (Active) — P0 Broken Core Workflows
- [ ] **1.1** Fix `merge_test.rs` conflict exit-code assertions, detached `HEAD` merge ref updates, and `merge --abort` cleanup of `theirs`-added files (`apps/spine-cli/src/lib.rs`, `tests/merge_test.rs`).
- [ ] **1.2** Fix `capability` route 403 for `"read"` operations (`spine-web/.../capability/route.ts`), implement `nerve fetch` over HTTPS, strip `.git` in `parse_forge_remote`, use actual `defaultBranch` in `cmd_repo_clone`, and check branch-creation status + `--force` in `cmd_forge_push` (`apps/spine-cli/src/ops_forge.rs`, `lib.rs`).
- [ ] **1.3** Fix `spine-web` branch switching when `defaultBranch !== "main"`, branch creation prefix blocking, `isStarred` desync on direct repo navigation, comment/commit-message length caps, and Markdown link/image/formatting rendering (`repo-view.tsx`, `repo-store.ts`, `issues/[id]`, `pulls/[id]`, `files`).

### Iteration 2 (Queued) — Linked Worktrees, CLI Ergonomics, & Binary/Path Safety
- [ ] Use `get_repo_context()` (`primary_spine_dir`) across `Branch`, `Switch`, `Merge`, `Fetch`, `Push`, `Pull`, `Remote`, `Config`, `Log`, `Show`, `Diff`, `Undo`, `Redo`.
- [ ] Add `nerve branch <name>`, `-d/-D`, `-a`, `nerve switch -c <name> <start>` / `--detach`, `nerve log <rev> --oneline --all`.
- [ ] Fix `nerve diff <rev_a> <rev_b>` binary guard, unstaged `nerve diff --stat`, `compute_blame` binary guard, and Windows drive-letter case-insensitive `strip_prefix`.
- [ ] Fix `stash apply`/`pop` dirty-worktree check & 3-way merge.

### Iteration 3 (Queued) — `spine-web` PR Diffs, File Upload/Rename, & DB Reliability
- [ ] Fix PR diff (`attachPullDiffFiles`) to diff against merge-base / `srcTouchedPaths` instead of false deletions when `main` advances.
- [ ] Add file upload, rename/move, and URL deep-linking (`?path=&file=`) in `repo-view.tsx`.
- [ ] Add async write serialization / error propagation in `server-db.ts` `updateDb` / `writeDb` and accurate commit counts for `ContributionGraph`.

## 4. Iteration History
- **Current Iteration:** Iteration 1 (Investigate -> Plan -> Implement -> Test -> Review).

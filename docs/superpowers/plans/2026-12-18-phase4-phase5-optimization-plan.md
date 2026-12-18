# Phase 4 & Phase 5 Optimization & Correctness Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate the highest-impact performance bottlenecks, algorithmic scaling limits, and correctness gaps across the Spine Core Engine (`crates/`), `nerve` CLI (`apps/spine-cli`), and `spine-web` (`D:\Vault\spine-web`).

**Architecture:**
- **Phase 4 (Rust Core + `nerve` CLI):** Reuse thread-local Zstd contexts, buffer `PackWriter`, make `verify_integrity` single-pass, append packs without full `reload()`, replace quadratic DAG traversals in `spine-history` with linear-time algorithms, fix $O(D^2)$ tree building in `spine-worktree`, pre-hash lines in `spine-diff`, deduplicate `nerve`/`spine` binary compilation + TLS stacks, fix `nerve diff <rev>`, packed short-hash resolution, and `nerve pull` deletion/branch tracking.
- **Phase 5 (`spine-web`):** Add `Map`/`Set` in-memory indexes in `server-db.ts`/`server-auth.ts`, return `openIssuesCount`/`openPullsCount` on `GET /api/v1/repos/[owner]/[name]`, strip redundant cross-branch `fileContents`/`commits` from `toPublicRepoItem`, add `ETag`/`304` and pagination on list endpoints, lazy-load heavy `repo-view.tsx` subviews, and memoize `explore`/`home-feed` lookups.

**Tech Stack:** Rust (`zstd`, `rayon`, `blake3`, `reqwest` with `rustls-tls`), TypeScript, Next.js 16 (App Router + Turbopack).

## Global Constraints
- Preserve all existing public APIs and test compatibility (`cargo test` across core crates + `cli_e2e_test`, `npx tsc --noEmit`, `npm run build`).
- Never break Windows path normalization or atomic file replacement semantics.
- Maintain strict authorization checks (`canAccessRepo`, `canWriteRepo`, `isArchived`, `protectedBranches`) on all web routes.

## Review Focus
1. **Empty/single-commit & criss-cross DAGs** in `find_merge_bases` and `find_bisect_midpoint` (must return identical maximal LCA sets and valid bisect midpoints).
2. **`PackReader::verify_integrity` single-pass rewrite** must still catch both cumulative trailer corruption and per-record payload/hash mismatches.
3. **`nerve diff <rev>` & `nerve pull` deletion tracking** must never delete `.spine/` or untracked local files, and must handle deleted tracked files cleanly.
4. **Slimmed `toPublicRepoItem` (`branches` metadata)** must not break branch-switcher dropdowns or file/commit viewing in `repo-view.tsx`.
5. **In-memory `Map`/`Set` DB caches** must invalidate deterministically on `writeDb()` and `readDb(true)` so mutations are never stale.

---

## Phase 4: Spine Core Engine & Nerve CLI

### Task 4.1: `spine-object-store` — Zstd Context Reuse, Buffered `PackWriter`, Single-Pass `verify_integrity`, and `register_pack` Append

**Files:**
- Modify: `crates/spine-object-store/src/lib.rs:130-186`
- Modify: `crates/spine-object-store/src/pack.rs:52-75, 115-160, 295-368`
- Modify: `crates/spine-object-store/src/composite.rs:113-145`

- [ ] Add thread-local `zstd::bulk::Compressor` / `zstd::bulk::Decompressor` helpers in `crates/spine-object-store/src/lib.rs` (with fallback for large payloads) and use them in `FileSystemObjectStore::write_object` / `read_object` and `PackWriter::append_object` / `PackReader::read_object_at`.
- [ ] Wrap `PackWriter.file` in `std::io::BufWriter<File>` (`with_capacity(256 * 1024)`), flushing before `sync_all()` in `finish()`.
- [ ] Rewrite `PackReader::verify_integrity` to stream the packfile sequentially once via `BufReader`, computing the cumulative BLAKE3 hash and verifying every record header + payload inline without double-reading or double-seeking.
- [ ] Update `CompositeObjectStore::register_pack` to open and push the new `ActivePack` directly onto `self.packs` instead of calling `self.reload()`.
- [ ] Run `cargo test -p spine-object-store` and verify all 7 tests pass.

### Task 4.2: `spine-history` — Linear-Time `find_merge_bases` & `find_bisect_midpoint`

**Files:**
- Modify: `crates/spine-history/src/lib.rs:145-192, 307-361`

- [ ] Replace `find_merge_bases` with a 2-pass algorithm: collect `ancestors_a` and `ancestors_b` once, intersect to `common_set`, mark parents of every node in `common_set` as `dominated`, and return nodes in `common_set` not in `dominated` (zero $O(K^2)$ `is_ancestor` calls).
- [ ] Replace `find_bisect_midpoint` with a single subgraph topological DP/count pass over `candidates`: compute each candidate's reachable ancestor count within `candidates` once without calling `get_all_ancestors` in a loop.
- [ ] Add unit tests in `spine-history` for criss-cross merge bases and multi-commit bisect midpoint accuracy.
- [ ] Run `cargo test -p spine-history` and verify all tests pass.

### Task 4.3: `spine-worktree`, `spine-diff`, & `spine-index` Algorithmic & Allocation Fixes

**Files:**
- Modify: `crates/spine-worktree/src/lib.rs:120-136, 523-601`
- Modify: `crates/spine-diff/src/lib.rs:45-84, 227-296`
- Modify: `crates/spine-index/src/lib.rs:109-135, 188-257`

- [ ] In `IgnoreRules::is_ignored`, check directory prefix match without `format!("{}/", ...)` heap allocation.
- [ ] In `write_index_to_tree`, index completed subtrees by parent directory in a `HashMap<String, Vec<TreeEntry>>` for $O(D)$ complexity.
- [ ] In `spine-diff`: replace `compare_trees` with a two-pointer sorted merge over `BTreeMap` iterators (no `.sort_by`), and reuse scratch `Vec<isize>` buffers in `myers_diff_slice` / `find_middle_snake`.
- [ ] In `spine-index`: pre-allocate `Vec::with_capacity` in `serialize`, remove extra `.to_vec()` in `deserialize`, and use `spine_core::atomic_replace_file` in `save_to_file`.
- [ ] Run `cargo test -p spine-worktree -p spine-diff -p spine-index`.

### Task 4.4: `nerve` CLI — Deduplicated Binary Targets, `rustls-tls`, `diff <rev>`, Packed Short-Hash Lookup, & `pull`/`push` Fixes

**Files:**
- Modify: `apps/spine-cli/Cargo.toml:8-15, 57`
- Create: `apps/spine-cli/src/lib.rs` (or move `main()` entrypoint to thin `src/bin/nerve.rs` and `src/bin/spine.rs` calling `spine_cli::cli_main()`)
- Modify: `apps/spine-cli/src/main.rs:987-1007, 1957-2085, 3339-3355`
- Modify: `apps/spine-cli/src/ops_forge.rs:456-479, 624-839`

- [ ] Extract `src/lib.rs` with `pub async fn cli_main() -> Result<()>` and point `[[bin]] name = "nerve"` (`src/bin/nerve.rs`) and `[[bin]] name = "spine"` (`src/bin/spine.rs`) to it so `spine-cli` compiles once instead of twice; switch `reqwest` to `rustls-tls`.
- [ ] Fix `Commands::Diff` to handle `Some(rev_a)` (`rev_b = None`) by diffing `rev_a` against the working tree (or index if `--staged`), and handle `unstaged_deleted` + `--stat` in the working-tree diff branch.
- [ ] Fix `resolve_commit_ref_advanced` short-hash lookup to query `store.list_objects()` (including packed objects) instead of only `loose_store()`.
- [ ] Fix `cmd_forge_pull` to update the requested `branch` ref (not hardcoded `main`), update `refs/remotes/origin/<branch>`, and remove tracked files deleted on the remote.
- [ ] Fix `cmd_forge_push` to pass `force` / `force_with_lease` and increase transfer timeout to 300s.
- [ ] Run `cargo test -p spine-cli --test cli_e2e_test` and `cargo build --release -p spine-cli --bin nerve`.

---

## Phase 5: `spine-web` Scalability & Frontend Performance

### Task 5.1: `server-db.ts` & `server-auth.ts` — In-Memory `Map`/`Set` Indexes & Badge Counts

**Files:**
- Modify: `D:\Vault\spine-web\src\lib\server-db.ts:313-397, 537-585`
- Modify: `D:\Vault\spine-web\src\lib\server-auth.ts:103-120, 208-226`
- Modify: `D:\Vault\spine-web\src\app\api\v1\repos\[owner]\[name]\route.ts:20-47`

- [ ] Build a cached `DbIndex` (`usersByUsername`, `reposBySlug`, `tokensByHash`, `revokedTokenSet`, `openCountsByRepo`) on `globalThis`, invalidated on `writeDb()` and `readDb(true)`.
- [ ] Use `DbIndex` in `server-auth.ts` (`verifyToken`) and `GET /api/v1/repos/[owner]/[name]` for $O(1)$ lookups.
- [ ] Include `openIssuesCount` and `openPullsCount` in `toPublicRepoItem` / `GET /api/v1/repos/[owner]/[name]` so tab badges are accurate on initial load.

### Task 5.2: API Payload Slimming, `ETag` Caching, & Pagination

**Files:**
- Modify: `D:\Vault\spine-web\src\lib\server-db.ts:537-585`
- Modify: `D:\Vault\spine-web\src\app\api\v1\repos\[owner]\[name]\route.ts:11-47`
- Modify: `D:\Vault\spine-web\src\app\api\v1\repos\[owner]\[name]\archive\route.ts:10-30, 120-135`
- Modify: `D:\Vault\spine-web\src\app\api\v1\repos\route.ts:41-66`
- Modify: `D:\Vault\spine-web\src\app\api\v1\activity\route.ts:5-20`

- [ ] In `toPublicRepoItem`, return lightweight branch metadata (`{ name, headCommitId }`) in `branches` instead of duplicating full `fileContents` and `commits` for every inactive branch.
- [ ] Add `ETag` + `If-None-Match` (`304 Not Modified`) to `GET /api/v1/repos/[owner]/[name]` and `/archive`.
- [ ] Add optional `?limit=` / `?offset=` pagination to `GET /api/v1/repos` and `GET /api/v1/activity` (preserving full array default if omitted so existing callers keep working).

### Task 5.3: Frontend Splitting & Render Optimization

**Files:**
- Modify: `D:\Vault\spine-web\src\app\repo\[owner]\[name]\repo-view.tsx:6, 53-57, 425-430`
- Modify: `D:\Vault\spine-web\src\app\explore\page.tsx:150-170`
- Modify: `D:\Vault\spine-web\src\components\home-feed.tsx:125-145`

- [ ] Remove unused `framer-motion` import in `repo-view.tsx`.
- [ ] Dynamically import `IssuesView`, `PullRequestsView`, `CommitDiffView`, and `FileSearchModal` in `repo-view.tsx` via `next/dynamic(..., { ssr: false })`.
- [ ] Use `repo.openIssuesCount` / `repo.openPullsCount` fallback in `repo-view.tsx` until `issues`/`pulls` tabs are loaded.
- [ ] Memoize language counts in `explore/page.tsx` in a single `O(R)` pass and index `allRepos` by `owner/name` `Map` in `home-feed.tsx`.
- [ ] Run `npx tsc --noEmit` and `npm run build` in `D:\Vault\spine-web`.

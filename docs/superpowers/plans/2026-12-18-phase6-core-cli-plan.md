# Phase 6 Implementation Plan — Core Engine & Nerve CLI

> **For agentic workers:** Implementing Phase 6 tasks in order, running `cargo test` after completion.

**Goal:** Eliminate pack read lock serialization, eliminate full-blob decompression in closure validation, parallelize `execute_switch`, fix `nerve reset <file>` / `merge` exit code / `branch -d` safety / `push` uncommitted-edit leak, and use `current_thread` Tokio runtime for instant local CLI startup.

## Review & Verification Notes
- `PackReader::read_object_at(&self, offset)` using `seek_read` (Windows) / `read_exact_at` (Unix) makes `PackReader` immutable & `Sync`, removing `RwLock` from `ActivePack`.
- `ObjectStore::read_object_type` has a default trait implementation so no external/test `ObjectStore` impls break.
- `Commands::Reset` handles `nerve reset <file>` by checking if the first positional arg is a path when it doesn't resolve as a revision.
- `cmd_forge_push` reads committed blobs from `HEAD`'s tree in `CompositeObjectStore` instead of raw worktree files on disk, preventing uncommitted edits from leaking to the remote.

---

### Task 6.1: Lock-Free Pack Reads, Header-Only Closure Validation, & Repack Optimization
- Modify `crates/spine-object-store/src/pack.rs`: positional `read_exact_at_pos`, `read_object_at(&self, offset)`, `read_object_type_at(&self, offset)`, `verify_integrity(&self)`.
- Modify `crates/spine-object-store/src/composite.rs`: remove `RwLock` from `ActivePack::reader`, implement `read_object_type`.
- Modify `crates/spine-object-store/src/lib.rs`: add `read_object_type` to `ObjectStore` trait + `FileSystemObjectStore`.
- Modify `crates/spine-object-store/src/repack.rs`: verify header/cumulative hash in repack instead of full `verify_integrity()`.
- Modify `crates/spine-net/src/closure.rs`: use `store.read_object_type` in `validate_tree_closure`.

### Task 6.2: `spine-worktree` Parallel Switch & `spine-history` Blame Cache
- Modify `crates/spine-worktree/src/lib.rs`: skip unchanged `fs::metadata` / `index.add_or_update` and parallelize changed-file reads/writes with `rayon` in `execute_switch`.

### Task 6.3: `nerve` CLI Fixes & Ergonomics
- Modify `apps/spine-cli/src/bin/nerve.rs` & `spine.rs`: use `#[tokio::main(flavor = "current_thread")]`.
- Modify `apps/spine-cli/src/lib.rs`:
  - Fix `Commands::Reset` (`nerve reset <file>`).
  - Fix `Commands::Merge` to return non-zero error on conflicts.
  - Enforce `is_ancestor` merge-safety check in `BranchAction::Delete` when `!force`.
  - Add `-n` alias on `Log --limit` and `checkout` alias on `Switch`.
  - Pass `force` to `cmd_forge_push` and `store` to `cmd_forge_push`.
- Modify `apps/spine-cli/src/ops_forge.rs`:
  - Read committed blobs from `HEAD`'s tree in `cmd_forge_push` instead of `worktree_root` on disk, and update `refs/remotes/origin/<branch>` after push.

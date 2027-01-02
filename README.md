<div align="center">

# Spine

**Experimental, pre-1.0 distributed version control system and code
collaboration platform, written in Rust.**

[![CI](https://github.com/Neutron-0/Spine/actions/workflows/ci.yml/badge.svg)](https://github.com/Neutron-0/Spine/actions/workflows/ci.yml)
[![License: Proprietary Source-Available](https://img.shields.io/badge/License-Proprietary%20Source--Available-red.svg)](LICENSE)
[![Rust: 1.97 (CI)](https://img.shields.io/badge/Rust-1.97-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey.svg)]()

</div>

---

> **Status: experimental.** This is a pre-1.0 project (current tag `v0.2.0`,
> 2026-12-16). On-disk formats, wire protocols, and APIs may change between
> releases. It is **source-available, not open source** — see [LICENSE](LICENSE).

Spine is an alternative to Git and centralized forge platforms (GitHub,
GitLab). Instead of subprocess wrappers or `libgit2`, it implements the full
stack natively in Rust:

- **VCS engine** (`git-alternative/` workspace): content-addressed Merkle DAG
  with BLAKE3 (256-bit) domain-separated object IDs, Zstandard (level 3)
  compressed loose objects and `.spk` packfiles, a Git-compatible import/migration
  path, and an append-only **transaction journal** powering undo/redo.
- **Forge backend** (`github-alternative/backend/`, `spine-api`): Axum REST
  API, Git Smart HTTP + LFS endpoints, SSH, webhooks, artifacts, packages,
  and a PostgreSQL-backed multi-tenant store.
- **Web UI**: the companion repository
  [`Neutron-0/spine-web`](https://github.com/Neutron-0/spine-web) (Next.js).

## Repository layout

| Path | Contents |
|:---|:---|
| `git-alternative/` | VCS workspace: `spine-core`, `spine-object-store`, `spine-index`, `spine-worktree`, `spine-merge`, `spine-diff`, `spine-history`, `spine-journal`, `spine-net`, … and the `nerve` / `spine` CLI (`apps/spine-cli`) |
| `github-alternative/backend/` | `spine-api` Axum forge backend (REST, Smart HTTP, LFS, SSH, webhooks) |
| `migrations/` | SQL migrations for the forge database |
| `docker/`, `deploy/`, `systemd/` | Deployment assets |
| `docs/` | Technical documentation (formats, protocols, operations) |
| `scripts/` | Operational and verification scripts |

## Quickstart

### Build from source (all platforms)

Requires a stable Rust toolchain (CI uses 1.97.1) and Git.

```bash
git clone https://github.com/Neutron-0/Spine.git
cd Spine/git-alternative
cargo build --release -p spine-cli
# Binaries land in target/release/: nerve (user CLI), spine (engine CLI)
# Or install the CLI: cargo install --path apps/spine-cli --bin nerve
```

If the MSVC linker is unavailable on Windows, a GNU toolchain
(`x86_64-pc-windows-gnu`) works.

### Prebuilt binary (Windows x64 only)

The [`v0.2.0` release](https://github.com/Neutron-0/Spine/releases/tag/v0.2.0)
carries `nerve-windows-x86_64.exe`. Linux/macOS assets are built by
`.github/workflows/release-nerve.yml` on `v*` tag pushes but were not attached
to `v0.2.0` — build from source on those platforms. The uploaded binary's
provenance cannot be independently verified against the tagged source yet
(reproducible-build verification is planned). There are no winget/Homebrew/AUR
listings.

### Daily workflow

```powershell
nerve init my-project
cd my-project

# Identity (stored in .spine/config)
spine config set user.name "Your Name"
spine config set user.email "you@example.com"

echo "Hello, Spine!" > README.md
nerve add README.md
nerve status
nerve commit -m "feat: initial commit"

nerve undo    # reverses the last operation via the transaction journal
nerve redo    # re-applies it

nerve branch create feature-x
nerve switch feature-x
# ... edit, add, commit ...
nerve merge main

nerve fsck    # verify repository integrity
```

Remote workflows against a Spine Forge instance:

```powershell
nerve auth login --host <forge-host>
nerve repo clone <owner>/<name>
nerve push origin main
```

`nerve migrate <git_dir>` converts an existing Git repository into `.spine`
format (commit/tree/blob history re-hashed with BLAKE3).

The full command surface (54 top-level commands: add, bisect, blame, branch,
cherry-pick, clean, clone, commit, config, diff, fetch, fsck, gc, import,
init, lfs, log, merge, migrate, mv, pack, pull, push, rebase, redo, remote,
repack, repo, reset, restore, revert, rm, show, stash, status, switch, tag,
undo, worktree, …) is documented by `nerve --help` and `nerve <cmd> --help`.

## Performance

Spine publishes **no** head-to-head performance multipliers against Git or
GitHub: prior numbers were not reproducible from a committed harness with
stated hardware, versions, and method, and were removed. What exists:

- `git-alternative/apps/spine-cli/benches/engine_benchmarks.rs` (criterion):
  BLAKE3 vs SHA-256 hashing, in-memory object store, index serialization,
  Merkle tree construction. Run `cargo bench -p spine-cli`.
- `git-alternative/apps/spine-cli/src/bin/benchmark_runner.rs`: side-by-side
  `git` vs `spine` timing across the core workloads (1 warm-up + 5 measured
  iterations each; real commands on both sides for every workload, including
  repack/gc). It aborts with a non-zero exit if any command fails. Caveat:
  five iterations is a smoke test, not a publication-quality methodology;
  portable peak-memory measurement is not implemented (earlier fabricated
  memory figures were removed).

If you benchmark Spine against Git, state hardware, versions, workload, and
method — and commit the script so the result can be reproduced.

## Known limitations

- Experimental, pre-1.0: no stability guarantees for formats or APIs.
- Diff/merge is single-threaded line-level Myers (no AST-aware merge, no
  parallel diff).
- The codebase is safe Rust with a small number of narrow `unsafe` FFI blocks
  (Win32 file APIs, credential zeroization, file locking).
- Two `spine-api` integration tests require `/bin/bash` and are expected to
  run on Linux CI only.
- No prebuilt Linux/macOS binaries and no package-manager listings yet.
- Web UI lives in the separate `spine-web` repository; this repository's
  legacy `github-alternative/frontend/` (Vite) is superseded and pending
  removal.

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — system design
- [docs/FORMAT_SPEC.md](docs/FORMAT_SPEC.md), [docs/PACK_FORMAT_SPEC.md](docs/PACK_FORMAT_SPEC.md) — on-disk formats
- [docs/FORGE_API_REFERENCE.md](docs/FORGE_API_REFERENCE.md), [docs/GIT_HTTP_OPERATIONS.md](docs/GIT_HTTP_OPERATIONS.md), [docs/WIRE_PROTOCOL_SPEC.md](docs/WIRE_PROTOCOL_SPEC.md) — APIs and protocols
- [docs/GITHUB_MIGRATION_GUIDE.md](docs/GITHUB_MIGRATION_GUIDE.md), [docs/GITLAB_MIGRATION_GUIDE.md](docs/GITLAB_MIGRATION_GUIDE.md) — migrating from existing forges
- [CHANGELOG.md](CHANGELOG.md) · [ROADMAP.md](ROADMAP.md)

## Security

Report vulnerabilities through **GitHub private vulnerability reporting**
(see [SECURITY.md](SECURITY.md)). Do not open public issues for security
defects.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). Contributions are licensed under the
project's Proprietary Source-Available License.

## License

Proprietary **Source-Available** License — see [LICENSE](LICENSE). You may
view, inspect, clone, compile, and run the software locally for personal,
educational, research, and non-commercial evaluation purposes. Redistribution,
commercial use, and other rights are restricted. **This is not an open-source
license.**
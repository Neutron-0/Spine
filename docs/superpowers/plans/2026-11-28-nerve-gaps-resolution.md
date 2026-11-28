# Implementation Plan: Nerve CLI Nuances & Gaps Resolution

**Goal:** Resolve all identified gaps in Nerve CLI: establish `nerve` as a first-class native Rust binary in Cargo, align network ports with Azure's open firewall configuration, add live Forge auth endpoints in Next.js, and verify end-to-end.

---

## Proposed Changes

### 1. First-Class `nerve` Binary in Rust Workspace
- Edit `D:\Vault\Spine\git-alternative\apps\spine-cli\Cargo.toml`:
  - Add `[[bin]] name = "nerve" path = "src/main.rs"`.
- Edit `D:\Vault\Spine\git-alternative\apps\spine-cli\src\main.rs`:
  - Update clap CLI name to `"nerve"`, version `"0.2.0"`, and about text to `"Nerve — High-performance Rust-native Version Control System for Spine Forge"`.
- Build release binaries: `cargo build --release --bin nerve --bin spine`.
- Copy release `nerve.exe` and `spine.exe` into `D:\Vault\spine-web\public\downloads\`.

### 2. Azure Cloud Port Alignment
- In `D:\Vault\spine-web\src\app\repo\[owner]/[name]/repo-view.tsx`:
  - Update clone URLs to `spine://172.128.32.136/${repo.owner}/${repo.name}` (removing blocked port 8443).
- In `D:\Vault\spine-web\src\app\cli\page.tsx`:
  - Ensure all clone references and terminal previews use `spine://172.128.32.136/...`.
- In `D:\Vault\Spine\git-alternative\crates\spine-net\src\url.rs`:
  - Verify `SpineUrl` parses clean URLs without port and defaults appropriately.

### 3. Forge Auth & Session Endpoints in Next.js (`spine-web`)
- Create `src/app/api/v1/auth/session/route.ts`:
  - Returns `200 OK` with user session payload or active user token matching `ops_forge.rs`.
- Create `src/app/api/v1/auth/login/route.ts`:
  - Handles `POST /api/v1/auth/login` and validates against seed users (e.g. `neo`, `anuj-bhadouria`), returning session token.
- Test `nerve auth login` against `http://127.0.0.1:3000`:
  - Successfully writes token to Windows Credential Manager.
  - `nerve auth status` reports authenticated state.

### 4. Verification & Push
- Run `npm run build` in `D:\Vault\spine-web`.
- Run automated verification script via Playwright and CLI subprocess.
- Git commit and push to remote as `Neutron-0 <neutron275u@gmail.com>`.

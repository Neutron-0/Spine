# Spine & Nerve CLI: Controlled Release Plan

**Project:** Spine Ecosystem (Spine VCS, Nerve CLI, Spine Forge Web)  
**Author:** Neutron-0 (`neutron275u@gmail.com`)  
**Target Platform:** Azure Cloud Node 01 (`172.128.32.136`)  
**Status:** Approved for Phased Execution  

---

## 1. Executive Strategy

To ensure a seamless, high-reliability transition from an internal development state to a production-grade public deployment, Spine employs a **Gated, Controlled Release Pipeline**. 

This plan addresses:
1. **Storage Durability & Data Safety:** Validating the SingleCopy storage policy on Azure node 01.
2. **Network Security:** Restricting attack surfaces, closing non-standard ports, and requiring cryptographically signed capability tokens.
3. **Licensing Protection:** Enforcing the Proprietary Source-Available License (established by `Rustrict`) to prevent unauthorized commercial exploitation while permitting open inspection and evaluation.
4. **Distribution Quality:** Serving verified, precompiled binaries with SHA-256 integrity checksums and automated multi-OS installers.

---

## 2. Release Phases & Exit Gates

```mermaid
flowchart LR
    P0["Phase 0: Pre-Flight Hardening"] --> P1["Phase 1: Dogfooding & Alpha"]
    P1 --> P2["Phase 2: Closed Developer Preview"]
    P2 --> P3["Phase 3: Public GA Launch"]
```

### Phase 0: Pre-Flight Hardening & Repository Polish (Completed)
- [x] Standardize license across all repositories using the `Rustrict` Proprietary Source-Available License.
- [x] Compile native `nerve` binary target in Cargo with release optimizations.
- [x] Align network clone URLs and API endpoints with Azure's open firewall ports (Port 80/443).
- [x] Implement Forge REST APIs for session validation, credential login, and capability ticket issuance.
- [x] Add end-to-end documentation: `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, and Architecture specs.

### Phase 1: Private Alpha & Azure Dogfooding (Weeks 1–2)
- **Scope:** Internal dogfooding on Azure VM `spine-node-01` (`indiasouthcentral`).
- **Azure Infrastructure Topology:**
```mermaid
graph TD
    subgraph Azure_Network["Azure VNet (vnet-indiasouthcentral-1)"]
        NSG["spine-node-01-nsg (Firewall / Port 80 & 443)"]
        PIP["spine-node-01-ip (172.128.32.136)"]
        NIC["spine-node-01584 (Network Interface)"]
        PIP --> NIC
        NSG --> NIC
    end

    subgraph Azure_Compute["Compute & Storage"]
        VM["spine-node-01 (Virtual Machine)"]
        OSDisk["spine-node-01_OsDisk_1 (OS Root /)"]
        DataDisk["spine-node-01_DataDisk_0 (/mnt/spine-data)"]
        NIC --> VM
        VM --> OSDisk
        VM --> DataDisk
    end
```
- **Workloads:**
  - Import 10+ active repositories from Git into native `.spine` format using `nerve migrate`.
  - Validate SingleCopy disk storage behavior: verify that repository data occupies exactly 1x disk footprint on `spine-node-01_DataDisk_0` (`/mnt/spine-data`).
  - Test transactional rollback under stress: execute rapid `nerve commit`, `nerve undo`, and `nerve redo` loops.
- **Infrastructure Guardrails:**
  - Configure scheduled auto-shutdown on Azure VM to preserve \$100 student credits.
  - Restrict Port 22 (SSH) in `spine-node-01-nsg` to admin IP addresses only.
- **Exit Gate:** 100 consecutive commits and migrations without a single journal divergence or packfile corruption.

### Phase 2: Closed Developer Preview (Weeks 3–4)
- **Scope:** Invite-only external testing with 20 selected developers.
- **Distribution:**
  - Host precompiled release binaries on `https://172.128.32.136/downloads/nerve.exe`.
  - Distribute PowerShell (`install.ps1`) and shell (`install.sh`) automated installers.
  - Publish SHA-256 checksum manifest for all release artifacts.
- **Access Control:**
  - Require signed capability tickets (`POST /api/v1/repos/{owner}/{name}/capability`) for all push operations.
  - Validate token encryption in Windows Credential Manager and cross-platform keyring.
- **Exit Gate:** 95%+ satisfaction rating on CLI responsiveness, zero data loss reports.

### Phase 3: Public General Availability (GA v1.0.0)
- **Scope:** Public release to GitHub, package managers, and open web portal.
- **Deliverables:**
  - Publish official packages to Windows Package Manager (`winget`), Homebrew tap (`brew install spine-nerve`), and Arch User Repository (`yay -S spine-nerve-bin`).
  - Deploy production SSL/TLS certificates via Let's Encrypt on Azure NGINX reverse proxy.
  - Launch public documentation portal at `https://spine-web.vercel.app`.
- **Exit Gate:** Public release notes, tagged v1.0.0 release commits on GitHub.

---

## 3. Disaster Recovery & Rollback SLAs

| Failure Scenario | Mitigation Mechanism | RTO (Recovery Time) | RPO (Data Loss) |
|---|---|---|---|
| **Accidental Working Tree Mutation** | Transactional Journal Rollback (`nerve undo`) | < 5 milliseconds | 0 seconds (Zero data loss) |
| **Azure VM Disk Fault** | SingleCopy Azure Managed Disk Snapshot | < 15 minutes | < 1 hour (Last snapshot) |
| **Corrupted Wire Packfile** | Atomic Ref Update Rejection (`RefUpdateProposal`) | Instantaneous | 0 seconds (Rejected before write) |
| **Credential Compromise** | Keyring Revocation & Capability Token Invalidation | < 1 minute | N/A (Immediate session kill) |

---

## 4. Governance & Licensing Compliance

All published code, binaries, and documentation remain governed by the **Proprietary Source-Available License**:
- Users are granted full rights to inspect, clone, compile, and run the code for non-commercial evaluation.
- Commercial bundling, white-labeling, or SaaS exploitation without express written consent from **Neutron** is strictly prohibited.

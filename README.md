```text
  ███████╗ ██████╗  ██╗ ███╗   ██╗ ███████╗
  ██╔════╝ ██╔══██╗ ██║ ████╗  ██║ ██╔════╝
  ███████╗ ██████╔╝ ██║ ██╔██╗ ██║ █████╗  
  ╚════██║ ██╔═══╝  ██║ ██║╚██╗██║ ██╔══╝  
  ███████║ ██║      ██║ ██║ ╚████║ ███████╗
  ╚══════╝ ╚═╝      ╚═╝ ╚═╝  ╚═══╝ ╚══════╝
    High-Performance Rust VCS & Distributed Forge Platform
```

# Spine & Nerve CLI

[![CI](https://github.com/Neutron-0/Spine/actions/workflows/ci.yml/badge.svg)](https://github.com/Neutron-0/Spine/actions/workflows/ci.yml)
[![License: Proprietary Source-Available](https://img.shields.io/badge/License-Proprietary%20Source--Available-red.svg)](LICENSE)
[![Rust: 1.80+](https://img.shields.io/badge/Rust-1.80+-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey.svg)]()

> **Experimental, pre-1.0 distributed version control ecosystem, transaction journal engine, and code collaboration platform written in Rust.**

Spine is an end-to-end alternative to legacy Git and centralized forge platforms (like GitHub and GitLab). Instead of subprocess wrappers or `libgit2` bindings, Spine implements a content-addressed Merkle DAG with **BLAKE3 (256-bit)** domain-separated hashing, **Zstandard (level 3)** compression, an append-only **transactional operation journal** for undo/redo, and an optional Azure-backed **SingleCopy** storage layout. The codebase is safe Rust with a small number of narrow `unsafe` FFI blocks (Win32 file APIs, credential zeroization, file locking).

---

## Table of Contents

- [Architectural Overview](#architectural-overview)
- [System Architecture Diagram](#system-architecture-diagram)
- [Crate Dependency & Module Graph](#crate-dependency--module-graph)
- [Performance & Benchmarks](#performance--benchmarks)
- [Core Subsystems Deep Dive](#core-subsystems-deep-dive)
  - [1. Nerve CLI Subsystem (`apps/spine-cli/`)](#1-nerve-cli-subsystem-appsspine-cli)
  - [2. Cryptographic Object Store & Merkle DAG (`crates/spine-core/`, `spine-object-store/`)](#2-cryptographic-object-store--merkle-dag)
  - [3. Transactional Operation Journal & Undo/Redo](#3-transactional-operation-journal--undoredo)
  - [4. Working Tree & Stat-Cache Staging Manifest (`crates/spine-index/`, `spine-worktree/`)](#4-working-tree--stat-cache-staging-manifest)
  - [5. Differencing & Three-Way Merge Engine (`crates/spine-diff/`, `spine-merge/`)](#5-differencing--three-way-merge-engine)
  - [6. Distributed Wire Protocol & Synchronization Engine (`ops_forge.rs`)](#6-distributed-wire-protocol--synchronization-engine)
  - [7. Central Forge Backend & Axum API Gateway (`github-alternative/backend/`)](#7-central-forge-backend--axum-api-gateway)
  - [8. Large File Storage (LFS) & Content-Addressable Storage (CAS)](#8-large-file-storage-lfs--content-addressable-storage-cas)
  - [9. Azure SingleCopy Cloud Infrastructure & Durability Engine](#9-azure-singlecopy-cloud-infrastructure--durability-engine)
  - [10. Spine Forge Web Platform (`spine-web`)](#10-spine-forge-web-platform-spine-web)
  - [11. Disaster Recovery & Authenticated Backup (`SPNEBAK` v2)](#11-disaster-recovery--authenticated-backup-spnebak-v2)
- [End-to-End Data Flows](#end-to-end-data-flows)
  - [1. The Developer Commit & Journaling Lifecycle](#1-the-developer-commit--journaling-lifecycle)
  - [2. Authenticated Remote Synchronization Pipeline (`nerve push` / `pull`)](#2-authenticated-remote-synchronization-pipeline)
  - [3. Automated Git-to-Spine Migration Pipeline (`nerve migrate`)](#3-automated-git-to-spine-migration-pipeline)
- [CLI Command Reference](#cli-command-reference)
- [Quickstart Guide](#quickstart-guide)
- [Installation & Distribution](#installation--distribution)
- [Disaster Recovery & SPNEBAK v2 Format](#disaster-recovery--spnebak-v2-format)
- [License & Governance](#license--governance)

---

## Architectural Overview

Spine is structured into modular layers spanning client-side systems programming, high-concurrency network wire engines, and resilient cloud storage infrastructure:

| Architectural Layer | Modules / Crates | Primary Responsibility |
|:---|:---|:---|
| **Client & CLI Presentation** | `apps/spine-cli/` (`nerve`, `spine`) | Interactive developer CLI, argument parsing, OS credential manager integration, human-readable terminal output. |
| **Object Hashing & Typing** | `crates/spine-core/` | BLAKE3 domain-separated cryptographic digests, immutable object definitions (`Blob`, `Tree`, `Commit`, `Tag`). |
| **Object Persistence & CAS** | `crates/spine-object-store/`, `spine-format/` | Loose and packed object serialization, Zstandard dictionary compression, multi-pack indexing (MIDX). |
| **Working Tree & Manifest** | `crates/spine-index/`, `crates/spine-worktree/` | Binary staging index with cached file metadata (inode, mtime, size), ignore pattern matching, fast unstaged-change scanning. |
| **Transaction Journal** | `crates/spine-journal/` | Append-only operation journal recording forward and inverse command deltas for undo and redo. |
| **Differencing & Merge** | `crates/spine-diff/`, `crates/spine-merge/` | Linear-space Myers line diff (single-threaded), line-level three-way merge with conflict detection, lowest-common-ancestor (LCA) merge-base search. |
| **History & Merkle Traversal**| `crates/spine-history/` | Merkle DAG traversal, commit topological sorting, log pagination, and ancestry validation. |
| **Wire Protocol & Sync** | `ops_forge.rs`, `apps/spine-api/` | 4-phase authenticated wire protocol (Discovery $\to$ Want/Have $\to$ Pack Streaming $\to$ Atomic Ref Update). |
| **Forge API & Security** | `github-alternative/backend/` | Axum async gateway, Argon2id sessions, personal access tokens (PAT), HMAC-SHA256 scoped capability tickets. |
| **Large File Storage (CAS)** | `crates/spine-artifact/` | Resumable chunked file ingestion, global CAS deduplication, in-flight upload leases, grace-period garbage collection. |
| **Cloud Storage Node** | `/mnt/spine-data` (`spine-node`) | SingleCopy storage policy delegating physical resilience to Azure Managed Disks (LRS), eliminating 3x replica bloat. |
| **Forge Web Application** | `spine-web` (Next.js 16 + React 19) | GitHub-style web interface: repository browsing, contribution graphs, social graph, issues, and pull requests. |

---

## System Architecture Diagram

```mermaid
flowchart TD
    subgraph ClientEnvironment["Developer Workstation"]
        NerveCLI["Nerve CLI (nerve) / Spine VCS (spine)"]
        GitCompatClient["Git Compatibility Client / Git LFS"]
        WebBrowser["Modern Browser (Web UI)"]
    end

    subgraph AzureEdge["Azure Edge Ingress (spine-nsg)"]
        Firewall["Azure Network Security Group (Ports 80 & 443 Inbound)"]
        NginxProxy["NGINX Edge Reverse Proxy (TLS Termination & Routing)"]
        Firewall --> NginxProxy
    end

    subgraph ServiceCluster["Spine Application Services (spine-node)"]
        SpineWeb["Spine Forge Web (Next.js 16 + Turbopack + React 19)"]
        AxumServer["Spine Forge Gateway (Rust Axum Port 8080)"]
        AuthService["Auth Matrix (Argon2id, PAT, HMAC Capability Tokens)"]
        LfsService["Git LFS v2 & CAS Chunk Engine"]
        UploadLeases["In-Flight Upload Lease Registry"]
        GCWorker["Background GC Worker (Tombstones & 24h Grace Period)"]
    end

    subgraph PersistenceCluster["Persistence & State Infrastructure"]
        PostgresDB[("PostgreSQL 16+ (Metadata, Commits, RBAC, lfs_objects)")]
        RedisCache[("Redis 7+ (Sessions & Rate Limiting)")]
        SingleCopyDisk[("Azure Managed Data Disk (/mnt/spine-data)")]
    end

    NerveCLI -->|"Nerve Wire Protocol / REST (Port 443)"| Firewall
    GitCompatClient -->|"Git Smart HTTP & LFS Batch"| Firewall
    WebBrowser -->|"HTTPS Web Traffic"| Firewall

    NginxProxy -->|"Route UI Traffic"| SpineWeb
    NginxProxy -->|"Route API / Git Traffic"| AxumServer

    AxumServer --> AuthService
    AxumServer --> LfsService
    LfsService --> UploadLeases
    LfsService --> SingleCopyDisk
    GCWorker --> UploadLeases
    GCWorker --> SingleCopyDisk

    AxumServer --> PostgresDB
    AxumServer --> RedisCache
    SpineWeb --> PostgresDB
    GCWorker --> PostgresDB
```

---

## Crate Dependency & Module Graph

The underlying Rust engine (`git-alternative/`) is decomposed into decoupled, highly cohesive crates that strictly enforce layer boundaries:

```mermaid
graph TD
    CLI["spine-cli / nerve"]
    
    subgraph CoreEngine["VCS Core Engine Crates"]
        Index["spine-index (Stat Cache & Staging)"]
        Worktree["spine-worktree (Filesystem Scanner)"]
        Journal["spine-journal (Transactional Journal)"]
        History["spine-history (DAG Traversal)"]
        Diff["spine-diff (Myers Line Diff)"]
        Merge["spine-merge (3-Way Merge)"]
        Integrity["spine-integrity (fsck & Checksums)"]
    end

    subgraph StorageLayer["Object & Storage Crates"]
        ObjStore["spine-object-store (Loose & Packfile CAS)"]
        Format["spine-format (Binary Serialization)"]
        Core["spine-core (BLAKE3 OID, Object Types, Domain Separation)"]
        Config["spine-config (Configuration Parser)"]
    end

    CLI --> Index
    CLI --> Worktree
    CLI --> Journal
    CLI --> History
    CLI --> Diff
    CLI --> Merge
    CLI --> Integrity
    CLI --> Config

    Index --> Core
    Worktree --> Core
    Journal --> Core
    Journal --> Format
    History --> Core
    History --> ObjStore
    Diff --> Core
    Merge --> Diff
    Merge --> Core
    Integrity --> ObjStore
    Integrity --> Core

    ObjStore --> Format
    ObjStore --> Core
    Format --> Core
```

---

## Performance & Benchmarks

Spine publishes no head-to-head performance multipliers against Git or GitHub: prior numbers in this README were not reproducible from a committed harness with stated hardware, versions, and method, and have been removed. What exists today:

- **Internal benchmarks:** `git-alternative/apps/spine-cli/benches/engine_benchmarks.rs` (criterion) measures Spine-internal operations — BLAKE3 vs SHA-256 object hashing at three payload sizes, in-memory object-store read/write, index serialization, and Merkle tree construction. Run `cargo bench -p spine-cli`; results are machine-dependent and not compared against Git.
- **Git comparison runner:** `git-alternative/apps/spine-cli/src/bin/benchmark_runner.rs` executes `git` and the Spine `spine` binary side by side on the same machine across 11 workloads (init, branch create, branch switch, diff, merge fast-forward, three-way merge, undo/redo, repack, log, gc, clone) with 1 warm-up + 5 measured iterations each, printing medians and a speedup ratio. Caveats when reading its output: the "Memory" column is a hardcoded constant (nothing is measured); for repack and gc, Spine's `--dry-run` is timed against real Git execution; and command failures are not checked before timing. Run it with `git` on `PATH` and the built `spine` binary next to the runner. Five iterations is a smoke test, not a publication-quality methodology.
- **Design-level properties:** domain-separated object hashing (`spine-core`), zstd-compressed object storage, and an append-only undo/redo journal are implemented as described in the subsystem sections below.

If you benchmark Spine against Git, please state hardware, versions, workload, and method — and commit the script so the result can be reproduced.

---



## Core Subsystems Deep Dive

### 1. Nerve CLI Subsystem (`apps/spine-cli/`)

`nerve` is the primary command-line tool for developers. Built on top of the underlying `spine` VCS engine, it exposes an ergonomic command set with automatic OS credential manager integration.

```mermaid
flowchart LR
    User["Developer Terminal"] --> Dispatcher["Nerve Command Dispatcher"]
    
    Dispatcher -->|"nerve init / add / commit / branch"| LocalVCS["Local VCS Subsystem"]
    Dispatcher -->|"nerve undo / redo"| JournalSubsystem["Transaction Journal Subsystem"]
    Dispatcher -->|"nerve clone / pull / push"| RemoteSync["Remote Sync Engine (ops_forge.rs)"]
    Dispatcher -->|"nerve auth login / status"| KeyringSubsystem["Keyring Subsystem"]
    Dispatcher -->|"nerve migrate <git_dir>"| MigrationSubsystem["Git Migration Engine"]

    KeyringSubsystem -->|"Persist Token"| Wincred["Windows Credential Manager / Apple Keychain"]
    RemoteSync -->|"Chunked HTTP Wire Sync"| ForgeRemote["Spine Forge Server"]
    LocalVCS -->|".spine/ Merkle DAG"| LocalDisk["Local Disk"]
```

#### Secure OS Keyring Storage
Unlike traditional tools that store authentication secrets in plaintext dotfiles (`~/.gitconfig` or `~/.netrc`), `nerve auth login` uses operating-system-level secure credential vaults:
* **Windows:** Windows Credential Manager (`wincred` via target `spine_forge_cli`).
* **macOS:** Apple Keychain Services.
* **Linux:** FreeDesktop Secret Service API over D-Bus.

---

### 2. Cryptographic Object Store & Merkle DAG

Every object in Spine is immutable and content-addressed. Spine enforces **cryptographic domain separation** to guarantee that objects of different types can never collide or produce identical hashes.

```mermaid
classDiagram
    class ObjectType {
        <<enumeration>>
        Blob = 0x01
        Tree = 0x02
        Commit = 0x03
        Tag = 0x04
    }

    class ObjectId {
        +[u8; 32] bytes
        +to_hex() String
        +from_hex(hex) Result
    }

    class Blob {
        +ObjectId id
        +u64 size
        +Vec~u8~ payload
    }

    class TreeEntry {
        +u32 mode
        +String name
        +ObjectId target
    }

    class Tree {
        +ObjectId id
        +Vec~TreeEntry~ entries
        +find_entry(path) Option
    }

    class Commit {
        +ObjectId id
        +ObjectId tree_id
        +Vec~ObjectId~ parent_ids
        +Signature author
        +Signature committer
        +String message
    }

    ObjectType <.. Blob
    ObjectType <.. Tree
    ObjectType <.. Commit
    Tree "1" *-- "many" TreeEntry : aggregates
    TreeEntry --> ObjectId : points to
    Commit --> ObjectId : references tree & parents
```

#### Mathematical Domain Separation Formula:
$$\text{Digest} = \text{BLAKE3}\left(\text{"SPINE\0"} \mathbin{\Vert} \text{type\_byte} \mathbin{\Vert} \text{"\0"} \mathbin{\Vert} \text{len}_{\text{u64\_le}} \mathbin{\Vert} \text{"\0"} \mathbin{\Vert} \text{payload}\right)$$

This construction mathematically eliminates cross-type extension attacks and substitution vulnerabilities.

---

### 3. Transactional Operation Journal & Undo/Redo

Spine implements an append-only operation journal (`.spine/journal/`). Every command that mutates the repository (commits, branch checkouts, staging, merges) writes a reversible transaction record with forward and inverse actions.

```mermaid
stateDiagram-v2
    [*] --> CleanState : nerve init

    CleanState --> StagedState : nerve add <file>
    StagedState --> CleanState : nerve undo (unstage)

    StagedState --> CommittedState : nerve commit -m "..."
    CommittedState --> StagedState : nerve undo (uncommit to staging)

    CommittedState --> BranchedState : nerve branch create <feature>
    BranchedState --> CommittedState : nerve undo (delete created branch)

    CommittedState --> MergedState : nerve merge <feature>
    MergedState --> CommittedState : nerve merge --abort (restore pre-merge refs)

    CleanState --> [*] : Exit
```

---

### 4. Working Tree & Stat-Cache Staging Manifest

The staging area (`.spine/index`) is a binary manifest storing the cached file-system metadata of every tracked file. It is loaded into memory in full on access:

* **Cached Attributes:** path, file mode, file size, modification timestamp (`mtime_secs`, `mtime_nanos`), inode number, and object hash (`IndexEntry` in `crates/spine-index/src/lib.rs`).
* **Fast Status Checks:** when running `nerve status`, Spine compares filesystem stat attributes against the cached manifest. If `mtime` and `size` match, the file is treated as clean without re-reading or re-hashing its contents.

---

### 5. Differencing & Three-Way Merge Engine

Spine implements the Myers difference algorithm with linear-space divide-and-conquer optimization ($O(ND)$ time, $O(N)$ space):

```mermaid
flowchart TD
    Ancestry["Compute Lowest Common Ancestor (LCA)"] --> BaseTree["Base Tree (Ancestor)"]
    
    BaseTree --> DiffLeft["Myers Diff: Base vs Ours (main)"]
    BaseTree --> DiffRight["Myers Diff: Base vs Theirs (feature)"]

    DiffLeft --> Reconcile{"Conflict Analysis"}
    DiffRight --> Reconcile

    Reconcile -->|"Non-Overlapping Chunks"| AutoMerge["Clean Three-Way Merge (Fast Path)"]
    Reconcile -->|"Overlapping Line Edits"| Conflict["Generate Conflict Markers in Working Tree"]
```

---

### 6. Distributed Wire Protocol & Synchronization Engine

Synchronization between developer workstations and Spine Forge occurs over an authenticated, 4-phase wire protocol executed over HTTP/HTTPS:

```mermaid
sequenceDiagram
    autonumber
    actor Dev as Nerve CLI (nerve)
    participant Edge as Azure NGINX Proxy
    participant Server as Spine Forge Axum API
    participant DB as PostgreSQL State
    participant Storage as SingleCopy Data Disk

    Note over Dev, Storage: Phase 1: Reference Discovery & Handshake
    Dev->>Edge: GET /api/v1/repos/{owner}/{name}/info/refs?service=spine-upload-pack
    Edge->>Server: Forward Handshake
    Server->>DB: Verify Read Authorization & Fetch Branch Heads
    DB-->>Server: Active Refs (HEAD, refs/heads/main, tags)
    Server-->>Dev: 200 OK (Reference Advertisements + Capabilities)

    Note over Dev, Storage: Phase 2: Want / Have Topological Negotiation
    Dev->>Dev: Calculate Graph Delta (Local Commits vs Remote Refs)
    Dev->>Edge: POST /api/v1/repos/{owner}/{name}/spine-upload-pack (Wants & Haves)
    Edge->>Server: Forward Graph Request
    Server->>Storage: Compute Minimal Missing Object Set

    Note over Dev, Storage: Phase 3: Packfile Streaming
    Server-->>Dev: Stream Zstd-compressed Packfile (.spk)
    Dev->>Dev: Verify BLAKE3 Checksums, Unpack & Index Pack (.spx)

    Note over Dev, Storage: Phase 4: Atomic Ref Update Proposal (Push only)
    Dev->>Edge: POST /api/v1/repos/{owner}/{name}/spine-receive-pack (Capability Ticket + RefUpdate)
    Edge->>Server: Forward Ref Proposal
    Server->>Server: Validate HMAC Capability Ticket Signature & Expiry
    Server->>DB: Atomic Compare-And-Swap on Branch Ref (Ensure Fast-Forward)
    DB-->>Server: Ref Mutation Committed
    Server-->>Dev: 200 OK (Unpack OK, Ref Updated)
```

---

### 7. Central Forge Backend & Axum API Gateway

The backend collaboration platform is implemented in asynchronous Rust using Axum and Tokio. It enforces a strict authorization matrix across three credential primitives:

```mermaid
flowchart LR
    Request["Incoming Request"] --> AuthRouter{"Credential Type"}

    AuthRouter -->|"Cookie: spine_session"| SessionAuth["Session Auth (Argon2id + Redis)"]
    AuthRouter -->|"Authorization: Bearer sp_pat_*"| PatAuth["Personal Access Token (SHA-256)"]
    AuthRouter -->|"Authorization: Bearer sp_cap_*"| CapAuth["Scoped Capability Token (HMAC-SHA256)"]

    SessionAuth --> Rbac{"Role Check"}
    PatAuth --> ScopeCheck{"Scope Check"} --> Rbac

    Rbac -->|"Admin"| AdminPerm["Full Access (Settings, Push, Pull, Delete)"]
    Rbac -->|"Write"| WritePerm["Code Push, Branch Mutation, LFS Upload"]
    Rbac -->|"Read"| ReadPerm["Clone, Fetch, LFS Download, View Issues"]

    CapAuth --> CapVerify{"Verify Signature, Expiry, Repo & OID"}
    CapVerify -->|"Valid"| LfsTransfer["Permit LFS Streaming"]
    CapVerify -->|"Invalid"| Deny["403 Forbidden"]
```

---

### 8. Large File Storage (LFS) & Content-Addressable Storage (CAS)

Spine eliminates Git LFS's historical vulnerability to garbage-collection race conditions by introducing **in-flight upload leases**:

```mermaid
flowchart TD
    GCStart["GC Worker Starts Sweeping Storage"] --> ScanChunks["Enumerate Physical CAS Chunks"]

    ScanChunks --> CheckDB{"Referenced in lfs_objects DB?"}
    CheckDB -->|"Yes"| KeepRef["Retain Chunk (In Active Use)"]

    CheckDB -->|"No"| CheckLease{"Active in InFlightUploadRegistry?"}
    CheckLease -->|"Yes (Heartbeat Valid)"| KeepLease["Retain Chunk (Upload In-Flight)"]

    CheckLease -->|"No"| CheckGrace{"Chunk mtime < Grace Period (24h)?"}
    CheckGrace -->|"Yes (Young Orphan)"| KeepGrace["Retain Chunk (Safety Grace Period)"]

    CheckGrace -->|"No (Expired Orphan)"| MoveTombstone["Move to Tombstone Directory"]
    MoveTombstone --> LogAudit["Log Orphan Purge Audit Event"]
    LogAudit --> FinalPurge["Delete Physical File from Disk"]
```

---

### 9. Azure SingleCopy Cloud Infrastructure & Durability Engine

The physical production topology on Microsoft Azure enforces the **SingleCopy** storage policy:

```mermaid
graph TD
    subgraph Azure_Network["Azure Virtual Network (vnet-indiasouthcentral-1)"]
        direction TB
        NSG["Network Security Group (spine-nsg)<br/>Inbound: 80, 443 | Admin: 22"]
        PIP["Public IP Address (spine-node-ip)<br/>YOUR_SERVER_IP"]
        NIC["Network Interface (spine-nic)"]
        PIP --> NIC
        NSG --> NIC
    end

    subgraph Azure_Compute["Compute Node (spine-node)"]
        direction TB
        VM["Virtual Machine (Ubuntu 22.04 LTS)<br/>B2s Standard (2 vCPU, 4GB RAM)"]
        NIC --> VM
        OSDisk["OS Disk (spine-os-disk)<br/>30GB Standard SSD (Root /)"]
        DataDisk["Dedicated Data Disk (spine-data-disk)<br/>64GB Managed Disk (/mnt/spine-data)"]
        VM --> OSDisk
        VM --> DataDisk
    end

    subgraph Storage_Mounts["SingleCopy Mount Structure (/mnt/spine-data)"]
        direction LR
        Repos[".spine/ Repositories"]
        CASBlobs["CAS Storage Blobs"]
        UploadLeases[".spine_uploads/ Leases"]
        DataDisk --> Repos
        DataDisk --> CASBlobs
        DataDisk --> UploadLeases
    end

    subgraph Governance["Cost Controls"]
        AutoShutdown["Auto-Shutdown (19:00 UTC)<br/>Protects $100 Student Credits"]
    end
```

#### Why SingleCopy?
Traditional software-layer 3x replication triples disk and network bandwidth costs. Spine stores repository packs exactly 1x on `/mnt/spine-data` and can delegate physical redundancy to Azure Managed Disks' LRS option (three hardware replicas inside one datacenter; Azure documents 99.9% availability for LRS — this is an Azure property, not a Spine service-level guarantee). Storing packs once avoids the ~3x footprint of software-layer replication; actual savings depend on the workload and were not benchmarked here.

---

### 10. Spine Forge Web Platform (`spine-web`)

The web frontend is built with Next.js 16 (App Router), React 19, and Tailwind CSS. It serves repository pages, explore, profiles, and the REST API; repositories are created and persisted per user account at runtime (no seeded demo repositories).

```mermaid
graph TD
    Root["/ (Root Layout: Header, Navigation, Footer, Theme)"]
    
    Home["/ (Personalized Feed & Dashboard)"]
    Explore["/explore (Trending & Public Repositories)"]
    RepoRoot["/repo/[owner]/[name] (Repository Workspace)"]
    UserRoot["/user/[username] (Developer Profile)"]
    CLIRoot["/cli (Nerve CLI Downloads & Quickstart)"]
    NewRepo["/new (Initialize Repository Form)"]

    Root --> Home
    Root --> Explore
    Root --> RepoRoot
    Root --> UserRoot
    Root --> CLIRoot
    Root --> NewRepo

    subgraph RepoTabs["Repository Subsystems"]
        CodeTab["Code (Tree Viewer & Blob Viewer)"]
        CommitsTab["Commits (Topological Commit Log)"]
        BranchesTab["Branches & Tags"]
        IssuesTab["Issues & Bug Tracker"]
        PullsTab["Pull Requests & Code Reviews"]
    end

    RepoRoot --> CodeTab
    RepoRoot --> CommitsTab
    RepoRoot --> BranchesTab
    RepoRoot --> IssuesTab
    RepoRoot --> PullsTab
```

---

### 11. Disaster Recovery & Authenticated Backup (`SPNEBAK` v2)

Spine Forge includes an authenticated disaster recovery tool:

```mermaid
sequenceDiagram
    autonumber
    actor Admin as System Administrator / Cron
    participant Tool as spine-backup CLI
    participant API as Spine Forge API
    participant PG as PostgreSQL
    participant CAS as Physical Storage

    Admin->>Tool: spine-backup create --passphrase
    Tool->>API: POST /api/admin/maintenance/enter (Consistency Barrier)
    API-->>Tool: Maintenance Mode Active (Writes Paused)
    Tool->>PG: pg_dump (Atomic Metadata Snapshot)
    Tool->>CAS: Snapshot CAS Chunk Directory
    Tool->>Tool: Assemble SPNEBAK v2 Container (Argon2id + XChaCha20-Poly1305 / AES-256-GCM)
    Tool->>Admin: Emit encrypted archive (.spnebak)
    Tool->>API: POST /api/admin/maintenance/exit
    API-->>Tool: Maintenance Mode Released (Normal Traffic Resumed)
```

---

## End-to-End Data Flows

### 1. The Developer Commit & Journaling Lifecycle

```mermaid
flowchart TD
    Mod["Modify Working Tree Files"] --> Add["nerve add ."]
    Add --> StatCache["Update Stat Cache in .spine/index"]
    StatCache --> Commit["nerve commit -m 'feat: add feature'"]
    Commit --> BLAKE3["Compute BLAKE3 Domain-Separated Object IDs"]
    BLAKE3 --> Zstd["Compress Objects with Zstd (level 3) into .spine/objects/"]
    Zstd --> UpdateRef["Atomically Update Branch Ref (refs/heads/main)"]
    UpdateRef --> RecordJournal["Append Transaction Entry to .spine/journal/"]
    RecordJournal --> Done["Commit Complete (ref, objects, and journal updated)"]
```

---

### 2. Authenticated Remote Synchronization Pipeline

```mermaid
flowchart TD
    PushCmd["nerve push origin main"] --> CheckToken{"Check Keyring for Valid Token"}
    CheckToken -->|"Missing or Expired"| RunLogin["nerve auth login (Store in OS Keyring)"]
    RunLogin --> RequestCap["Request Capability Ticket from Forge"]
    CheckToken -->|"Valid"| RequestCap
    
    RequestCap --> IssueCap["Forge Issues HMAC-SHA256 Capability Ticket"]
    IssueCap --> PackBuild["Build Minimal Zstd Packfile (.spk)"]
    PackBuild --> StreamWire["Stream Pack over HTTP POST to /spine-receive-pack"]
    StreamWire --> AtomicCAS["Forge Writes CAS Chunks & CAS Ref Update"]
    AtomicCAS --> Success["Push Accepted (Branch Head Advanced)"]
```

---

### 3. Automated Git-to-Spine Migration Pipeline (`nerve migrate`)

```mermaid
flowchart LR
    GitDir[".git/ Repository"] --> Enumerate["Enumerate Commits & Tree Hierarchies"]
    Enumerate --> Rehash["Recalculate BLAKE3 Domain-Separated Digests"]
    Rehash --> PackZstd["Re-encode Blobs with Zstandard Compression"]
    PackZstd --> WriteSpineRefs["Populate .spine/refs/heads/ & tags/"]
    WriteSpineRefs --> InitJournal["Seed Initial Transaction in .spine/journal/"]
    InitJournal --> CleanSpine[".spine/ Ready (commit/tree/blob history converted)"]
```

---

## CLI Command Reference

| Command | Syntax | Description | Performance / Invariant |
|:---|:---|:---|:---|
| **`nerve init`** | `nerve init [path]` | Initializes a new native `.spine` repository with default branch `main`. | Creates empty Merkle DAG and initial journal state. |
| **`nerve add`** | `nerve add <paths...>` | Stages files into the binary index manifest. | Hashes whole-file contents with BLAKE3 (SIMD-accelerated by the `blake3` crate); caches stat metadata in the index. |
| **`nerve status`** | `nerve status` | Inspects working tree changes against the index manifest. | Fast mtime/size/inode comparison against cached index entries. |
| **`nerve commit`** | `nerve commit -m <msg>` | Records staged changes as an immutable Merkle tree commit. | Appends reversible transaction delta to `.spine/journal/`. |
| **`nerve undo`** | `nerve undo` | Reverses the last state-modifying operation. | Safe inversion of the journaled delta without data loss. |
| **`nerve redo`** | `nerve redo` | Re-applies the most recently undone transaction. | Re-advances the transaction pointer forward. |
| **`nerve branch`** | `nerve branch create <name>` | Creates a new branch reference pointer. | Atomic ref creation in `.spine/refs/heads/`. |
| **`nerve switch`** | `nerve switch <branch>` | Switches active working tree to another branch. | Validates clean index before updating files. |
| **`nerve merge`** | `nerve merge <branch>` | Three-way merges target branch into active branch. | LCA merge-base resolution with line-level Myers diffing. |
| **`nerve clone`** | `nerve repo clone <owner>/<name>` | Clones repository from remote Forge without Git overhead. | Streams Zstd packfile directly into `.spine/objects/`. |
| **`nerve pull`** | `nerve pull` | Fetches and fast-forwards remote branch changes. | Negotiates minimal topological delta over wire protocol. |
| **`nerve push`** | `nerve push [remote] [branch]` | Pushes local commits to Spine Forge. | Gated by cryptographically signed HMAC capability tokens. |
| **`nerve auth login`** | `nerve auth login` | Authenticates against Forge and stores credentials. | Persisted in Windows Credential Manager / Apple Keychain. |
| **`nerve migrate`** | `nerve migrate <git_dir>` | Converts a standard Git repository into `.spine` format. | Commit/tree/blob history converted with BLAKE3 re-hashing. |
| **`nerve fsck`** | `nerve fsck` | Cryptographically verifies repository integrity. | Traverses all objects, checking BLAKE3 digests and signatures. |

---

## Quickstart Guide

### 1. Build and Install from Source

```powershell
# Clone the repository
git clone https://github.com/Neutron-0/Spine.git
cd Spine/git-alternative

# Compile optimized release binaries (spine and nerve)
cargo build --release

# Add binaries to PATH (Current PowerShell Session)
$env:PATH += ";$PWD\target\release"
```

### 2. Daily Developer Workflow

```powershell
# 1. Initialize a new Spine repository
nerve init my-project
cd my-project

# 2. Configure author identity
spine config set user.name "Alice Engineer"
spine config set user.email "alice@example.com"

# 3. Create and stage files
echo "Hello, Spine VCS!" > README.md
nerve add README.md
nerve status

# 4. Commit changes
nerve commit -m "feat: initial project structure"

# 5. Undo and redo
nerve undo              # Reverts the last commit via the transaction journal
nerve redo              # Re-applies the commit

# 6. Authenticate and push to remote Spine Forge
nerve auth login
nerve push origin main
```

---

## Installation

**Build from source (all platforms; the only fully supported path):** requires a stable Rust toolchain (1.80+) and Git.

```bash
git clone https://github.com/Neutron-0/Spine.git
cd Spine/git-alternative
cargo build --release -p spine-cli
# Binaries land in target/release/: nerve (user CLI), spine (engine CLI)
# Or: cargo install --path apps/spine-cli --bin nerve
```

If the MSVC linker is unavailable on Windows, a GNU toolchain (`x86_64-pc-windows-gnu`) works.

**Prebuilt binaries:** the [`v0.2.0` release](https://github.com/Neutron-0/Spine/releases/tag/v0.2.0) carries a Windows x64 binary (`nerve-windows-x86_64.exe`). The `release-nerve.yml` workflow builds Linux (x86_64) and macOS (arm64/x86_64) assets on `v*` tag pushes, but those assets are **not** present in the `v0.2.0` release — Linux/macOS users should build from source. There are no winget/Homebrew/AUR listings. Note: the `v0.2.0` Windows binary's provenance cannot be independently verified against the tagged source from this repository (reproducible-build verification is planned).

---

## Disaster Recovery & SPNEBAK v2 Format

Spine backups use authenticated AEAD encryption (XChaCha20-Poly1305 / AES-256-GCM) with Argon2id password-based key derivation:

```
+-------------------------------------------------------------------------+
| Magic Bytes: "SPNEBAK\0" (8 bytes)                                     |
+-------------------------------------------------------------------------+
| Format Version: 0x0002 (u16 big-endian)                                 |
+-------------------------------------------------------------------------+
| Cipher Suite: 0x01 (XChaCha20-Poly1305) or 0x02 (AES-256-GCM) (u8)     |
+-------------------------------------------------------------------------+
| Key Derivation Salt: Argon2id Salt (32 bytes)                           |
+-------------------------------------------------------------------------+
| Initialization Vector / Nonce (12 or 24 bytes)                          |
+-------------------------------------------------------------------------+
| Authenticated Associated Data (AAD): Manifest Header JSON               |
+-------------------------------------------------------------------------+
| Encrypted Payload: Compressed Metadata SQL + CAS Object Blobs           |
+-------------------------------------------------------------------------+
| Poly1305 / GCM Authentication Tag (16 bytes)                            |
+-------------------------------------------------------------------------+
```

---

## License & Governance

Spine is source-available software licensed under the **Proprietary Source-Available License** (matching the terms of `Rustrict`).

* **Permitted Uses:** Non-commercial evaluation, personal use, educational instruction, academic research, and public source-code auditing.
* **Prohibited Uses:** Commercial SaaS hosting, white-label redistribution, closed derivative sales, or commercial bundling without express prior written consent from the copyright holder (**Neutron**).

For inquiries regarding commercial deployment or enterprise support, contact `neutron275u@gmail.com`.

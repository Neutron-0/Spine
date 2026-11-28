# Framer-Grade Frontend Design Specification for Spine

**Date:** 2026-11-26  
**Status:** Approved by User  
**Target Location:** `D:\Vault\spine-web`  
**Deployment Target:** Vercel (Hobby Tier, 100% Free Edge CDN)

---

## 1. Vision & Purpose
Spine is a high-performance distributed Git forge written in Rust. While the backend architecture is resilient and robust, the user experience requires a world-class, **Framer-style** interface:
- Deep studio dark palette (`#050505` obsidian canvas, `#0c0c0e` glass surfaces, `#27272a` subtle hair-line borders).
- Micro-interactions, spring physics, and fluid layout transitions powered by `framer-motion` (Motion).
- A striking **Hero Landing & Showcase** featuring a live interactive preview of the **400 imported repositories**, a real-time **Cluster Health status badge** connected to the Azure VM, and an exclusive **Private Sign-In Gatekeeper**.
- Exclusivity: For this phase, authentication is gated exclusively for username `neo` with password `neo3.`.

---

## 2. Key Capabilities & User Experience

### 2.1 Hero Landing & Product Showcase
- **Luminous Spotlight Glow:** Subtle radial gradient that follows the user's cursor across the hero section.
- **Cluster Status Indicator:** Real-time pulse indicator showing:
  - *Cluster Status: READY*
  - *Storage Nodes: 3/3 Healthy (Distributed 3x Quorum)*
  - *Engine: Native Rust VCS + Axum + PostgreSQL 16*
- **Live Interactive Repository Explorer:**
  - Fast search and multi-tag filtering across all 20 friends (`bhavesh`, `anuj-bhadouria`, `ved`, `kirtan-bhatt`, `chidatma-patel`, etc.) and their 400 repositories.
  - Interactive cards with spring-physics hover elevations, commit counts, primary branch tags, and quick-clone popups (`git clone https://...`).
- **Private Sign-In Modal (`neo` / `neo3.`):**
  - Framer-style floating glass modal with spring-entrance animation.
  - Validates `neo` credentials, sets encrypted browser session, and unlocks admin controls and repo creation tools.

### 2.2 Repository Detail & Code Canvas
- **Branch Selector & Commit Graph:** Interactive commit history list with commit OIDs, author tags, and relative timestamps.
- **File Tree Navigator:** Fast hierarchical directory explorer with file-type iconography.
- **Code Viewer:** Syntax-highlighted code viewer with line numbers, copy button, and raw view.

---

## 3. Technology Stack & Project Architecture

- **Runtime & Framework:** Next.js 15 (App Router) + React 19 + TypeScript.
- **Styling:** Tailwind CSS + Lucide Icons + Radix UI primitives.
- **Animation Engine:** `framer-motion` (Motion) for layoutId morphs, spring transitions, and cursor spotlight effects.
- **Deployment:** Vercel edge deployment configuration with environment variables:
  - `NEXT_PUBLIC_SPINE_API_URL`: Points to Azure VM public endpoint (`https://172.128.32.136` or Azure DNS FQDN).

---

## 4. Directory Structure (`D:\Vault\spine-web`)
```
D:\Vault\spine-web\
├── package.json
├── tsconfig.json
├── tailwind.config.ts
├── postcss.config.js
├── next.config.ts
├── vercel.json
├── public\
│   └── favicon.ico
└── src\
    ├── app\
    │   ├── globals.css
    │   ├── layout.tsx
    │   ├── page.tsx                    (Hero landing & showcase)
    │   ├── repo\[owner]\[name]\page.tsx (Interactive repo view)
    │   └── login\page.tsx
    ├── components\
    │   ├── ui\                         (Buttons, Badges, Inputs, Dialogs)
    │   ├── hero-spotlight.tsx          (Cursor-following radial glow)
    │   ├── cluster-health-badge.tsx    (Live ping to Azure cluster)
    │   ├── repo-grid.tsx               (Searchable 400-repo explorer)
    │   ├── repo-card.tsx               (Framer-style spring card)
    │   ├── auth-modal.tsx              (Private neo login modal)
    │   ├── code-viewer.tsx             (Syntax-highlighted file viewer)
    │   └── navbar.tsx                  (Floating glass header)
    └── lib\
        ├── spine-client.ts             (Typed API fetcher to Azure backend)
        ├── auth.ts                     (Session management)
        └── seed-data.ts                (Fast pre-indexed cache of the 400 repos)
```

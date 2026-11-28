# Framer-Grade Spine Web Frontend Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Create a world-class, Framer-inspired Next.js frontend at `D:\Vault\spine-web` showcasing Spine's 400 repositories, live Azure cluster health, and exclusive neo authentication, optimized for one-click Vercel deployment.

**Architecture:** Next.js 15 App Router with Motion (framer-motion) animations, Tailwind CSS obsidian dark styling, Lucide iconography, and an asynchronous API client communicating with the Azure Spine backend.

**Tech Stack:** Next.js 15, React 19, TypeScript, Tailwind CSS, Motion (framer-motion), Lucide React, Vercel CLI/Config.

**Spec:** `D:\Vault\Spine\docs\superpowers\specs\2026-11-26-framer-frontend-design.md`

## Global Constraints
- Target workspace directory: `D:\Vault\spine-web` (alongside `D:\Vault\Spine`).
- Exclusive private credentials: username `neo` and password `neo3.`.
- Backend Azure API endpoint: `https://172.128.32.136` (configurable via `NEXT_PUBLIC_SPINE_API_URL`).
- Zero build errors: `npm run build` must compile cleanly without TypeScript or ESLint errors.

## Review Focus
1. Azure API unreachable/CORS fallback: App must gracefully display cached repository index and show connection status instead of blank screens.
2. Neo authentication security: Private routes and management actions are blocked unless active `neo` token exists.
3. 400-repository render performance: Large repository list must use responsive pagination/virtualization and instant client-side search without lag.
4. Mobile responsiveness: Hero section, cards, and code viewer must render cleanly across mobile and desktop.
5. Vercel build compatibility: Ensure static asset optimization and clean environment resolution for Vercel edge deployment.

---

### Task 1: Scaffolding Next.js 15 Application at `D:\Vault\spine-web`

**Files:**
- Create: `D:\Vault\spine-web\package.json`
- Create: `D:\Vault\spine-web\tsconfig.json`
- Create: `D:\Vault\spine-web\tailwind.config.ts`
- Create: `D:\Vault\spine-web\postcss.config.js`
- Create: `D:\Vault\spine-web\next.config.ts`
- Create: `D:\Vault\spine-web\vercel.json`
- Create: `D:\Vault\spine-web\src\app\globals.css`
- Create: `D:\Vault\spine-web\src\app\layout.tsx`

**Interfaces:**
- Produces: Complete working Next.js 15 development environment ready for component rendering.

- [ ] **Step 1: Create `package.json` with dependencies (next, react, react-dom, framer-motion, lucide-react, clsx, tailwind-merge)**
- [ ] **Step 2: Create TypeScript and Tailwind CSS configuration files**
- [ ] **Step 3: Create `globals.css` with Framer obsidian theme, custom scrollbars, and spotlight classes**
- [ ] **Step 4: Create root `layout.tsx` with Inter/Geist typography and dark class applied**
- [ ] **Step 5: Run `npm install` and verify zero dependency conflicts**

---

### Task 2: Spine API Client & 400-Repository Seed Cache

**Files:**
- Create: `D:\Vault\spine-web\src\lib\seed-data.ts`
- Create: `D:\Vault\spine-web\src\lib\spine-client.ts`
- Create: `D:\Vault\spine-web\src\lib\auth.ts`

**Interfaces:**
- Produces: `getRepositories()`, `getClusterHealth()`, `getRepoDetails(owner, name)`, `getRepoCommits(owner, name, ref)`, `getRepoTree(owner, name, ref)`
- Produces: `verifyNeoAuth(username, password) -> boolean`, `getNeoSession()`

- [ ] **Step 1: Generate `seed-data.ts` containing the full structured directory of the 400 repositories across all 20 friends**
- [ ] **Step 2: Implement `spine-client.ts` with error handling, timeout resilience, and fallback to seed cache when Azure is offline**
- [ ] **Step 3: Implement `auth.ts` enforcing `neo` / `neo3.` credential check and local storage session persistence**
- [ ] **Step 4: Test API client and auth helper via a quick node test script**

---

### Task 3: Framer-Style UI Primitives & Navigation

**Files:**
- Create: `D:\Vault\spine-web\src\components\ui\button.tsx`
- Create: `D:\Vault\spine-web\src\components\ui\badge.tsx`
- Create: `D:\Vault\spine-web\src\components\hero-spotlight.tsx`
- Create: `D:\Vault\spine-web\src\components\navbar.tsx`

**Interfaces:**
- Consumes: `auth.ts`
- Produces: `<Navbar />` floating glass header with Live Cluster Indicator, Search shortcut, and Neo Sign-In trigger
- Produces: `<HeroSpotlight />` cursor-tracking radial luminescence canvas

- [ ] **Step 1: Build `<HeroSpotlight />` using Motion spring animation tracking mouse pointer**
- [ ] **Step 2: Build `<Navbar />` with backdrop blur, brand logo, cluster ping dot, and login button**
- [ ] **Step 3: Verify styling and layout across desktop and responsive viewport**

---

### Task 4: Real-time Cluster Health Badge Component

**Files:**
- Create: `D:\Vault\spine-web\src\components\cluster-health-badge.tsx`

**Interfaces:**
- Consumes: `getClusterHealth()` from `spine-client.ts`
- Produces: `<ClusterHealthBadge />` interactive pill with ping rate, replica health, and node topology

- [ ] **Step 1: Implement live polling of Azure health endpoint (`/health/ready`)**
- [ ] **Step 2: Render animated glowing status indicator (Green pulse = 3/3 Healthy, Yellow = degraded, Gray = offline)**
- [ ] **Step 3: Add expandable popover detailing the 3 storage nodes and coordinator status**

---

### Task 5: 400-Repository Explorer & Interactive Cards

**Files:**
- Create: `D:\Vault\spine-web\src\components\repo-card.tsx`
- Create: `D:\Vault\spine-web\src\components\repo-grid.tsx`

**Interfaces:**
- Consumes: `seed-data.ts` and `getRepositories()`
- Produces: `<RepoGrid />` with filter tabs for all 20 friends, search input, tag filters, and spring-hover `<RepoCard />` elements

- [ ] **Step 1: Build `<RepoCard />` with Framer hover physics, clone URL copy button, commit badge, and author badge**
- [ ] **Step 2: Build `<RepoGrid />` with search bar, friend category tabs (All, bhavesh, ved, kirtan-bhatt, etc.), and sort controls**
- [ ] **Step 3: Test fluid filtering and search performance with 400 items**

---

### Task 6: Private Neo Sign-In Gatekeeper & Admin View

**Files:**
- Create: `D:\Vault\spine-web\src\components\auth-modal.tsx`
- Create: `D:\Vault\spine-web\src\components\admin-bar.tsx`

**Interfaces:**
- Consumes: `verifyNeoAuth`, `getNeoSession`
- Produces: `<AuthModal />` floating glass dialog with spring entrance
- Produces: `<AdminBar />` showing active `neo` administrator session with cluster management shortcuts

- [ ] **Step 1: Build `<AuthModal />` validating `neo` / `neo3.` credentials with animated shake on error and success checkmark**
- [ ] **Step 2: Wire modal trigger into Navbar and quick `L` keyboard shortcut**
- [ ] **Step 3: Store authenticated state and display `<AdminBar />` when logged in**

---

### Task 7: Repository Detail & Code Tree Viewer

**Files:**
- Create: `D:\Vault\spine-web\src\app\repo\[owner]\[name]\page.tsx`
- Create: `D:\Vault\spine-web\src\components\code-viewer.tsx`

**Interfaces:**
- Consumes: `getRepoDetails`, `getRepoCommits`, `getRepoTree`
- Produces: Interactive repository landing with branch selector, commit history timeline, and file explorer

- [ ] **Step 1: Create repository route `/repo/[owner]/[name]` with header breadcrumbs and clone command banner**
- [ ] **Step 2: Build commit history timeline showing commit hashes, author info, and relative dates**
- [ ] **Step 3: Build interactive file tree and code viewer with syntax highlighting and copy button**

---

### Task 8: Vercel Production Build & Verification

**Files:**
- Create: `D:\Vault\spine-web\vercel.json`
- Test: `npm run build` in `D:\Vault\spine-web`

**Interfaces:**
- Produces: Production `.next` static build ready for zero-config Vercel deployment.

- [ ] **Step 1: Create `vercel.json` with caching headers and framework configuration**
- [ ] **Step 2: Execute `npm run build` to verify 0 TypeScript/ESLint errors and successful static generation**
- [ ] **Step 3: Provide exact Vercel deployment command (`npx vercel`) and GitHub push instructions**

# Phase 7 Implementation Plan — Spine Web Optimizations

> **For agentic workers:** Implementing Phase 7 tasks in order, then verifying `tsc --noEmit` and `npm run build`.

**Goal:** Eliminate the 2D diff matrix allocation in `computeUnifiedDiff`, strip `files` from `toRepoSummaryItem` via precomputed `primaryLanguage`, cache `user-system.ts` `localStorage` reads in memory, scope `use-auth-guard.ts` activity sync to `/`, and convert `ArcSpinner` to a Server Component.

## Review & Verification Notes
- `computeUnifiedDiff` trims common prefix/suffix lines and uses a linear-space Myers `O(ND)` diff so both small and >500-line modified files produce accurate diffs without `m * n` 2D arrays.
- `detectRepoLanguage` checks `repo.primaryLanguage` first, allowing `toRepoSummaryItem` to send `files: []` on `/` and `/explore` without losing language badges or filter counts.
- `user-system.ts` invalidates its in-memory cache on `saveAllUsers`, `setActiveUser`, and `window` `storage` events.
- `use-auth-guard.ts` only triggers `syncActivitiesFromServer()` when `pathname === "/"`.
- `ArcSpinner` uses zero React hooks or browser APIs, so removing `"use client"` removes a client boundary from `RootLayout`.

---

### Task 7.1: `server-db.ts` Myers Diff & `primaryLanguage` Summary Slimming
- Modify `D:\Vault\spine-web\src\lib\seed-data.ts`: add `primaryLanguage?: { name: string; color: string }`.
- Modify `D:\Vault\spine-web\src\lib\language-utils.ts`: return `repo.primaryLanguage` if present.
- Modify `D:\Vault\spine-web\src\lib\server-db.ts`: replace 2D DP in `computeUnifiedDiff` with prefix/suffix-trimmed Myers linear-space diff, and populate `primaryLanguage` + `files: []` in `toRepoSummaryItem`.

### Task 7.2: Client Memory Caching, Scoped Sync, & Server Component `ArcSpinner`
- Modify `D:\Vault\spine-web\src\lib\user-system.ts`: cache `getAllUsers()` and `getActiveUser()` in module memory with invalidation on writes and `storage` events.
- Modify `D:\Vault\spine-web\src\lib\use-auth-guard.ts`: only call `syncActivitiesFromServer()` when `pathname === "/"`.
- Modify `D:\Vault\spine-web\src\components\framer\arc-spinner.tsx`: remove `"use client";` directive.

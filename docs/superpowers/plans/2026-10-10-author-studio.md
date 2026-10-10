# Byron author studio implementation plan

> For agentic workers: execute the assigned GitHub issue in an isolated worktree;
> use test-driven development and verify before completion. Report through issues.

**Goal:** Deliver a Linux desktop studio in which the author writes and maintains
source canon, fix-it divergences, and continuity without requiring model calls.

**Architecture:** Existing Rust store, reusable services, `.byron` interchange,
thin CLI/Tauri adapters, React panels on pinned jethaForge.

**Tech stack:** Rust stable, SQLite FTS5, Tauri 2, React 19, TypeScript, Vite.

**Spec:** `docs/superpowers/specs/2026-10-10-author-studio-design.md`

## Global constraints

- Linux on Omarchy leads validation; preserve portable APIs.
- Human authors prose; model calls are explicit and suggestions require acceptance.
- Development credential stays in child-process environment, never artifacts.
- Three independent implementation workers initially, builds capped to 3 jobs each.
- Every agent communication uses GitHub issues in `jethac/byron`.
- Only edit your assigned files; interface changes require an issue comment first.
- Write behavior tests, observe failure, implement, and run relevant full suites.

## Review focus

1. Unicode prose, empty scenes, paragraph boundaries, stable IDs after edits.
2. Interrupted or failed saves and project switches must preserve author text.
3. Malformed interchange and path traversal must not corrupt an existing series.
4. Future canon and private notebooks must stay out of reader/translator exports.
5. Fix-it changes must be visibly distinct from authoritative source canon.

## Tasks

### 1: Project interchange and CLI (lane formats)

Files: `crates/byron-formats/**`, `crates/byron-cli/**`; coordinator owns root manifest.
Consumes: existing Store, Scope and model APIs; no schema changes.
Produces: `export_series(store, scope, path)`, `import_series(store, path)`, project
create/open helpers, Markdown import/publish, versioned manifest, usable CLI.

- [ ] Test fresh project, Unicode manuscript import, save/reopen and ID round trip.
- [ ] Observe RED before implementation; add malformed-file and traversal coverage.
- [ ] Implement validated staged interchange, preserving canonical data and scope.
- [ ] CLI init/import/export/facts-at/sync/leaktest with clear help and exit codes.
- [ ] Test scoped export privacy; run fmt, clippy and workspace tests; commit/report.

### 2: Deterministic continuity checker (lane checker)

Files: `crates/byron-core/src/checker.rs`, related new checker modules/tests,
`crates/byron-core/src/lib.rs` module export only; coordinator handles other core edits.
Consumes: Store, Scope, existing Finding and reveal gate.
Produces: `check(store, scope) -> Result<Vec<Finding>>`, documented rule capabilities.

- [ ] Test early-reveal evidence, known alias windows, overdue thread and no false
      claim of understanding arbitrary prose; observe RED.
- [ ] Implement checks with stable finding IDs/positions, no destructive mutation.
- [ ] Seed synthetic cases; verify normal prose and repeated check determinism.
- [ ] Run fmt, clippy, workspace tests; commit/report.

### 3: Linux desktop and frontend skeleton (lane desktop)

Files: `src/**`, `src-tauri/**`, frontend config/manifests/lockfile, CI frontend job.
Coordinator owns Cargo workspace membership and shared interfaces.
Consumes: IPC contract defined in issue; initial backend may be minimal but no
fabricated production data. Use Housecat integration as reference.
Produces: buildable Tauri shell and React workbench with durable writing UI path.

- [ ] Pin jethaForge to Housecat revision; inspect private repository access first.
- [ ] Add frontend tests for editing/save failure/navigation and explicit errors.
- [ ] Implement typed API and panels; backend adapters call coordinator services.
- [ ] Verify frontend checks and Linux Tauri compile; commit/report any dependency.

### 4: Shared author services and canon/reference workflow (coordinator)

Files: new `byron-core` service module/tests, relevant repositories/model migrations.
Consumes: Task 1 interchange and Task 2 checker.
Produces: project snapshot and CRUD services shared by CLI/IPC, reference/fork
workflow with retained provenance, save validation and UI-compatible DTOs.

- [ ] Tests for canon/fix-it separation and source provenance; observe RED.
- [ ] Add create/open/scene save and snapshot operations, CRUD for canon/notes/threads.
- [ ] Preserve pending data across navigation/failure; integrate IPC/UI adapters.
- [ ] End-to-end on-disk writing/canon/check/export/reopen tests; verify workspace.

### 5: Git checkpoints and optional providers (next independent lane)

Files: `crates/byron-git/**`, `crates/byron-providers/**`, app integration as agreed.
Consumes: `.byron` format and Store model; reference Housecat source.
Produces: checkpoints/log/diff, role bindings, explicit compatible/Ollama calls.

- [ ] Local repository checkpoint/restore tests and fake HTTP provider tests RED.
- [ ] Implement Git over exported canon/prose; errors must preserve work.
- [ ] Implement configurable provider adapters, visible context and OS key storage.
- [ ] Add optional Ask/critique/extraction queue; accepting is the only canon write.
- [ ] Verify no credential leakage or unsolicited network requests; commit/report.

### 6: Kits, interchange, panels and release integration

Tasks dispatched through issues after Tasks 1–5 interfaces settle; choose independent
lanes for kits, manuscript formats, and remaining panels.

- [ ] Scoped kit/diff and translator-return tests; implement export/import queue.
- [ ] Markdown/HTML/DOCX publishing and agreed interchange with real fixtures.
- [ ] Complete canon/ledger/notebook/map/queue/provider panels and keyboard workflow.
- [ ] Property-test leaks on large synthetic series, including plant-only lanes.
- [ ] Independent issue-based review; reproduce/fix material findings with tests.
- [ ] Run fmt/clippy/workspace tests and frontend checks; build Linux package.
- [ ] Launch desktop; manually verify create/write/save/reopen/canon/export.
- [ ] Update README/status to tested functionality; report remaining roadmap work.

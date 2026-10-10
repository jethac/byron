# Byron

A local-first studio for human-written serialized fiction and its translation.

Byron's canon store records facts, names, relationships, and story threads with
separate positions for when they become true and when readers learn them. The
author writes the prose and maintains source citations; deterministic checks help
track continuity. Reference projects can be forked into fix-it projects with
retained IDs and source provenance, leaving the reference unchanged.

The desktop uses React 19, Tauri 2, the pinned jethaForge workbench, Rust, and
SQLite FTS5. Linux is the lead development platform.

- [PRD.md](PRD.md) — product requirements and philosophy
- [TDD.md](TDD.md) — technical design and canon format
- [Author workflow](docs/author-workflow.md) — intended writing workflow
- [Delivery scope](docs/superpowers/specs/2026-10-10-author-studio-design.md) — current implementation scope
- [Delivery tracking](https://github.com/jethac/byron/issues/92) — integration evidence and remaining work

## Status

The current integration includes project creation/opening, explicit prose saves,
manual canon and notebook records, reference-to-fix-it forks, plans and voice
phases, selection annotations, and an annotation review queue. Rust integration
tests exercise persistence, source separation, and real Tauri IPC. Frontend tests
cover save failures, typing during saves, and navigation guards.

The CLI and formats crate implement project/import/export operations, lossless
Markdown publishing, Author archives, and scoped kits. Import rollback, append
positions, partial-scene bounds, and name privacy have regression coverage in
[#14](https://github.com/jethac/byron/issues/14). The Git and provider crates have
tested checkpoint/log/diff and optional HTTP adapter APIs. Desktop Kits and
Providers panels remain placeholders: desktop import/export, publishing,
checkpoint controls, and model assistance are not yet integrated. HTML/DOCX
publishing remains pending. A Linux development AppImage builds; packaged GUI
workflow validation and release packaging remain pending. The embedding crate is
still a placeholder. The design documents include further planned functionality.

This is a development checkout, not a completed release. Follow
[#21](https://github.com/jethac/byron/issues/21) for desktop corrections and
[#93](https://github.com/jethac/byron/issues/93) for independent review findings.

## Development

Install Rust, Node/npm, and the Tauri Linux development libraries (GTK 3,
WebKit2GTK 4.1, and their build dependencies). Both Cargo and npm dependencies
include the private jethaForge repository; authenticated Git access is required.
See [shared-stack authentication](scripts/configure-shared-stack-auth.sh) for CI.

From the repository root:

```bash
npm ci
npm run build
cargo test --workspace
cargo run -p byron-cli -- --help
npm run tauri:dev
```

Build frontend assets before testing the Rust workspace: the desktop's default
custom-protocol build embeds them. Frontend checks and a native development build:

```bash
npm run typecheck
npm run lint
npm test -- --run
npm run tauri:build -- --debug --no-bundle
npm run tauri:build -- --debug --bundles appimage
```

The native executable is `byron-desktop`; the CLI executable is `byron`.
Projects use `byron.json` and `canon.db`. Development model credentials belong in
worker environments, never project files. Writing and manual canon maintenance
do not require model calls.

## Layout

```
crates/byron-core/       Canon models, SQLite repositories, scoped retrieval, checker
crates/byron-studio/     Durable author services, project snapshots, forks, annotations
crates/byron-cli/        Command-line adapter
crates/byron-formats/    Project interchange and Markdown import/publish
crates/byron-git/        Local checkpoint, log, and diff APIs
crates/byron-providers/  Optional provider adapters and role configuration
crates/byron-embed/      Embedding placeholder
src/                    React workbench and author panels
src-tauri/              Linux desktop host and typed IPC adapters
```

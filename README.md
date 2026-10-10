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

The CLI and desktop Kits panel implement project/import/export operations,
Markdown/HTML/DOCX publishing, Author archives, and scoped kits. Markdown preserves
saved scene text bytes; HTML and DOCX preserve paragraphs, Unicode, and whitespace
in reading formats. Real browser and LibreOffice checks supplement artifact tests.
Import rollback, append
positions, partial-scene bounds, and name privacy have regression coverage in
[#14](https://github.com/jethac/byron/issues/14). The Git and provider crates have
tested checkpoint/log/diff and optional HTTP adapter APIs. Desktop checkpoint,
history, and pending-diff controls are integrated; pending diffs reflect current
saved prose and canon. File operations stop if a save fails, newer typing remains
unsaved, or the project/scene changes while saving.

Source/fix-it fact comparison and explicit divergence decisions are integrated
in [#95](https://github.com/jethac/byron/issues/95), with source identity and fact
version checks, durable reasons, stale-decision display, and project-bound review.
Packaged Linux fork/edit/compare/decision/reopen verification passed with the
reference files unchanged. Human entity labels and expandable source citations
are visible in comparison; the review-found async race correction is integrated.
Optional provider assistance is integrated in
[#2](https://github.com/jethac/byron/issues/2): requests require an explicit preview
and send, responses stay in scratch, and individual accepted facts remain proposed.
Linux keys use persistent Secret Service storage; settings revisions and exact
project/scene checks guard execution and acceptance. Packaged preview/send/scratch,
independent repeated-send notebook capture, cancellation, critique, and explicit
extraction acceptance/rejection passed against a local synthetic HTTP fixture.
The repeated-send request identity correction is integrated after independent
review; saved prose and reference files stayed unchanged during those checks. Thread lifecycle editing in
[#99](https://github.com/jethac/byron/issues/99) is integrated, including explicit
bunny promotion and paid/dropped settlement. Packaged create/edit/promotion/
settlement/reopen checks passed with saved prose and reference files unchanged.
Translator-return review in [#98](https://github.com/jethac/byron/issues/98)
and plan/marker links in [#100](https://github.com/jethac/byron/issues/100) are
implemented in combined staging. Native import/review/replay/reopen and private
Author archive roundtrip checks passed for translator notes; scoped kits exclude
those notes and decisions. Native plan context, linked selection markers, and
continuity checks passed. A separate future thread-settlement disclosure in
past-bound kits remains under correction in #100.
Crash recovery and safe checkpoint restore in
[#94](https://github.com/jethac/byron/issues/94) passed native crash/restore/discard,
changed-base, unavailable-journal, and new-folder history checks. Independent
review and a remaining batched project-transition correction are active.
The final requirements audit in [#93](https://github.com/jethac/byron/issues/93)
found unsafe target-scene loading after Discard and switch, and stale save-failure
ownership; both are assigned corrections. These findings prevent delivery
acceptance despite the earlier combined test and build checks passing.
The writing layout correction in
[#96](https://github.com/jethac/byron/issues/96) is integrated after independent
review: Desk uses the main area, and narrow Desk/Canon panes stack their controls.
Development AppImages build, and native writing/save/reopen has been exercised
with disposable synthetic projects. Verification of the final combined packaged
workflow remains pending. The embedding crate remains a placeholder; the design
documents include further planned functionality.

This is a development checkout, not a completed release. Follow
[#21](https://github.com/jethac/byron/issues/21) for desktop corrections and
[#93](https://github.com/jethac/byron/issues/93) for independent review findings.

See [Writing with Byron](docs/writing-with-byron.md) for the current manual canon,
fix-it and writing workflow. Delivery verification remains active.

## Development

Install Rust 1.88 or newer, Node 24.15 or newer with npm, and the Tauri Linux development libraries (GTK 3,
WebKit2GTK 4.1, and their build dependencies). Both Cargo and npm dependencies
include the private jethaForge repository; authenticated Git access is required.
Locally, use Git credentials with read access to `splatterfacegames/jethaforge`.
See [shared-stack authentication](scripts/configure-shared-stack-auth.sh) for CI runners.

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
CARGO_TARGET_DIR="$PWD/src-tauri/target" npm run tauri:build -- --debug --no-bundle
CARGO_TARGET_DIR="$PWD/src-tauri/target" npm run tauri:build -- --debug --bundles appimage
```

With the target directory above, the debug bundle is
`src-tauri/target/debug/bundle/appimage/Byron_0.1.0_amd64.AppImage`. Run it directly,
or use the extraction mode when FUSE is unavailable:

```bash
./src-tauri/target/debug/bundle/appimage/Byron_0.1.0_amd64.AppImage --appimage-extract-and-run
```

Building without `--debug` puts release artifacts under `src-tauri/target/release`
when using the same `CARGO_TARGET_DIR`. Bundle names follow the configured version
and architecture. The native executable is `byron-desktop`; the CLI executable is `byron`.
Projects use `byron.json` and `canon.db`. Development model credentials belong in
worker environments, never project files. Writing and manual canon maintenance
do not require model calls.

Before integrating panel CSS or dock layout changes, check the native app at
1280×800 and resize Desk to about 380 pixels. Verify readable prose, scrolling to
scene/notebook/annotation controls, usable Canon details, and exact text after
typing, resizing, saving, and reopening. Frontend unit tests do not measure layout.

## Layout

```
crates/byron-core/       Canon models, SQLite repositories, scoped retrieval, checker
crates/byron-studio/     Durable author services, project snapshots, forks, annotations
crates/byron-cli/        Command-line adapter
crates/byron-formats/    Project interchange, Markdown import, Markdown/HTML/DOCX publish
crates/byron-git/        Local checkpoint, log, and diff APIs
crates/byron-providers/  Optional provider adapters and role configuration
crates/byron-embed/      Embedding placeholder
src/                    React workbench and author panels
src-tauri/              Linux desktop host and typed IPC adapters
```

Scoped kits retain only the prose and canon visible at their bound. Importing a
Reader, Translator, or Drafter kit into a populated author project is refused to
protect full prose and unredacted canon. Use an Author archive for project updates;
scoped interchange remains supported into a separate empty store. New exports
record their scope in both the manifest and kit metadata.

Scoped scene Markdown carries the same provenance: importing its copied prose
into an existing same-ID scene is refused, while new-scene/empty-project imports
remain available. Full Author and published manuscript round trips are unchanged.

# Byron

A local-first studio for human-written serialized fiction and its translation.

Byron's canon store records facts, names, relationships, and story threads with
separate positions for when they become true and when readers learn them. The
author writes the prose and maintains source citations; deterministic checks help
track continuity. Reference projects can be forked into fix-it projects with
retained IDs and source provenance, leaving the reference unchanged.

The desktop is a native Slint app (`app/`, binary `byron-studio`) on
jethaForge's Slint shell, over Rust crates and SQLite FTS5. The React and Tauri
desktop was removed on 2026-11-26; every journey it served has a Slint screen
and a self-test step.

- [PRD.md](PRD.md) — product requirements and philosophy
- [TDD.md](TDD.md) — technical design and canon format
- [Author workflow](docs/author-workflow.md) — intended writing workflow
- [Delivery scope](docs/superpowers/specs/2026-10-10-author-studio-design.md) — current implementation scope
- [Delivery tracking](https://github.com/jethac/byron/issues/92) — integration evidence and remaining work

## Status

The current integration includes project creation/opening, explicit prose saves,
manual canon and notebook records, reference-to-fix-it forks, plans and voice
phases, selection annotations, and an annotation review queue. Rust integration
tests exercise persistence, source separation, the action registry, the MCP
server and the Desk's save and navigation guards; `byron-studio --selftest`
drives every user journey on the real window.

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
integrated. Native import/review/replay/reopen and private Author archive
roundtrip checks passed; scoped kits exclude translator notes and decisions.
Plan context, linked selection markers, and continuity checks passed. Scoped
kits project thread settlement at their bound and exclude future payoff dates.

Crash recovery and checkpoint restore in
[#94](https://github.com/jethac/byron/issues/94) passed native crash/restore/discard,
changed-base, unavailable-journal, and restore-to-new-folder checks. The save and
navigation corrections found in [#93](https://github.com/jethac/byron/issues/93)
are integrated and independently reviewed, including late save completions and
preserving undecided crash drafts after typing and reverting.
The writing layout correction in
[#96](https://github.com/jethac/byron/issues/96) is integrated: Desk uses the main
area, and narrow Desk/Canon panes stack their controls.

The combined Linux AppImage passed a synthetic author workflow: manual source
canon with citations, source-preserving fix-it fork, Unicode prose save/reopen,
explicit divergence review, private notebook, scoped export and kit diff,
Markdown/HTML/DOCX publishing, checkpoint creation and restore into a new copy.
The reference files remained unchanged. (That run was on the former React and
Tauri desktop.)

This is a verified local development build for the agreed author workflow.
The PRD and TDD also describe future work, including the graphical map and
embeddings; this is not a claim that the entire product roadmap ships.
See [Writing with Byron](docs/writing-with-byron.md) for the manual canon,
fix-it and writing workflow, and [#92](https://github.com/jethac/byron/issues/92)
for delivery evidence.

## Development

Install Rust 1.88 or newer. The Slint app needs, on Linux, the fontconfig and
xkbcommon development files (`libfontconfig1-dev`, `libxkbcommon-dev`); the
keychain tests need a Secret Service (gnome-keyring) on a session bus. The app
depends on the private jethaForge repository: use Git credentials with read
access to `splatterfacegames/jethaforge`, and see
[shared-stack authentication](scripts/configure-shared-stack-auth.sh) for CI
runners.

From the repository root:

```bash
cargo test --workspace --locked
cargo run -p byron-cli -- --help
```

The desktop app is its own Cargo workspace:

```bash
cargo build --manifest-path app/Cargo.toml --locked
cargo run --manifest-path app/Cargo.toml -- --open path/to/project.byron
BYRON_CLI=target/debug/byron cargo run --manifest-path app/Cargo.toml -- --selftest /tmp/byron-selftest
```

`--selftest <empty dir>` runs every user journey against scratch data in that
folder and exits 0 only if all of them pass; see [docs/slint-port.md](docs/slint-port.md).
The real-input checks (Japanese IME, NVDA) are in
[app/checks/README.md](app/checks/README.md). The native executable is
`byron-studio`; the CLI executable is `byron`. Projects use `byron.json` and
`canon.db`. Development model credentials belong in worker environments, never
project files. Writing and manual canon maintenance do not require model calls.

Releases (a Linux tarball, a Windows zip and a per-user Windows installer, each
self-tested as built) are made from tags; see [docs/releasing.md](docs/releasing.md).

## Layout

```
crates/byron-core/       Canon models, SQLite repositories, scoped retrieval, checker
crates/byron-studio/     Durable author services, project snapshots, forks, annotations
crates/byron-cli/        Command-line adapter
crates/byron-formats/    Project interchange, Markdown import, Markdown/HTML/DOCX publish
crates/byron-git/        Local checkpoint, log, and diff APIs
crates/byron-providers/  Optional provider adapters and role configuration
crates/byron-embed/      Embedding placeholder
crates/byron-app/        Application services, the action registry, the MCP server, the Desk model
app/                     The Slint desktop app (its own Cargo workspace) and its self-test
```

Scoped kits retain only the prose and canon visible at their bound. Importing a
Reader, Translator, or Drafter kit into a populated author project is refused to
protect full prose and unredacted canon. Use an Author archive for project updates;
scoped interchange remains supported into a separate empty store. New exports
record their scope in both the manifest and kit metadata.

Scoped scene Markdown carries the same provenance: importing its copied prose
into an existing same-ID scene is refused, while new-scene/empty-project imports
remain available. Full Author and published manuscript round trips are unchanged.

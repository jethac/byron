# Byron

A local-first studio for long-form serialized fiction and its translation.

Byron's central object is the **canon store**: every fact, name, relationship, and thread in a story, tagged with the chapter where it becomes true and the chapter where the reader learns it. The author writes against it, a continuity checker tests prose against it, and translators receive it as a chapter-scoped kit. Models, frontier or local, draft and critique against it with every retrieved fact visible before the call.

The planned desktop app follows the Housecat stack: the jethaForge workbench (React 19, Tauri 2, native multi-window), Rust, SQLite FTS5, embedded git. The current checkout is a Rust workspace with no frontend yet.

- [PRD.md](PRD.md) — product requirements and philosophy
- [TDD.md](TDD.md) — technical design; section 5 (canon format) is the load-bearing part
- [docs/author-workflow.md](docs/author-workflow.md) — how an author actually lives in it, day to day
- [SHERPA_ADVERSARIAL.md](SHERPA_ADVERSARIAL.md) — the audit that motivated the project

## Status

The canon-store foundation is implemented in `byron-core`: SQLite storage and repositories,
chapter-scoped reads, reveal gates, prose chunking, and FTS5 retrieval with entity hints.
The crate includes unit tests and scope-leak integration tests.

M0 targets a useful CLI with no UI and no model calls. `byron-cli` currently only parses
arguments; the providers, formats, git, and embedding crates are placeholders. The design
documents describe the intended product, including features that are not implemented yet.

## Development

From the repository root, with a Rust toolchain installed:

```bash
cargo test --workspace
cargo run -p byron-cli -- --help
```

## Layout

```
crates/byron-core/       Canon models, SQLite store, scoped repositories, reveal gates,
                        chunking, retrieval, and tests
crates/byron-cli/        CLI scaffold
crates/byron-providers/  Model provider placeholder
crates/byron-formats/    File format placeholder
crates/byron-git/        Version control placeholder
crates/byron-embed/      Embedding placeholder
```

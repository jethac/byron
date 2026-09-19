# Byron

A local-first studio for long-form serialized fiction and its translation.

Byron's central object is the **canon store**: every fact, name, relationship, and thread in a story, tagged with the chapter where it becomes true and the chapter where the reader learns it. The author writes against it, a continuity checker tests prose against it, and translators receive it as a chapter-scoped kit. Models, frontier or local, draft and critique against it with every retrieved fact visible before the call.

Built on the Housecat stack: the jethaForge workbench (React 19, Tauri 2, native multi-window), Rust, SQLite FTS5, embedded git.

- [PRD.md](PRD.md) — product requirements and philosophy
- [TDD.md](TDD.md) — technical design; section 5 (canon format) is the load-bearing part
- [docs/author-workflow.md](docs/author-workflow.md) — how an author actually lives in it, day to day
- [SHERPA_ADVERSARIAL.md](SHERPA_ADVERSARIAL.md) — the audit that motivated the project

Status: design. No code yet. M0 is a CLI with no UI and no model calls.

# Byron author studio delivery

## Agreed outcome

The author writes an Ace Combat fix-it themselves. Byron provides a usable local
writing desk, source canon reference, deliberate divergences, continuity tracking,
and durable project files. Linux on Omarchy is the lead platform. The existing
PRD, TDD, and author-workflow remain the product design; this document records the
delivery priorities agreed on 2026-10-10. No invented Ace Combat canon is bundled.

## Architecture and data

Keep Rust/SQLite as the authoritative store and Tauri 2/React 19 as the desktop
shell. Consume the same immutable jethaForge revision as Housecat. Put operations
in reusable Rust services, with thin CLI and desktop adapters. Use `.byron`
folders with human-readable JSONL/YAML/Markdown for interchange and checkpoints.
Scoped export must use the existing scope predicates and never expose notebooks,
future names, or proposed facts to readers/translators.

Source canon and the author's fix-it are distinct: facts record provenance and
source notes; intentional divergences must be visible, not silently overwrite
reference canon. Preserve the current facts schema where possible; an explicit
reference series and working-series fork with retained IDs is acceptable for the
initial implementation. The UI must make the distinction understandable.

## Writing workflow

Create/open a series, import Markdown, make chapters/scenes, write and save, close
and reopen without losing work, publish Markdown/HTML and then DOCX. A canon panel
supports entities, aliases, facts with validity/reveal positions and source notes,
and a reader-position preview. Authors can keep notebooks, plot bunnies, threads,
markers, and plans without invoking a model. Expose errors and pending writes;
switching scenes/projects and closing a window must not discard unsaved text.

Continuity checks surface evidence and positions. Deterministic checks cover early
reveals and overdue threads first; structured contradictions and missed beats
follow when enough structured data exists. Do not claim prose understanding from
simple word searches. Intentional divergences are recorded decisions, not findings
to automatically undo.

## Optional models

Model assistance is explicitly invoked and configurable. Show context before a
call; suggestions go to a scratch/review surface, never silently into prose or
asserted canon. The development workers use OpenCode, ai&, and GLM 5.3 Flash with
`AIAND_CORP_API_KEY` retrieved from BWS into process environment only. That
development credential is never shipped or written into project/config/log files.
App providers support local Ollama and OpenAI-compatible endpoints, with API keys
in the OS credential store. No model or provider is needed to write.

## Delivery order and independence

1. Durable format/project and CLI; deterministic checker; desktop UI scaffolding.
2. Shared project services and desktop IPC; complete writer-facing panels; Git and
   optional provider adapters.
3. Scoped kits/diffs and review round trips; optional extraction/Ask/critique;
   manuscript interchange; final integration and packaging.

Three workers run concurrently when their owned files do not overlap. Every
assignment, progress report, interface decision, blocker, and review goes through
GitHub issues in `jethac/byron`, per the author's instruction. Integrate commits
locally after review and tests. Do not push/merge/publish as an incidental step.

## Acceptance and evidence

- Existing Rust tests remain green; add genuine property coverage for scope leaks.
- Real on-disk create/save/reopen/export/import tests preserve Unicode prose and IDs.
- Scope tests prove notebooks/future facts/names do not leave scoped kits.
- Frontend tests cover editing, failed saves, navigation and source/fix-it labeling.
- Rust fmt/clippy/tests and frontend typecheck/lint/tests/build pass.
- A Linux desktop build launches and can complete create/write/save/reopen/export.
- Each advertised feature has a working path; document any unfinished roadmap item
  accurately rather than declaring the entire PRD complete without evidence.

## Scope boundaries

Writing and canon management take precedence over automated drafting. Source
research and the author's story ideas are separate work: do not download a canon
corpus or generate fic during software development. Housecat is a reference and
downstream consumer; its translation integration is tracked separately. Keep
platform support viable while verifying Linux first.

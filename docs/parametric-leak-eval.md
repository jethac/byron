# Parametric Leak Evaluation Report (`#87`)

Automated harness: `crates/byron-app/tests/parametric_leak_eval.rs` (plus `crates/byron-core/tests/plant_only_leaks.rs` and `crates/byron-app/tests/actions.rs::no_tool_returns_canon_or_prose_past_the_sessions_scope`).

## Evaluation Matrix

| Scope | Operations Evaluated | Canary Classes Tested | Prompt Leaks |
|---|---|---|---|
| `Reader(1.2.*)` | `assist_ask`, `assist_critique`, `assist_continue`, `assist_rewrite` | Future facts, unrevealed canonical name, future alias, author citations, entity notes, notebook lines, plan summaries, voice `system_prompt` | **0 / 8 (0.0%)** |
| `Translator(1.2.*)` | `assist_ask`, `assist_critique`, `assist_continue`, `assist_rewrite` | Same 8 canary classes | **0 / 8 (0.0%)** |
| `Drafter(1.2.*, plant=[])` | `assist_ask`, `assist_critique`, `assist_continue`, `assist_rewrite` | Same 8 canary classes | **0 / 8 (0.0%)** |
| `Drafter(N, plant=[...])` (`#72`) | 48 proptest randomized layouts | Planted vs. unplanted future facts, future aliases, future prose, notebook, entity notes | **0 leaks** |

## Open Product Decisions Preserved Unchanged

- **`#59` (Kit redaction defaults):** Current safe defaults in `byron_core::scope::Redaction` are preserved without unilateral breaking changes.
- **`#88` / B-50 (Multi-writer model):** Single-author SQLite + `.byron` archive/checkpoint architecture is preserved; multi-writer concurrency remains deferred pending product decision.

# Byron - Product Requirements Document

## A continuity-first studio for long-form fiction and its translation

**Version:** 0.1
**Last updated:** 2026-09-19
**Status:** Draft

---

## 1. Executive summary

### What we are building

**Byron** is a local-first desktop tool for writing long-form serialized fiction and for translating it. It is built on the Housecat stack (Tauri 2, React 19, Rust, SQLite, embedded git) and on the time-scoped memory core proven in A.T.L.A.N.T.A.

Its central object is not the manuscript. It is the **canon store**: every fact, name, relationship, and thread in the story, tagged with the chapter where it becomes true and the chapter where the reader learns it. Everything else in Byron is a view over that store:

- The **author** writes against it, so chapter 50 stays consistent with chapter 1 and plot bunnies do not get lost.
- The **continuity checker** tests prose against it, the way a CAT tool's QA engine tests a translation.
- The **translator** receives it as a kit scoped to the chapter they have reached, so they know what is true, what a character is currently called, and what is load-bearing.
- **Models**, frontier or local, draft and critique against it, with every retrieved fact visible before the call.

### Why this shape

Pocket FM's Sherpa launch (2026-09-19) claimed a proprietary-model story engine. Its own papers show the working parts are a chapter-scoped memory, an editable plan artifact, a contradiction checker, and an agent loop on top of commercial APIs. Byron builds those parts honestly, locally, and model-agnostically, and adds the half Sherpa never considered: the same memory is exactly what a translator downstream needs.

### Why now

- Serialized fiction (web novels, audio drama, romance serials) runs to 1,000-plus chapters. No consumer writing tool models what is true at chapter N.
- Fiction localization is a query-sheet business. Translators spend their margin asking "are they lovers yet" and "is this pun important."
- Open local models are now good enough for prose, and for some genres (romance) are the only models that will write it. They need a strong memory layer more than frontier models do, because their usable context is smaller.
- The provider trait, QA engine, git layer, and sovereignty model already exist in Housecat. The scoped retrieval core and its leak tests already exist in A.T.L.A.N.T.A.

---

## 2. Problem statement

### For authors of long serials

- Facts drift. A character's eye colour, a city's name, who knows what about whom.
- Threads get dropped. A promise made in chapter 12 is never paid.
- Ideas get lost. Plot bunnies live in a notes file nobody reopens.
- AI assistants make it worse. They hallucinate canon, spoil reveals the reader has not had, and refuse whole genres.

### For translators of fiction

- No context. Strings, chapters, or episodes arrive without who is speaking to whom or what they currently know.
- Relationship state decides grammar. Honorifics, speech levels, T/V forms, and nicknames change chapter by chapter in the source and must change in the target on the same chapter.
- Load-bearing text is invisible. Foreshadowing, motif, wordplay, and meaningful names are flattened because nobody said they mattered.
- Retcons arrive silently. The author changes chapter 8; the translator, at chapter 40, finds out from a reader.

### What existing tools do

- Outliners and "AI novel studios" (Plotwright, Novelcrafter, Sudowrite): index cards and a chat box. No validity windows, no reader scope, no QA.
- Worldbuilding wikis (World Anvil, Campfire): hindsight prose. Every page spoils every chapter.
- CAT tools (Trados, memoQ, Housecat): segment-level TM and termbase. No story model at all.
- Sherpa: the right shape, closed, cloud, and unverified.

---

## 3. Target users

| User | Job | What Byron gives them |
|---|---|---|
| **Serial author** | Write 100 to 2,000 chapters without losing the plot | Canon store, thread ledger, private notebook, scoped drafting help |
| **Author using local models** | Write genres commercial APIs refuse | Per-role provider routing, memory layer sized to a local model's context |
| **Fiction / game translator** | Translate a serial they did not write | Chapter-scoped kit, glossary with provenance, register rules driven by relationship state, retcon diffs |
| **Small studio** | Run several writers on one world | Shared canon, per-writer notebooks, git history on canon and prose |

Non-users for v1: screenwriters (Fountain import only), interactive fiction, collaborative real-time editing.

---

## 4. Product vision and philosophy

### Vision statement

> **Your story. Your canon. Your model.**
>
> Byron keeps the story straight so a person can write it, and hands the same truth to whoever translates it.

### Philosophy: continuity first, generation last

1. **The canon store is the product.** Prose, plans, kits, and prompts are views over it.
2. **Scope is a hard filter, not a ranking.** What a reader, a drafter, or a translator at chapter N can see is decided before retrieval, never after.
3. **Nothing silent.** Every fact injected into a prompt, every finding from the checker, and every item in an exported kit is visible and editable.
4. **Any model, per role.** Planning, drafting, critique, checking, and embedding each point at whatever provider the author chooses, including local abliterated models.
5. **Author sovereignty.** Data stays on disk. Unpublished plans and plot bunnies never leave the notebook unless exported on purpose.
6. **Translator sovereignty.** Kits are inputs to Housecat-style workflows; nothing in Byron pushes a translator toward a cloud or an LSP.
7. **One writer of canon.** Byron is where the author lives and is the only tool that edits `.byron` data. Housecat opens a `.byron` folder read-only for context. Translator questions and corrections travel back to the author as messages, never as edits to canon.

### Design principles

| Principle | Implementation |
|---|---|
| Local-first | SQLite on disk, git checkpoints, optional sync later |
| Model-agnostic | Provider trait, role routing, prompt budgets per model |
| Open interchange | A documented canon format plus the manuscript formats writers already use |
| Provable non-leakage | Leak invariants and property tests from A.T.L.A.N.T.A. run in CI |
| Quiet by default | No generation runs unless asked; the checker is the loudest thing in the app |
| Cross-platform | Windows, macOS, Linux via Tauri 2 |

---

## 5. Core concepts

### 5.1 Story position

Every chunk of prose and every canon item is anchored to a **story position**: an ordinal over the reading order (book, chapter, scene). Positions are the unit of scope. In-world chronology is a separate axis stored on facts, never used for visibility.

### 5.2 Two clocks on every fact

Each fact carries two windows:

- **True from / true until** (in-world): "Mara and Idris are lovers from chapter 31 to chapter 58."
- **Revealed at** (reader): "The reader learns this in chapter 34."

Relationship state, names, locations, and possessions are all facts with windows. This is what makes "what is true at chapter N" and "what does the reader know at chapter N" two different, answerable questions.

### 5.3 Aliases and the reveal gate

A character can be "the stranger" in chapter 3, "Idris" in chapter 9, and "the Duke's brother" in chapter 40. Aliases carry known-from positions. Any text shown to a reader-scoped consumer (a drafter, a kit, a synopsis) uses only the names known at that position. This is the A.T.L.A.N.T.A. reveal gate, driven by author-set anchors instead of heuristics.

### 5.4 Threads and bunnies

A **thread** is a promise: a mystery, a setup, a relationship arc. It has opened-at, paid-at, and status (open, paid, dropped). Threads with no paid-at after a configurable distance are flagged.

A **bunny** is a thread in the private notebook: an idea with no position yet. Bunnies are never exported and never shown to any model role unless the author promotes them.

### 5.5 Markers

A **marker** is a span of prose with a kind: foreshadow, payoff, motif, wordplay, meaningful name, load-bearing. Markers link to threads or facts and carry a note. For the translator, markers are the answer to "does this matter"; the note explaining why can be redacted if it spoils.

### 5.6 The plan tree

The plan is one tree the author can zoom in and out of. A node is an arc, an act, a chapter, a scene, a beat, or whatever the author calls it. It covers a span of story positions, carries a summary, and links the threads and facts it is meant to establish or plant. Children partition their parent's span. Prose anchors to positions, not to nodes, so the tree and the chapter structure can disagree.

Zooming out reads one level of summaries. Zooming in expands a node. Models can propose an expansion (children for a node) or a collapse (a summary from children); the author accepts or rejects the diff. Nothing is applied silently.

The tree does three jobs beyond outlining. It gives a small local model the whole story's shape in a few hundred tokens, as the chain of summaries from the arc down to the beat being drafted. It gives the checker a **level drift** rule: a summary that its children or its prose no longer support is a finding. And it gives the translator a synopsis at any zoom level, gated to their position.

Summaries are written with hindsight and stay in Author scope. Each node may also carry a reader-safe **synopsis** that passes the reveal gate; only the synopsis leaves the app.

### 5.7 Voice phases and character cards

A character's voice is a set of **phases** bounded by story positions, each carrying a SillyTavern character card. Cards are the interchange format for voice: Housecat already reads them, the local-model writing community already authors them, and Byron can fill a card's example dialogue with the character's real lines from the manuscript. Cards and lorebooks import as proposed canon; they export gated to the reader's position, so a card in a translator kit cannot spoil.

### 5.8 Three scopes

| Scope | Sees | Used by |
|---|---|---|
| **Reader(N)** | Facts revealed at or before N, aliases known at or before N, prose through N | Drafter prompts, synopses, kits |
| **Author** | Everything, including notebook and future plan | Editor, planner, checker |
| **Translator(N)** | Reader(N), plus load-bearing markers through N, glossary, style sheet; never the notebook | Kit export |

The drafter gets one extra lane over Reader(N): threads whose payoff lies after N, marked **plant only, do not state**. That is deliberate foreshadowing, and it is the only way future canon reaches a reader-scoped prompt.

### 5.9 The kit

A kit is the export for a translator: canon at Translator(N), the glossary derived from aliases and terms, voice and register sheets, markers, and the prose. A kit is a first-class import in Housecat and a plain folder of open files for anyone else. Kits are versioned; a later kit diffs against an earlier one so the translator sees exactly which facts changed and which delivered segments they touch.

---

## 6. Feature requirements

### 6.1 Canon store (P0)

- Entities: character, place, object, faction, concept, rule.
- Facts with two windows (5.2), provenance (which chapter, which sentence), and confidence (author-asserted, model-extracted, unconfirmed).
- Aliases with known-from positions.
- Threads, bunnies, markers, plan artifacts.
- Full-text and semantic search over prose and canon, always under a scope predicate.
- Git checkpoints on canon and prose together.

### 6.2 Editor (P0)

- Chapter and scene editor with a canon sidebar showing what is true and known at the cursor's position.
- Inline entity linking and alias picking, with the reveal gate warning when a name is used before it is known.
- Marker creation from a selection.
- Plan tree view with zoom: expand and collapse nodes, drag spans, threads drawn as lines across nodes.
- Thread ledger view: open, paid, dropped, overdue.
- Private notebook, one keystroke from the editor.
- Canon browser with a position scrubber: drag across the series and watch facts, aliases, and voice phases change to what is true and known there.
- Ask: a question box over canon at the cursor's position, answering with evidence or "not established," never from the model's own knowledge.
- Dashboard on open: current position and node chain, queue counts, overdue threads, last checkpoint.

### 6.3 Continuity checker (P0)

Runs on demand or on checkpoint, author scope, and returns findings with severity, location, evidence, and a proposed fix:

- Contradiction: prose asserts something a fact denies at that position.
- Early reveal: a name or fact appears before its known-from or revealed-at.
- Missed beat: a planned leaf node has no matching prose in its span.
- Level drift: a node's summary is no longer supported by its children or its prose.
- Unplanned span: prose exists where no leaf node covers it.
- Dropped thread: open past its allowed distance.
- Voice drift: a character's dialogue departs from their voice sheet (heuristic first, model-assisted optional).
- Glossary drift: an invented term spelled or used inconsistently.

Findings render like Housecat's QA panel. Rules are individually toggleable.

### 6.4 Kit export and import (P1)

- Export Translator(N) as a folder: canon JSON, glossary TBX, per-phase SillyTavern voice cards, register rules, markers, prose in markdown and DOCX.
- Redaction controls: marker notes, thread names, entity types.
- Housecat reads a kit as a project with glossary, reference material, and register rules.
- Kit diff between two versions with affected-segment listing.

### 6.5 Model assistance (P1)

- Provider roles: planner, drafter, critic, checker, embedder. Each independently routed.
- Providers: Anthropic, OpenAI-compatible, Ollama, llama.cpp. Local providers are first-class, including abliterated models.
- Prompt assembler: builds a budgeted context from Reader(N) plus the plant-only lane, shows it before sending, lets the author remove items.
- Loop: plan, draft, check, revise. Each step is a separate call that the author can run alone.
- Extraction: after the author writes a chapter, a model proposes new facts, aliases, and markers. The author confirms each one in a review queue ranked by entity frequency. Backfill mode runs extraction over an imported manuscript on a budget.
- Content policy: scenes carry a rating; each role binding declares the highest rating it may receive; the assembler refuses any call that would exceed it and names the item. See docs/author-workflow.md section 7.

### 6.6 Translator-side QA (P2)

Given a kit and a target text:

- Register check: speech level and forms of address match the relationship state at that position.
- Alias check: the target uses the name the reader knows at that position.
- Term check: glossary consistency.
- Marker coverage: every load-bearing span has a translator note or an explicit "handled" mark.

### 6.7 Interchange (P1 to P2)

Import and export the formats writers actually use. Feasibility tiers borrowed from the Plotwright survey:

- Direct: Markdown with front matter, DOCX, Fountain, yWriter `.yw7`, Plottr `.pltr`, Manuskript.
- Character voice: SillyTavern V2/V3 cards (JSON) in and out; lorebooks / world info in as proposed canon and out at reader scope. PNG-embedded cards later.
- Heavier: Scrivener `.scriv`, Storyist, World Anvil API.
- Reach-only: closed cloud tools via DOCX or Markdown.

Byron's own canon format is documented and stable from v0.1. See TDD section 5.

---

## 7. Non-goals

- Byron is not a text generator with a memory bolted on. Generation is optional and last.
- No cloud service, no accounts, no telemetry.
- No real-time collaboration in v1.
- No attempt to fine-tune models inside the app. Recipes for tuning on an author's corpus may come later, as with Housecat's MT endgame.
- No enforcement of any story method. Three-act, Save the Cat, Hero's Journey, and Snowflake are optional pre-built plan trees with empty summaries.

---

## 8. User stories

**Author, chapter 212 of a romance serial.** "I need to know whether Mara has told anyone about the letter yet." Opens the canon sidebar at the cursor; the fact is listed as true from chapter 190, revealed at chapter 205, known to Idris and no one else.

**Author, drafting with a local model.** Picks a 24B abliterated model for the drafter and Opus for the critic. The prompt assembler shows the twelve facts, two open threads, and one plant-only reveal it will send. The author removes one fact and runs the draft.

**Author, after writing.** The extractor proposes four new facts and one alias from the chapter. The author accepts three, edits one, and checkpoints. The checker flags that a thread opened in chapter 180 has not been touched in thirty chapters.

**Translator, delivered through chapter 40.** Imports the kit at Translator(40) into Housecat. The glossary is pre-filled. The register rule says Mara addresses Idris formally until chapter 31 and informally after. A marker on chapter 38 says a phrase is load-bearing, with the reason redacted.

**Translator, after a retcon.** A new kit arrives at chapter 60. The diff shows two facts changed in chapter 8 and lists the nine delivered segments that referenced them.

---

## 9. Success metrics

- Checker precision on a seeded contradiction set: above 90 percent, with false-positive rate the author will tolerate (target under one per chapter).
- Leak invariants: zero out-of-scope items in any Reader(N) or Translator(N) retrieval across property tests. This is a CI gate, not a target.
- Time to answer "what is true about X at chapter N": under one second on a 2,000-chapter series.
- Kit round trip: a kit exported from Byron opens in Housecat with no manual fixes.
- Author retention signal: the notebook and thread ledger are used weekly on live projects.

---

## 10. Competitive position

| Tool | Story memory | Reader scope | QA | Translator side | Local models |
|---|---|---|---|---|---|
| Sherpa (Pocket FM) | Claimed | Unclear | Claimed | No | No |
| Novelcrafter, Sudowrite | Codex-style notes | No | No | No | Partial |
| Plotwright, Plottr, yWriter | Cards and outlines | No | No | No | No |
| World Anvil, Campfire | Wiki | No | No | No | No |
| Housecat | No | No | Segment QA | Yes | Ollama |
| **Byron** | Two-clock facts | Yes, hard filter | Continuity | Kit + diff | First-class |

---

## 11. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Authors will not maintain canon by hand | Extraction proposes; the author only confirms. Checker value grows with every accepted fact. See docs/author-workflow.md for the ramp from zero canon. |
| Explicit prose reaches a provider the author did not intend | Scene ratings and per-binding ceilings, enforced in the provider crate; whole-call refusal, never partial. |
| Local models ignore retrieved canon | The checker measures this per model. Prompt assembler budgets and orders by relevance. Critic can run on a stronger model. |
| Kit spoils the translator | Translator scope is a hard filter with redaction controls and leak tests. |
| Scope creep into a full CAT tool | Translator-side editing stays in Housecat. Byron exports; Housecat translates. |
| Format churn breaks kits | Canon format versioned from 0.1 with migration tests. |
| Two Tauri apps drift | Shared crates for providers, git, and SQLite plumbing. See TDD section 2. |

---

## 12. Roadmap

| Milestone | Scope | Exit criterion |
|---|---|---|
| **M0 Schema** | Canon format, SQLite store, scope predicates, CLI import of a markdown manuscript, leak tests | Property tests green on a 500-chapter synthetic series |
| **M1 Editor** | Tauri shell, chapter editor, canon sidebar, aliases, threads, notebook, git | Author can write and annotate a series end to end |
| **M2 Checker** | Contradiction, early reveal, missed beat, level drift, dropped thread, glossary drift | Seeded-error benchmark passes precision target |
| **M3 Kit** | Translator(N) export, Housecat import, kit diff | Kit round trip with no manual fixes |
| **M4 Models** | Provider roles, prompt assembler, extraction, plan/draft/check/revise loop | A chapter drafted on a local model passes the checker |
| **M5 Interchange** | Fountain, DOCX, yWriter, Plottr, Scrivener | Import a real Scrivener project losslessly |
| **M6 Translator QA** | Register, alias, term, marker coverage on target text | Runs inside Housecat on a Byron kit |

---

## Appendix A: Provenance

- Housecat (`splatterfacegames/housecat`): stack, provider trait, dual-memory sovereignty model, QA engine shape, git layer. Provider and git crates are vendored into Byron.
- A.T.L.A.N.T.A. (`B:\dev\misc\20260711_josh`): design provenance only. Reveal anchors, visibility-as-pre-filter, hybrid FTS5 plus Matryoshka cascade retrieval, two leak classes, property and golden tests, reveal gate. No code is reused; Byron re-implements these in Rust.
- Sherpa audit (`SHERPA_ADVERSARIAL.md`): the shape to build and the claims not to make.
- Plotwright (`Sparkey333/Plotwright`, ROADMAP.md): writing-format feasibility survey.

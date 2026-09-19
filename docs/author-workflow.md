# How an author uses Byron

**Status:** Design, 2026-09-19. Companion to PRD.md section 5 and TDD.md sections 3 to 7.

This document works through what living in Byron is actually like, day to day, for the kinds of authors it is for. It exists to catch design errors that only show up when you imagine the tool being used at cadence, by someone who does not want to maintain a database.

---

## 1. The governing constraint: cadence

The authors Byron is for publish a chapter a day, or several a week, for years. A chapter is 1,500 to 3,000 words. They write in Word, Google Docs, or Scrivener with a notes file they stopped updating around chapter 60. They do not have time to maintain a bible, and the ones who try burn out on it.

So the first rule of the author workflow: **the author never has to write canon by hand to get value.** Canon is proposed by extraction and confirmed by the author in a queue. The tool must be useful on day one with zero canon, more useful at 30 percent canon, and only reach its full shape at high coverage. Every feature below is judged against that ramp.

The second rule: **everything the author does is already positioned.** Because they are writing at a story position, every note, marker, thread, and fact they create inherits it. The time-scoping that makes Byron different costs the author nothing. It is a side effect of writing in the right place.

---

## 2. Who shows up

| Author | Habit | What they touch in Byron |
|---|---|---|
| **Cadence writer** | Writes today's chapter, publishes, repeats. Plans one arc ahead at most. | Desk, review queue, checker, publish. Tree stays shallow. |
| **Planner** | Outlines top-down before drafting. | Map first, then Desk. Planner role for expansion. |
| **Local-model writer** | Drafts on an abliterated model for genre reasons. | Providers, the assembler's itemised context, critic on a stronger model. |
| **Migrator** | 400 chapters already exist somewhere else. | Import, backfill, review queue for weeks. |
| **Studio lead** | Several writers on one world. | Canon and Map shared; notebooks per writer; kits. |

Most real authors are two of these at once. The cadence writer who is also drafting on a local model is the centre of the target.

---

## 3. Surfaces

Byron has seven surfaces. Each is a view over the same store at some position and scope.

| Surface | What it shows | Scope |
|---|---|---|
| **Desk** | The editor for one scene, with the canon sidebar at the cursor's position | Author |
| **Map** | The plan tree, zoomable; threads drawn as lines across nodes | Author |
| **Canon** | Entities, facts, aliases, phases, with a **position scrubber** | Author, or Reader(N) preview |
| **Ledger** | Threads: open, overdue, paid, dropped; bunnies in a separate pane | Author |
| **Queue** | Extraction proposals, checker findings, translator notes, planner diffs, waiting for a decision | Author |
| **Kits** | Exports, their scopes, diffs between them | Translator(N) preview |
| **Providers** | Role bindings, budgets, content policy | n/a |

The position scrubber on Canon deserves a sentence. It is a slider across the series. Drag it and the entity list, every fact, every alias, and every voice phase changes to what is true and known at that position. It is the same mechanism the kit export uses, made visible. Authors use it to answer "what did the reader know at chapter 40" without reading chapter 40, and it is the fastest way to catch a reveal placed in the wrong chapter.

---

## 4. A writing day

### 4.1 Open

The series opens on a small dashboard, not on the editor:

- Where you are: the last position written, its node chain (arc, act, chapter).
- What is waiting: queue count, split by kind. Extraction proposals from yesterday's chapter, any checker findings, any translator notes.
- What is overdue: threads past their gap, and the nearest node whose summary the checker thinks has drifted.
- Last checkpoint, and whether the working tree differs from it.

This is deliberately the first screen because the cadence writer's failure mode is "I forgot what I set up." Thirty seconds here replaces re-reading three chapters.

### 4.2 Triage, two minutes

Work the queue, or skip it. Nothing blocks writing. But the queue is ordered so the two-minute version is worth doing:

1. Extraction proposals from the last chapter, grouped by entity, most-mentioned entity first. Each is a one-line triple with the sentence it came from. Accept, edit, reject. A keyboard flow: accept is one key, edit opens the fact.
2. Checker findings on the last chapter, errors before warnings.
3. Anything from the translator.

Proposals that are not decided do not disappear and do not get used. They sit with `Proposed` confidence, invisible to the reveal gate and to kits, until decided. The cost of ignoring the queue is that the checker knows less, not that anything goes wrong.

### 4.3 Place the chapter

Two paths.

**Cadence path.** "New chapter" creates the next chapter position and a leaf node under the current lowest open node in the tree, span set to that chapter, summary empty, status Planned. The author types a one-line intention into the summary or leaves it. If they leave it, the node is still there for extraction to fill later.

**Planner path.** The author is on the Map. They pick the leaf they planned last week, read its summary and its ancestors, and open it on the Desk. The Desk shows the node's summary, its facts to establish, and its facts to plant above the editor.

Either way the author is now at a position, in a node, with the tree above them.

### 4.4 Write

The editor is plain. The sidebar is where the model lives.

**Canon at cursor.** As the author types, entity mentions are linked (an alias match, confirmed by a hover or ignored). For each linked entity the sidebar shows: the alias the reader knows here, the relationship facts true here, the current voice phase, and the open threads it touches. The sidebar never shows facts from later positions in this pane; those are one click away under "later," dimmed, so the author can check what they are foreshadowing.

**Reveal-gate warnings, inline.** A name used before its `known_from` gets an underline and a one-line explanation: "the reader does not learn this name until 9.2." This is the single most valuable no-model feature in the tool, and it only works once aliases have known-from positions, which is why extraction proposes them.

**Ask.** A question box over the canon at this position. "Has Idris seen the letter." The answer is a short line plus the facts it rests on, with IDs, and a "not established" answer when the store does not know. This is ordinary Reader(N) retrieval over facts with a small model on top, and it replaces the notes-file scroll that eats a cadence writer's afternoon. Ask is also how the author discovers gaps: "not established" is an invitation to add the fact.

**Marking.** Select text, mark it: foreshadow, motif, load-bearing, wordplay. Two keystrokes. A marker with no thread attached is fine; the Ledger will show orphan markers later.

**Bunnies.** A hotkey drops the current thought into the notebook without leaving the editor. No position, no export, no model. This is the plot-bunny hutch, and it is one keystroke because the alternative is the author losing the idea.

### 4.5 Model help, when wanted

Nothing runs unless asked. When asked, four verbs, each a separate call the author can run alone:

- **Continue.** Draft the next passage in this leaf. The assembler shows its itemised context first: the leaf, the ancestors lane, plant-only facts, relationship facts, open threads, voice cards for who is on stage, the last paragraphs. The author removes items. Then the drafter runs. Output lands in a scratch pane beside the editor, never in the manuscript, with a diff-style accept.
- **Rewrite selection.** Same, scoped to a selection, with an instruction ("in Mara's voice," "tighter," "from Idris's side").
- **Critique.** The critic reads the current scene against the same context and returns notes, not edits.
- **Ask**, above.

For the local-model writer, the itemised context is the whole product. A 24B model at 16k tokens gets maybe 4k of context after the prose window, and the author can see exactly what those 4k are. The ancestors lane is what keeps the model oriented when the facts budget is small.

### 4.6 Finish the chapter

Marking the scene Written triggers three things, all cheap and all cancellable:

1. **Extraction** runs in the background on the new prose and files proposals in the queue. It is told what is already known, so it proposes only new triples and aliases.
2. **The checker** runs the no-model rules immediately (early reveal, glossary drift, unplanned span, dropped threads) and the model-backed rules (contradiction, level drift on the containing nodes) if a checker role is bound. Findings go to the queue and to the gutter of the editor.
3. **Checkpoint prompt.** One line; the author accepts the default message or writes one. This is the git commit, and it writes the `.byron` export folder, so every checkpoint also proves the interchange format still works.

Then **publish**: export the chapter as Markdown, HTML for pasting into a serial platform, or DOCX. Publishing is an export, not a state; Byron does not talk to platforms.

### 4.7 The weekly zoom-out

Once a week or once an arc, the author goes to the Map and zooms out:

- Read the act at summary level. If a summary is empty because the cadence path never filled it, **Collapse** proposes one from the chapters below; accept, edit, or reject.
- Level-drift findings show where the prose has wandered from the plan. Either the plan updates (accept the proposed summary) or the prose is wrong (open the chapter).
- The thread map shows each thread as a line. Gaps are visible before they become overdue warnings.
- Bunnies get promoted to threads here, because this is where the author can see where a bunny would fit.
- If a translator is attached, **export a kit** at the last published chapter. The kit diff against the previous one is shown before export, so the author sees what the translator is about to learn changed.

---

## 5. The migrator's first month

This is the hardest onboarding and the most common one. Four hundred chapters exist in Scrivener or a folder of Docs.

**Day one.** Import. Chapters become positions. The tree gets one root and one flat layer of chapter nodes, labelled from headings, summaries empty. Nothing else. The editor, git, publish, notebook, and Ledger all work. The author can write chapter 401 today.

**Background.** Backfill extraction walks the manuscript from chapter 1 with a budget the author sets (chapters per hour, or a token cap on a paid provider, or "overnight on the local model"). Proposals accumulate in the queue, grouped by entity, ranked by how often the entity appears. The author reviews the twenty characters who matter first and ignores the rest for now.

**Week one.** Aliases are the priority, because the reveal gate is the first rule to become useful and it only needs aliases. Backfill proposes an alias with `known_from` set to the first chapter it appears in, which is usually right. The author corrects the ones where the name appears in narration before a character learns it.

**Weeks two to four.** Relationship facts, then everything else. Level of effort is the author's choice; the tool never nags beyond the dashboard count.

**What the tool must not do.** Auto-accept anything. Backfill on a 400-chapter serial will propose thousands of triples and a fraction will be wrong, and a wrong asserted fact is worse than a missing one because the checker will defend it. An opt-in exists for auto-accepting low-stakes predicates (hair colour, hometown) at high confidence, off by default.

---

## 6. Retcons

The author edits chapter 8 to change who was in the room.

1. Facts with provenance in the edited chunks are flagged **stale** in the queue: "this fact came from text you changed." The author re-asserts, edits, or deletes each.
2. If a fact's window moves, the checker re-runs early-reveal and contradiction on every chunk that mentions the subject entity after the old and new positions.
3. Level drift runs on the nodes containing chapter 8 and their ancestors.
4. The next kit diff lists the changed facts and, via chunk IDs, the translated segments they touch.

Retcons are the reason canon has provenance down to the chunk. Without it, step one is impossible and the author has to remember what they changed.

---

## 7. Content policy and providers

The local-model writer's real constraint is not capability, it is which text may go where. A scene may be explicit. The author may be fine sending it to a local model and not to a hosted API, or fine with one hosted API and not another.

- Scenes carry a **rating** tag (author-defined ladder, default: general, mature, explicit).
- Each role binding declares the ratings it may receive.
- The assembler refuses to build a context that would send a scene, a chunk, or a voice card containing example lines above a provider's ceiling, and says which item tripped it.

So an author can bind the drafter and critic to a local model with no ceiling, the extractor to a hosted model at "mature," and the embedder to the local ONNX runner. The checker's contradiction rule then runs where the prose is allowed to go. This is a routing rule, not a moral one, and it is visible in the itemised context like everything else.

---

## 8. What the author should never have to do

- Write a fact by hand to make the sidebar useful. Extraction proposes; the author decides.
- Decide a position. Everything inherits it from where they are writing.
- Read a spoiler in their own tool by accident. Author scope shows later facts only under "later," dimmed.
- Wonder what a model was sent. The itemised context is shown before every call.
- Lose an idea. One keystroke to the notebook.
- Maintain the plan to keep writing. Empty summaries are legal; collapse fills them later.
- Learn git. Checkpoints are a prompt with a default message.
- Touch a translator's tool. Kits go out; notes come back into the queue.

---

## 9. Where this design might be wrong

- **The queue could become a chore.** If extraction proposes too much, the author stops reviewing and canon coverage stalls. Mitigation: proposals are ranked by entity frequency and capped per chapter, and the dashboard shows coverage rather than backlog, so the author sees the benefit rather than the debt. This needs testing on a real serial before M2 is called done.
- **Aliases are load-bearing and subtle.** "Known from" for a name in third-person narration is a judgment call authors will disagree with the extractor about. The reveal gate should have a per-entity "narration may use canonical name" switch for authors who name characters before the cast does.
- **Level drift may fire too often for cadence writers** whose summaries are stubs. Mitigation: the rule skips nodes with empty summaries, and the collapse operation is the fix rather than a rewrite.
- **Ask may be trusted too much.** A confident wrong answer over a thin store is worse than no answer. Ask must show its evidence and say "not established" readily, and it must be scoped to the store, never to the model's own knowledge.
- **The Map may be ignored by cadence writers entirely.** That is fine. The tree still exists as one flat layer, the ancestors lane still works with one ancestor, and nothing else depends on the Map being used.

---

## 10. Beyond the author

Two consumers of the same store fall out of this design without new machinery and are worth naming:

- **Beta readers.** A Reader(N) build of Ask over the author's own book. "What do I know so far" for someone at chapter 40, with no spoilers by construction. This is A.T.L.A.N.T.A.'s use case pointed at an unpublished manuscript.
- **The author's future self.** Coming back to a series after a year off is the migrator's problem in miniature. The dashboard, the Map at zoom-out, and Ask at the last position are the re-entry ramp.

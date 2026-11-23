# Byron - Technical Design Document

**Version:** 0.1
**Last updated:** 2026-09-19
**Status:** Draft. Section 5 (canon format) is the load-bearing part; everything else can move.

---

## 1. Architecture overview

```
TAURI SHELL (native windows via jethaForge host plugin)
├── FRONTEND (React 19 + TypeScript, jethaForge WorkspaceShell)
│   ├── panels/     Desk, Map, Canon, Ledger, Queue, Kits, Providers — registered panel IDs
│   ├── actions/    one action catalog shared by menus, palette, and hotbox
│   ├── stores/     project, editor, canon, scope, checker, providers (Zustand + React Query)
│   └── lib/api.ts  Tauri IPC bindings
│
└── RUST BACKEND (Tokio)
    ├── commands/   Tauri IPC handlers, thin
    ├── byron-core  model, store, scope compiler, retrieval, checker
    ├── byron-providers  provider trait, role router, prompt assembler
    ├── byron-formats    canon format, kits, manuscript import/export
    ├── byron-git        libgit2 checkpoints (shared lineage with Housecat)
    └── byron-embed      EmbeddingGemma via ONNX, query-side encoding
```

Everything below the IPC layer is a library crate with no Tauri dependency.

### 1.0 jethaForge

Byron is built on [jethaForge](https://github.com/splatterfacegames/jethaforge) (`@jethac/tools-frontend-stack` on npm, `tools-frontend-host-tauri` on Cargo), the same way Housecat is. jethaForge owns the workbench: shell, docking, tabs, floating and native windows, saved layouts, palette, menus, settings screen, theme tokens, and the shared controls (Button, Input, Select, Modal, toast). Byron supplies panel registrations, the action catalog, setting definitions, and everything domain-specific.

What Byron takes, matching Housecat's adoption:

- `WorkspaceShell` with the seven surfaces registered as stable panel IDs. Desk and Map are the two an author will want in separate native windows, which the host plugin provides.
- Shared controls and theme tokens; no copied token table.
- `createTauriWindowHost`, `createOwnerSession`, `createHandoffGuard`, `createPendingWrites`, `createEditAuthority` for editing across native windows. Byron's project authority is the SQLite store; the Desk's scene text is the document that must be frozen and flushed before a panel transfers.
- `SettingsScreen.extensionSections` for provider bindings, with keys staying in the OS keychain.

What Byron does not take:

- **FlatBuffers contracts for the canon format.** The `.byron` folder stays JSONL, YAML, and Markdown because it is git-tracked and read by humans and by Housecat. Housecat likewise does not use the contracts crate in its own source. If Tauri IPC ever needs binary records, that is an internal decision that does not touch the interchange format.
- **`tools-frontend-store`.** It stores opaque bytes; Byron's canon needs queryable tables and FTS5. Its job and attempt machinery may become the right home for backfill and embedding runs later, and that is noted on the relevant issues rather than decided here.
- **Viewports.** Nothing in Byron is 2D or 3D geometry. The Map is a tree, drawn as an ordinary panel.

Dependency pinning follows jethaForge's adoption doc: the same immutable commit in `package.json` and `Cargo.toml`, lockfiles committed, CI reading the private library through a dedicated read-only deploy key, as Housecat does. A `byron` CLI binary exercises the same crates for import, export, check, and leak tests, and is the M0 deliverable.

### 1.1 Data flow: author writes a paragraph

```
Editor keystroke
→ editorStore (optimistic)
→ debounced IPC update_scene_text(scene_id, text)
→ byron-core: scene_repo.update, chunker re-chunks the scene, FTS5 rows updated
→ embed queue (background): re-embed changed chunks
→ canon sidebar query: facts_at(position, scope=Author) for entities mentioned
→ response: sidebar state + reveal-gate warnings
```

### 1.2 Data flow: drafter call

```
Author clicks Draft on leaf node L (span within chapter N)
→ scope = Reader(N-1) ∪ PlantOnly(N)
→ retrieval: entities in L and its ancestors → facts_at, aliases_at, open threads, last K paragraphs
→ prompt assembler: budget by drafter role's context window, ranked, itemised
→ UI shows the itemised context; author removes items
→ provider call (role: drafter)
→ draft lands in a scratch scene, never in the manuscript, until accepted
→ optional: checker runs on the draft at Author scope
```

---

## 2. Relationship to Housecat

Byron and Housecat are separate applications with a shared workspace of crates. The split:

| Crate | Owner | Notes |
|---|---|---|
| `providers` | shared | Housecat's `MtProvider` generalised to `Provider` with a role-agnostic `complete` and `embed`. DeepL stays as an MT-only impl. |
| `vcs` | shared | libgit2 wrapper: checkpoint, branch, diff, log. |
| `sqlite-plumbing` | shared | connection pool, migrations, FTS5 helpers. |
| `byron-core`, `byron-formats`, `byron-embed` | Byron | |
| jethaForge (`@jethac/tools-frontend-stack`, `tools-frontend-host-tauri`) | upstream, git-pinned | Workbench shell, controls, native windows, owner session. Consumed, never vendored. See 1.0. |
| `housecat-core` (TM, fuzzy, segment QA) | Housecat | Reads Byron kits via `byron-formats`. |

**Decision (2026-09-19):** Byron vendors copies of Housecat's provider and git crates from the start. No shared workspace, no extraction task. The two copies are reconciled by hand before M3, when the kit import lands in Housecat. If they have diverged usefully by then, that is information about what a shared crate should look like; if not, extraction is cheap.

**Reconciliation (2026-11-23, issue #57): no shared crate; the rows `providers`, `vcs` and `sqlite-plumbing` above are not built.** What actually shipped differs from the 2026-09-19 plan: the vendored copies (branch `devin/wf-vendor`, Housecat `bf7c509`) were never merged. `byron-providers` and `byron-git` on main are purpose-built and share no code with Housecat:

| | Byron | Housecat (`housecat-core`, master `5158c36`) |
|---|---|---|
| Providers | `byron-providers`: role-agnostic async `Provider { complete, embed }`, one OpenAI-compatible adapter, `Role`/`RoleBinding`, keychain helpers. About 530 lines. | `mt/`: `MtProvider { translate, translate_batch, supports_language, … }` with DeepL, Ollama and OpenAI adapters, language-code mapping, prompt-reference escaping. About 51 kB. |
| Git | `byron-git`: `init`, `checkpoint`, `log`, `diff`, plus safe tree extraction for checkpoint restore, with secret exclusion. About 450 lines. | `git/`: a `GitRepo` type with branches, merge and conflict handling, rollback, revert, commit graph, LFS tracking, ref-to-ref compare. About 61 kB. |

The two sides solve different problems (drafting roles against a canon store; machine translation of segments, and a translator's branch workflow), so there is nothing to extract that both would use unchanged. Neither crate is on the path between the apps: Housecat depends on `byron-formats` (and through it `byron-core`) only. What must stay aligned is the native dependency set, because both end up in one Cargo graph inside Housecat: `rusqlite` 0.32 (`libsqlite3-sys` is a `links` crate, so the two repos must stay on the same minor), and for the crates Housecat does not pull, `git2` 0.19 and `reqwest` 0.12 are the same on both sides today. Bump `rusqlite` in both repos together.

**Decision (2026-09-19):** Byron contains no A.T.L.A.N.T.A. code. The scope compiler, reveal gate, hybrid retrieval, and leak tests are re-implemented in Rust from the design documents. A.T.L.A.N.T.A. is design provenance only, and its Python is not a sidecar, a reference build, or a vendored dependency at any milestone.

### 2.1 Read/write boundary

Byron has full read and write on `.byron` data and is the only tool that does. Housecat opens a `.byron` folder (a kit, or any export) **read-only**: it reads `byron-formats` types, builds its glossary, register rules, and reference panels from them, and stores chunk IDs on segments for kit diffs. It never mutates the folder. The scope that made the folder safe to hand over was applied in Byron at export; Housecat has no scope logic and no notebook code path, because the data it sees never contained either. A translator's queries and corrections are captured in Housecat as notes keyed by fact or chunk ID and delivered back to the author as a file for Byron to import into its review queue.

---

## 3. Core model

### 3.1 Story position

```rust
/// Ordinal over reading order. Comparable; the unit of scope.
pub struct Position {
    pub book: u16,
    pub chapter: u32,
    pub scene: u16,
    pub para: Option<u32>,   // set on chunks and markers, None on canon items
}
```

Positions are compared lexicographically. A series is a total order of positions. Reordering chapters rewrites positions in one transaction and is checkpointed.

In-world time is a separate optional field on facts and events (`when: Option<StoryTime>`), a free-form ordered label the author defines. It is never used by any scope predicate.

### 3.2 Entities and aliases

```rust
pub enum EntityKind { Character, Place, Object, Faction, Concept, Rule }

pub struct Entity {
    pub id: EntityId,
    pub kind: EntityKind,
    pub canonical: String,        // author-facing name, may itself be a spoiler
    pub notes: String,            // author scope only
}

pub struct Alias {
    pub entity: EntityId,
    pub name: String,
    pub known_from: Position,     // reader learns this name here
    pub known_until: Option<Position>,
    pub register: Option<String>, // "formal", "pet name", "title", free-form
}
```

The reveal gate rule: in any Reader(N) rendering, an entity is referred to by the alias with the greatest `known_from <= N` that is not expired. If none exists, the entity is genericised by kind ("a stranger", "a city") or the sentence is dropped. This is the A.T.L.A.N.T.A. gate with author-set anchors, so the genericisation lexicon is a per-project table rather than a hard-coded one.

### 3.3 Facts

```rust
pub struct Fact {
    pub id: FactId,
    pub subject: EntityId,
    pub predicate: String,                 // controlled vocabulary + free-form
    pub object: FactObject,                // Entity(EntityId) | Literal(String)
    pub true_from: Position,               // in-world
    pub true_until: Option<Position>,
    pub revealed_at: Position,             // reader clock
    pub known_by: Vec<EntityId>,           // in-world knowledge, optional
    pub provenance: Provenance,            // Author | Extracted{model, chunk} | Imported{source}
    pub confidence: Confidence,            // Asserted | Proposed | Disputed
    pub note: String,
}
```

Relationship state is a fact with a relationship predicate and windows. "Mara and Idris are lovers from ch31" is `Fact{subject: mara, predicate: "lovers_with", object: Entity(idris), true_from: 31.0.0, revealed_at: 34.2.0}`. Register rules for translators read these directly.

`revealed_at >= true_from` is not required. A fact can be revealed as backstory (revealed at 40, true from 1).

### 3.4 Threads, bunnies, markers

```rust
pub enum ThreadStatus { Bunny, Open, Paid, Dropped }

pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub status: ThreadStatus,
    pub opened_at: Option<Position>,   // None while Bunny
    pub paid_at: Option<Position>,
    pub max_gap: Option<u32>,          // chapters before "overdue"
    pub load_bearing: bool,
    pub entities: Vec<EntityId>,
    pub notes: String,                 // notebook; never exported
}

pub enum MarkerKind { Foreshadow, Payoff, Motif, Wordplay, MeaningfulName, LoadBearing, Note }

pub struct Marker {
    pub id: MarkerId,
    pub span: Span,                    // chunk id + byte range
    pub kind: MarkerKind,
    pub thread: Option<ThreadId>,
    pub fact: Option<FactId>,
    pub note: String,
    pub note_visibility: NoteVisibility, // Author | Translator | Reader
}
```

Bunnies have no position, so no scope predicate can ever admit them. This is enforced by the type, not by a filter.

### 3.5 Voice phases

A character's voice changes over a story. Byron models this as **phases** on an entity, bounded by story positions, each carrying a SillyTavern character card.

```rust
pub struct VoicePhase {
    pub id: PhaseId,
    pub entity: EntityId,
    pub label: String,               // "before the exile", "as Duke"
    pub from: Position,
    pub until: Option<Position>,     // None = current
    pub card: CharacterCardData,     // SillyTavern V2/V3 `data` payload, unknown keys preserved
    pub examples_from_prose: bool,   // fill mes_example from linked dialogue chunks in [from, until)
}
```

This is Housecat's phase model with a story clock. Housecat marks boundaries by hand or by agent proposal because it has no story; Byron sets them from positions, and a kit delivers them to Housecat as human-decided boundaries.

Card field mapping on export:

| Card field | Byron source |
|---|---|
| `name` | Alias known at the phase's `from` (never the canonical name, which may spoil) |
| `description`, `personality` | Author-written voice sheet for the phase |
| `scenario` | Phase label plus a Reader(N)-gated one-line situation |
| `mes_example` | Real dialogue lines from chunks in the phase window, gated to the export scope |
| `creator_notes` | Notes for translators, the field Housecat already reads for that purpose |
| `system_prompt` | Optional drafter voice instructions; stripped from Translator exports |
| `character_book` | Optional lorebook: the entity's facts revealed by the export position, for chat use |
| `extensions.byron` | `{ entity, phase, from, until, exported_at_scope }` |

Cards are JSON only for now, matching Housecat. PNG-embedded cards are a later import.

### 3.6 Plan tree

The plan is one tree, not fixed levels. A node has a label the author chooses, a span of story positions, and the links a beat needs. Zooming out reads one level of summaries; zooming in expands a node.

```rust
pub struct PlanNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,          // None = series root
    pub order: u32,                      // among siblings
    pub label: String,                   // "arc", "act", "chapter", "scene", "beat", or anything
    pub span: (Position, Option<Position>), // [from, until); until None = open-ended
    pub summary: String,                 // author scope only; written with hindsight
    pub synopsis: Option<String>,        // reader-safe, passes the reveal gate; the only text that leaves the app
    pub synopsis_provenance: Provenance, // Author | Extracted{model}; Proposed until accepted
    pub threads: Vec<ThreadId>,
    pub facts_to_establish: Vec<FactId>, // become true / revealed within this span
    pub facts_to_plant: Vec<FactId>,     // the plant-only lane
    pub status: NodeStatus,              // Planned | Drafted | Written | Cut
}
```

Invariants, enforced on write and checked by the build-invariant tests:

- A child's span lies within its parent's span.
- Siblings are ordered by `order` and their spans do not overlap. Gaps are allowed; a gap is unplanned story.
- Prose anchors to positions, never to nodes. The tree and the manuscript's chapter structure may disagree: an act may span thirty chapters, a beat half a scene. `nodes_at(position)` returns the chain of nodes whose spans contain it, root to leaf.
- Leaves are the drafting unit. A drafter call targets one leaf node.

Operations, all proposals the author accepts as diffs:

- **Expand.** Planner role produces children that partition a node's span, each with a summary. This is the Snowflake-style step, available at any node.
- **Collapse.** Planner role produces a summary from a node's children.
- **Synopsise.** Checker role drafts a reader-safe synopsis from a summary, the facts revealed within the span, and the aliases known at the span's end.

Story-method templates (three-act, Save the Cat, Hero's Journey, Snowflake) are pre-built trees with empty summaries. None is enforced.

### 3.7 Prose and chunks

```rust
pub struct Scene { pub id, pub position: Position, pub title, pub text: String, pub status: SceneStatus }

pub struct Chunk {
    pub id: ChunkId,
    pub scene: SceneId,
    pub position: Position,            // with para set
    pub text: String,
    pub entities: Vec<EntityId>,       // linked mentions
    pub embedding: Option<[f16; 768]>, // Matryoshka; truncated to 256 for coarse scan
}
```

Chunking is paragraph-based with a soft cap, following the A.T.L.A.N.T.A. chunking design. Chunks are the retrieval and marker unit. Scenes are the editing unit.

---

## 4. Scope compiler and retrieval

### 4.1 Predicates

```rust
pub enum Scope {
    Author,
    Reader { upto: Position },
    Translator { upto: Position, redact: Redaction },
    Drafter { upto: Position, plant: Vec<FactId> },
}
```

Each scope compiles to a SQL `WHERE` fragment applied to every table before any search runs:

| Table | Reader(N) | Translator(N) | Drafter(N, plant) |
|---|---|---|---|
| facts | `revealed_at <= N` | same | same, `OR id IN plant` (tagged PlantOnly in output) |
| aliases | `known_from <= N AND (known_until IS NULL OR known_until > N)` | same | same |
| threads | `status != Bunny AND opened_at <= N` | same, minus `notes` | same |
| markers | `position <= N` | same, `note` shown only if `note_visibility >= Translator` | same |
| voice phases | `from <= N`; `mes_example` from chunks `<= N`; `name` = alias at N | same, `system_prompt` dropped | same, `system_prompt` kept |
| chunks | `position <= N` | same | same |
| plan nodes | `synopsis` only, `span.from <= N` | same | leaf `L` plus its ancestors' `summary` (Author text; the drafter is an author-side role) |
| entity.notes, thread.notes | never | never | never |

Author scope is the identity predicate.

### 4.2 Retrieval

Hybrid, as in A.T.L.A.N.T.A.:

1. Apply scope predicate to produce the visible subset.
2. Lexical leg: FTS5 over visible chunks and fact notes.
3. Semantic leg: exact scan over visible chunk embeddings at 256-d, re-rank top-K at 768-d.
4. Reciprocal-rank fusion, then structured boosts (entities named in the target node and its ancestors, open threads).

No approximate nearest-neighbour index. Exact scan over the visible subset is fast enough for the sizes involved (a 2,000-chapter series at ten chunks a chapter is 20,000 vectors, roughly 10 MB at 256-d f16) and keeps the candidate set auditable, which is what the leak tests need.

### 4.3 Prompt assembler

Input: role, scope, target plan node, entities of interest, budget in tokens.

Output: an ordered list of `ContextItem { kind, id, text, tokens, reason }` that fits the budget, plus the rendered prompt. The list is what the UI shows before the call. Order: the target node, then its ancestors' summaries root-first (the **ancestors lane**: four or five short paragraphs that carry the whole story's shape, which is how a 16k-context local model learns where chapter 212 sits), plant-only facts, relationship facts for entities in the node, other facts by retrieval rank, open threads touching these entities, voice cards for speaking characters, last K paragraphs.

Budget is per role and per provider. A 24B local model at 16k usable context gets a different assembly than Opus at 200k, and the assembler is where that difference lives rather than in the store.

---

## 5. Canon format (interchange)

The on-disk interchange format is a folder. It is the export target for kits and the backup format for projects. Version field is mandatory; migrations are tested.

```
series.byron/
  byron.json          { "format": "byron-canon", "version": "0.1", "series": {...} }
  entities.jsonl      one Entity per line
  aliases.jsonl
  facts.jsonl
  threads.jsonl       (bunnies and notes omitted in any non-Author export)
  markers.jsonl
  plans/
    tree.jsonl        one PlanNode per line; `summary` omitted in any non-Author export
  prose/
    book-01/ch-000001/scene-0001.md   one-line JSON front matter: scene_id, position, title, status
  style/
    voice/<entity-id>/phases.yaml        phase list: id, label, from, until
    voice/<entity-id>/<phase-id>.json    SillyTavern V2 card (chara_card_v2 envelope)
  register.yaml       per entity: each alias name with its register label and known_from
  glossary.tbx        one termEntry per entity (id = entity id): its alias names and exported name
  lorebook.json       SillyTavern world-info export at the kit's scope
  kit.json            present only in kits: scope, generator
```

The three derived files sit at the folder root, as the exporter has always written them (an earlier draft of this section showed them under `style/`). Paths are zero-padded as `book-{:02}/ch-{:06}/scene-{:04}.md`. A prose file is exactly `---\n<one-line JSON>\n---\n\n<text>`.

Design rules:

- JSONL for anything a diff tool should handle line by line. YAML only where humans edit.
- Positions serialised as `"b.c.s[.p]"` strings.
- IDs are ULIDs, stable across exports, so kit diffs are by ID rather than by name.
- Markdown prose with front matter so the manuscript is readable with no tooling.
- The glossary is TBX so Housecat and every other CAT tool can read it without a Byron import.
- Voice sheets are SillyTavern V2 cards so Housecat, SillyTavern, and the card ecosystem read them unchanged. See 3.5 for the field mapping and 5.1 for gating.

### 5.1 SillyTavern cards and lorebooks

**Import.** A card becomes an entity of kind Character with one phase whose `from` is the series start, the card stored verbatim. A card's `character_book`, or a standalone world-info file, becomes a batch of facts with `confidence: Proposed`, `true_from` and `revealed_at` set to the series start, and `provenance: Imported`. Keyword triggers are kept in the fact note. Nothing imported is used by the reveal gate or the kit until the author asserts it and sets windows.

**Export.** Cards are produced per phase and gated to the export scope: only phases with `from <= N` are written, `mes_example` draws only from chunks at or before N, `name` is the alias known at N, and `system_prompt` is dropped outside Author scope. A lorebook export at Reader(N) writes one entry per revealed fact, keyed on the aliases known at N, so a reader can chat with the world in SillyTavern without being spoiled.

**Round trip.** Unknown card keys and `extensions` are preserved, as in Housecat. `extensions.byron` is the only key Byron writes.

A kit is this folder produced under Translator(N) with `kit.json` filled in. Kit diff is a structural diff of the JSONL files by ID, followed by a mapping from changed fact and alias IDs to chunks that mention the subject entity, and from chunks to the translator's delivered segments via chunk ID (Housecat stores the chunk ID on imported segments).

### 5.2 Reading a kit without a store

A translator-side tool does not import a kit into a canon store. `byron_formats::kit::read_kit(path)` reads the folder into memory and opens nothing for writing. It returns the typed rows, each voice phase with its card (parsed, and as the file's exact text), and every scene's chunks.

**Chunk IDs are not stored in the kit; they are derived.** A scene's text is split by `byron_core::chunker::split_text`, and chunk `i` (0-based) gets position `b.c.s.(i+1)` and the ID

```
"ch_" + 16 lowercase hex digits of SipHash-1-3, zero key, over
scene_id UTF-8 || 0xFF || i as u64 little-endian || chunk body UTF-8 || 0xFF
```

This is what the author store has always computed; `crates/byron-core/tests/chunk_id_golden.rs` pins it. Consumers call `read_kit` (or `chunker::chunk_scene_text`) and store the IDs it returns. They never re-derive them from text they have edited or normalised.

`read_kit` refuses a folder with no `kit.json`, a folder that carries `notebook/` or `review/`, an Author scope, a `kit.json` scope that disagrees with `byron.json`, symlinks, and anything that does not parse. An Author archive is never opened as a kit.

`byron_formats::kit::affected_chunks(old, new)` is the second half of the kit diff. Kits carry no mention links, so "chunks that mention the subject entity" is decided by surface form: a chunk of the new kit is affected when its text contains an alias name or the exported name of an entity that a changed fact, alias, entity or voice phase belongs to. Matching is plain substring matching, so it works for text without word boundaries; it misses a chunk that refers to the entity only by pronoun, and a very short alias can over-match. A changed prose file contributes exactly the chunk IDs that are new in it or gone from it.

---

## 6. Continuity checker

Runs at Author scope over a chapter or range. Each rule is a function from `(store, range) -> Vec<Finding>`.

```rust
pub struct Finding {
    pub rule: RuleId,
    pub severity: Severity,        // Error | Warning | Info
    pub span: Span,
    pub message: String,
    pub evidence: Vec<EvidenceRef>, // fact ids, chunk ids, beat ids
    pub fix: Option<ProposedFix>,   // text edit or canon edit; never auto-applied
}
```

### 6.1 Rules, v1

| Rule | Method | Needs a model |
|---|---|---|
| Early reveal | Alias or entity mention in chunk at P where no alias has `known_from <= P` | No |
| Contradiction, structured | Chunk asserts a relationship or attribute (extracted triple) that conflicts with a fact true at P | Extraction step yes; comparison no |
| Contradiction, free | Critic model asked "does this passage contradict any of these facts", facts limited to those at P for mentioned entities | Yes |
| Missed beat | Leaf node with status Planned whose span has no chunk matching its entities and key terms | No, with model-assisted option |
| Level drift | A node's summary is not entailed by its children's summaries, or a leaf's summary by its prose; checked bottom-up on the nodes whose spans contain the edited range | Yes |
| Unplanned span | Prose exists at positions no leaf node covers | No |
| Dropped thread | Open thread with no marker or mention within `max_gap` chapters | No |
| Overdue payoff | Thread `load_bearing` and open past arc end | No |
| Glossary drift | Concept/Object entity referred to by a string not in its aliases (fuzzy) | No |
| Voice drift | Dialogue attributed to an entity scored against its voice sheet | Yes, optional |

Model-backed rules use the `checker` role. Every model-backed finding carries the exact context sent, so a wrong finding is debuggable.

### 6.2 Extraction

After a scene is written, the `checker` role proposes triples `(subject, predicate, object, true_from=P, revealed_at=P)` and new aliases. Proposals land with `confidence: Proposed` and `provenance: Extracted` and are shown in a review queue. Nothing Proposed is used by the reveal gate or the kit until Asserted.

---

## 7. Providers and roles

```rust
pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse>;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;   // may be Unsupported
    fn context_window(&self, model: &str) -> Option<u32>;
}

pub enum Role { Planner, Drafter, Critic, Checker, Extractor, Embedder }

pub struct RoleBinding {
    pub role: Role,
    pub provider: String,
    pub model: String,
    pub budget_tokens: u32,
    pub params: Params,
}
```

Implementations: Anthropic Messages API, OpenAI-compatible (covers OpenAI, OpenRouter, vLLM, LM Studio), Ollama, llama.cpp server. Embedder defaults to the in-process EmbeddingGemma ONNX runner from `byron-embed`, so semantic search works with no key and no daemon.

Local providers are not a fallback; they are the expected drafter for several genres. The assembler's budgeting and the checker's per-model measurement exist mainly for them.

There is no content-policy layer. The author chooses a provider per role and sees every item in the itemised context, with the provider named, before any call. That is the control; a rating ladder on scenes would be hand-maintained metadata for a problem the provider choice already solves.

Keys live in the OS keychain via Tauri's stronghold or keyring plugin, never in the project folder.

### 7.1 Ask

`ask(question, position, scope) -> Answer { text, evidence: Vec<FactId>, established: bool }`. Retrieval over facts and aliases at the scope, then a short completion on the `checker` role constrained to the retrieved facts. If retrieval returns nothing relevant, `established` is false and no completion runs, so the model cannot answer from its own knowledge. Used by the Desk sidebar at Author scope and by any future beta-reader build at Reader(N).

---

## 8. Storage

SQLite, one database per series, WAL mode. Tables mirror section 3 plus:

- `chunk_fts` (FTS5, external content on `chunks`)
- `fact_fts` (FTS5 over predicate, object literal, note)
- `chunk_vec` (BLOB f16, 768-d; coarse scan reads the first 256)
- `checkpoints` (git commit id, timestamp, message)
- `findings` (last checker run, for the panel)
- `kits` (exported kit id, scope, checkpoint)
- `plan_nodes` with an index on `(span_from, span_until)` so `nodes_at(position)` is one range query
- `proposals` (extraction triples, alias proposals, planner diffs, stale-fact flags; the review queue)

Indexes on every `(entity, revealed_at)`, `(entity, true_from)`, `(position)`. The scope predicate is always the first clause, so these indexes are what make Reader(N) queries cheap.

Git tracks the `series.byron/` export folder, written on checkpoint, not the SQLite file. That makes history readable and diffs meaningful, and it means the interchange format is exercised on every checkpoint.

---

## 9. Tests

Modelled on the A.T.L.A.N.T.A. test design, written fresh in Rust:

- **Build invariants.** Every fact has `revealed_at`; every alias has `known_from`; every chunk has a position; no bunny has a position; plan-node spans nest within their parent and siblings do not overlap.
- **Property tests.** For random N and random queries under Reader(N), Translator(N), Drafter(N, plant): no returned item has a position, `revealed_at`, or `known_from` greater than N, except items tagged PlantOnly whose IDs are in `plant`. Runs on a synthetic 500-chapter series in CI.
- **Adversarial goldens.** Hand-written cases: backstory revealed late, alias expiry, a fact true before it is revealed, a retcon that moves a reveal earlier and later.
- **Reveal gate goldens.** Synopses rendered at several N with expected genericisations.
- **Checker benchmark.** A seeded manuscript with known contradictions, early reveals, and dropped threads; precision and recall per rule per model.
- **Kit round trip.** Export, import into Housecat, re-export, structural equality. Housecat never writes a kit (2.1), so "re-export" means what Housecat can report back from its own database. The test, built on the shared seed in `byron_formats::fixture`, is specified in 9.1.
- **Parametric leak eval** (translator side, later). For a published source work, prompts at Reader(N) that invite the model to spoil; measure spoil rate per model. This is the one leak class the store cannot prevent, so it is measured rather than asserted.

### 9.1 Kit round trip across Byron and Housecat

Both repos build their kits from `byron_formats::fixture` (a fixed-ID series: two visible scenes, one with Japanese dialogue; a third scene and a fourth fact beyond the kit bound; a character with two voice phases whose boundary is `1.2.1`; three visible facts, one with an entity object). Nobody commits a copied kit tree.

| Step | Where it runs | Asserts |
|---|---|---|
| 1. Export | Byron, `crates/byron-formats/tests/kit_reader.rs` | Two exports of the seed are byte-identical. `read_kit` yields the author store's chunk IDs, positions and bodies. Nothing beyond the bound, no author-only field, is in the folder. |
| 2. Import | Housecat, against `byron-formats` at a pinned rev (`byron-core` as a dev-dependency for the seed) | One segment per kit chunk, in order, each storing the chunk ID. Glossary terms equal `Kit::surface_forms` per entity. Each phase card is stored verbatim. Phase boundaries sit at the first segment whose position is `>= from`, with `until` exclusive, and are recorded as human-decided. |
| 3. Read-only | Housecat | The hash of every file in the kit folder is the same before import and after the whole session. An Author archive and a folder with `notebook/` are refused with Byron's error text. |
| 4. Re-export, structural equality | Housecat | The chunk-ID list, glossary term set and phase list Housecat reports from its database equal what `read_kit` returns, and `diff_kits(kit, kit)` after the session is empty. |
| 5. Kit diff | Housecat | For the pair from `export_fixture_kit_pair`, `affected_chunks` filtered to delivered segments names two: the scene-1 chunk (fact change) and the replaced scene-2 chunk, orphaned. The new scene-2 chunk has no segment yet, so Housecat reports it separately as a new chunk. Diffing a kit against itself reports nothing. |
| 6. Returns | Housecat writes with `byron_formats::returns::write_translator_notes`; Byron imports, `crates/byron-studio/tests/translator_returns.rs` | Every note imports as `verified` (fact notes carry `fact_fingerprint_from_wire`). Replaying the file is a no-op. Editing the fact in Byron turns its note `edited`. |

Steps 1 and 6 run in Byron's CI. Steps 2 to 6 run in Housecat's CI against the pinned Byron rev; when that rev moves, Housecat's run is the cross-repo check. Step 6 is run on both sides with the same two functions, so the file Housecat writes is by construction the file Byron's test imports.

---

## 10. Security and privacy

- All data local. No network calls except to the providers the author configures, and only with the itemised context they saw.
- Kits are explicit exports. The app never writes outside the project folder or the export path the author chose.
- Notebook fields (`entity.notes`, `thread.notes`, bunnies) have no code path into any non-Author scope. Enforced at the type and predicate level and by the property tests.
- Provider keys in the OS keychain.

---

## 11. Open questions

1. ~~Shared crates timing.~~ Decided: vendor, reconcile at M3. See section 2.
2. ~~Python core reuse.~~ Decided: none. Clean Rust implementation from the design. See section 2.
3. **Position stability under reordering.** ULIDs on scenes with positions as a separate ordering table, or positions on the scene row. Leaning ordering table.
4. **Extraction quality on local models.** Whether a local model can produce usable triples, or whether extraction should default to a frontier model even when drafting is local.
5. **Kit redaction defaults.** Whether marker notes default to Translator-visible or Author-only. Leaning Author-only with a one-click promote.
6. **Multi-writer.** Per-writer notebooks in one series database, or one database per writer with a shared canon export. Deferred past M3.

---

## Appendix A: Milestone M0 deliverable

A `byron` CLI:

```
byron init <series.byron>
byron import md <manuscript-dir>          # chapters from markdown, positions assigned
byron canon add fact ...                  # or edit the JSONL directly and `byron sync`
byron facts-at --entity mara --at 31.2    # Author scope
byron kit export --upto 40 --out kit-040.byron
byron kit diff kit-040.byron kit-060.byron
byron check --range 30..40
byron leaktest                            # property suite
```

No UI, no model calls. If this is useful on its own, the design is right.

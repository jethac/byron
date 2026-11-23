# Translator returns: the note format and its review flow

A translator works from a scoped kit (Reader or Translator scope) and can
send observations back to the author. A *translator return* is a small
UTF-8 JSONL file of notes; the author imports it into the Author-only
review queue, where every note is displayed with its current target
status and is explicitly resolved or rejected. Importing never writes
canon or manuscript rows, and decided notes ride the existing
Author-archive machinery (`review/proposals.jsonl`) across checkpoints,
export and import. Notes are **never** re-exported into Reader/Translator
kits or included in model context.

## File format (version 1)

One file, one note per line, blank lines skipped. Every line is a JSON
object:

```json
{"v":1, "id":"tn-001", "target":{"kind":"fact","id":"01ABC..."}, "note":"Exact note text.", "source":{"kit":"reader-kit","position":"1.1.2","excerpt":"First paragraph."}, "expect":{"fact_fingerprint":"{\"confidence\":...}"}}
```

| field | required | rules |
|---|---|---|
| `v` | yes | integer `1`; any other version is rejected |
| `id` | yes | stable note id, 1–128 bytes, unique within the file and across imports |
| `target.kind` | yes | `"fact"` or `"chunk"` |
| `target.id` | yes | the target id from the exported kit (fact id, or the deterministic chunk id) |
| `note` | yes | exact note text, 1–16384 bytes, preserved byte-for-byte (Unicode, whitespace and newlines untouched) |
| `source` | no | JSON object preserved verbatim (kit label, position, excerpt, translator metadata) |
| `expect` | no | expected target evidence, see below; unknown keys are rejected |

### Expected target evidence (`expect`)

A chunk id already identifies exact content — the deterministic chunker
derives ids from the prose — so chunk targets need no evidence. A fact,
however, can be **edited while keeping its id**, so a fact target may
carry the fingerprint of the fact as the translator saw it:

```json
"expect": {"fact_fingerprint": "<canonical string>"}
```

The fingerprint is canonical JSON over the fact's **public semantic
fields only**. The private author-only `note` and the redundant `id`
are excluded, so a translator-side producer can recompute it from a
scoped kit (scoped kits gate fact notes out). The same function
(`byron_studio::translator_returns::canonical_fact_fingerprint`) derives
status on every read, so the evidence can never be interpreted two ways.

#### Exact producer recipe (v1, pinned)

Take the fact's row from the kit's `facts.jsonl` (the `WireFact` wire
encoding) and build one JSON object with **exactly** these keys:

| key | encoding |
|---|---|
| `confidence` | the row's `confidence` string, verbatim (`"asserted"`, `"proposed"` or `"disputed"`) |
| `known_by` | the row's `known_by` array of entity-id strings, **sorted lexicographically** (order-normalized; duplicates kept as-is) |
| `object` | the row's `object` value, verbatim: `{"literal":"…"}` or `{"entity":"<entity id>"}` |
| `predicate` | the row's `predicate` string |
| `provenance` | the row's `provenance` value in core serde form: `"author"`, `{"imported":{"source":"…"}}` or `{"extracted":{"chunk":null,"model":"…"}}` (`chunk` may instead be a chunk-id string) |
| `revealed_at` | the row's position **string** `b.c.s[.p]` (e.g. `"1.1.2"`) |
| `subject` | the row's `subject` entity-id string |
| `true_from` | the row's position string `b.c.s[.p]` |
| `true_until` | the row's position string, or `null` when open-ended |
| `when` | the row's `when` string (in-world time label), or `null` |

Serialize the object **compact, with every object's keys sorted
lexicographically, including nested provenance objects** — the canonical form is the single-line string

```
{"confidence":…,"known_by":…,"object":…,"predicate":…,"provenance":…,"revealed_at":…,"subject":…,"true_from":…,"true_until":…,"when":…}
```

(No whitespace; `serde_json`'s default map order and the order
JavaScript's `JSON.stringify` yields after recursively sorting object keys both produce it.)
Positions are the kit's `b.c.s[.p]` strings — the same encoding
`Position::to_string()` produces author-side, so the producer-side and
author-side fingerprints are byte-identical. A producer needs nothing
but the kit file: no author store, no private fields.

## Producing a return file (translator side)

The format is defined once, in `byron_formats::returns`, and both sides use
it: Byron's importer parses with `parse_translator_notes`, and a producer
such as Housecat builds rows and writes them with `write_translator_notes`.
A producer needs only the kit folder.

```rust
use byron_formats::kit::read_kit;
use byron_formats::returns::{write_translator_notes, TranslatorNoteRow};

let kit = read_kit(kit_dir)?;                       // read-only, no store
let fact = kit.fact(fact_id).expect("fact in kit"); // a facts.jsonl row
let chunk = kit.chunks().next().expect("a chunk");  // ids come from the reader

write_translator_notes(out_path, &[
    TranslatorNoteRow::for_fact("hc-1", fact, "Rank or job title?")
        .with_source(serde_json::json!({"kit": "book-1-kit", "tool": "housecat"})),
    TranslatorNoteRow::for_chunk("hc-2", &chunk.id, "Which boat is this?"),
])?;
```

* `for_fact` attaches `expect.fact_fingerprint`, computed by
  `fact_fingerprint_from_wire` from the kit row. That is the recipe below,
  so nobody re-implements it.
* `for_chunk` attaches no evidence. The chunk id must be the one
  `read_kit` returned (chunk ids are derived, not stored in the kit; see
  TDD §5.2).
* The writer validates every row with the importer's rules, refuses a note
  id used twice, and writes UTF-8 without a BOM, one compact JSON object per
  line, `\n` line endings, through a temporary file renamed into place.
* A note id is stable for the life of the note. Re-exporting the same notes
  is a no-op on import. A note whose text or target changed needs a new id:
  the same id with different content rejects the whole file.

## Import semantics

* **Validation first, then one atomic transaction.** The whole file is
  read and validated (regular file — re-checked on the open file
  descriptor — no symlinks or special files, ≤ 4 MiB with the read
  itself bounded to 4 MiB + 1, valid UTF-8, every row schema-valid)
  before anything is written; any rejection leaves the project verbatim.
* **Queue mapping.** Note `X` becomes the queue proposal
  `translator_note:X` of kind `translator_note`. The stored payload is
  the immutable note content (`note_id`, `target_kind`, `target_id`,
  `note`, `source`, `expect`, `format_version`) — nothing about the
  target's current state is stored.
* **Idempotent replay.** Importing the exact same file again is a no-op
  (`duplicates` in the report). It never reopens a resolved or rejected
  note and never refreshes stored evidence.
* **Conflicts refuse the whole file.** The same id with different
  content is rejected by name, and a note id colliding with a different
  proposal kind (e.g. `marker_reanchor`) is refused — another proposal
  kind is never overwritten.
* **Wrong project is refused at the IPC boundary.** The desktop commands
  require the canonical `project_path` of the open project and verify it
  under the `StudioState` mutex; a stale client (for example one pointed
  at a fork that shares stable ids) cannot import into or decide notes
  of the wrong project.

## Target status is derived, never stored

On every read (`list_translator_notes`, and the queue panel's typed
list) the backend re-derives each note's target status from the current
project state:

| status | meaning |
|---|---|
| `verified` | chunk target exists, or fact target exists and its fingerprint matches the supplied evidence |
| `unverified` | fact target exists but no fingerprint evidence was supplied — anchored by id only, visibly unverified |
| `edited` | fact target exists but differs from the supplied evidence — edited under its id |
| `missing` | the target id no longer resolves — the note keeps its original target identity |

Missing and edited targets stay in the queue with their original
identity and exact text; nothing is re-anchored and nothing is dropped.

## Decisions are explicit and Author-only

The author resolves or rejects each pending note
(`decide_translator_note`). Decisions verify the typed record, only
apply to pending rows, preserve the note content and history verbatim,
and change nothing but the proposal status — never the manuscript or
canon. Resolved and rejected notes remain visible as history, survive
close/reopen, fork and Author-archive roundtrips, and are excluded from
Reader/Translator kits and model context.

## IPC surface (desktop)

| command | arguments | returns |
|---|---|---|
| `import_translator_notes` | `path`, `project_path` | `{report:{total,imported,duplicates}, snapshot}` |
| `list_translator_notes` | `project_path` | `[TranslatorNoteView]` (typed read; `decision` + `target_status`) |
| `decide_translator_note` | `id`, `decision: "resolve"\|"reject"`, `project_path` | snapshot |

Rejections are verbatim string errors like every other command; a failed
operation changes nothing and keeps the author's draft, selection and
typed path.

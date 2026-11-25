# Byron for scripts and agents

Byron describes everything it can be asked to do once, in an action
registry (`crates/byron-app/src/actions.rs`). The command line and the MCP
server are generated from that table, so they offer the same actions with
the same arguments. The app's command palette is not generated from it yet
(see "Not done").

## The rules every action follows

- **A session has a scope, fixed when it starts.** `author` sees everything
  and may change the project. `reader` and `translator` are read-only and
  bounded: they see the story only up to a chapter or position, through the
  same scope predicate kit export uses. No action returns a later fact, a
  later name, later prose, or an author-only note. An action can look
  earlier than the session's bound (`upto`), never later.
- **Every write has a dry run.** With `dry_run: true` it reports what it
  would do and changes nothing.
- **Writes are idempotent.** The same write twice leaves the project as
  once, and the result says `"changed": false` the second time.
- **Errors say what to do next.** A failure has `error` (what went wrong)
  and `next` (what to send or do instead).

## Actions

`byron actions` prints this list; `byron actions --json` adds each
action's argument schema.

| Action | Journey | Changes the project | What it does |
|---|---|---|---|
| `project_create` (also `init`) | B-01 | yes | Create a project folder; runs before any project exists |
| `project_status` | B-02 | no | Title, kind, the session's scope, and how much that scope can see |
| `manuscript_import` (also `import`) | B-04 | yes | Import a folder of Markdown chapters; the same folder twice adds nothing |
| `scene_add` | B-10 | yes | Add an empty scene at a chapter and scene number |
| `scene_save` | B-10 | yes | Replace a scene's text, stored exactly as given |
| `prose_read` | B-10 | no | The manuscript as chunks with ids and positions, within the scope |
| `canon_record_entity` | B-20 | yes | Add a character, place or thing, or rename one by id |
| `canon_record_fact` | B-20 | yes | Record or correct a fact, with its two positions, its source, who in the story knows it (`known_by`, ids separated by commas) and its in-world date (`when`) |
| `canon_record_alias` | B-21 | yes | Record a name for an entity and when the reader learns it |
| `canon_at` | B-22, A-04 | no | Entities by the name the reader knows, aliases and facts, as of the scope or an earlier position |
| `project_fork` | B-27 | yes | Copy the project into a fix-it that remembers this one as its reference |
| `divergence_compare` | B-28 | no | For a fix-it: each fact against the reference, with any decision |
| `divergence_decide` | B-28 | yes | Record whether a difference is intentional, with the reason |
| `checkpoint_record` | B-40 | yes | Record the saved state; with nothing new, nothing is recorded |
| `checkpoint_list` | B-40 | no | Checkpoints, newest first |
| `checkpoint_pending` | B-40 | no | Saved changes since the last checkpoint, as a patch |
| `checkpoint_restore` | B-41 | yes | Make a new project from a checkpoint; the original is never changed |
| `kit_export` | B-42 | yes | Write a Translator or Reader kit through a chapter; the dry run reports what it would hold |
| `kit_diff` | B-43 | no | What changed between two kits, and which chunks a translator should revisit |
| `returns_import` | B-44 | yes | Import a translator's notes into the review queue |
| `returns_list` | B-44 | no | The notes, each with whether its target still matches what the translator saw |
| `returns_decide` | B-44 | yes | Resolve or reject a pending note |
| `publish` | B-45 | yes | Write the manuscript as Markdown, HTML or DOCX into a new folder |
| `archive_export` | B-46 | yes | Write an Author archive of everything, to carry the project elsewhere |
| `note_list` | B-18 | no | The author's notebook; any session but an Author's gets an empty list |
| `note_add` | B-18 | yes | Keep a line in the notebook; no kit or other scope carries it |
| `marker_list` | B-16 | no | Marked stretches of prose the scope can read, with kind, words and note; an Author session also sees the markers that wait to be reattached |
| `marker_add` | B-16 | yes | Mark words in a scene (quoted, or by offsets) with a kind, a note and a thread or fact link |
| `marker_reattach` | B-31 | yes | Attach a marker whose words were rewritten to a new selection; its note and links come with it |
| `marker_reject` | B-31 | yes | Let a waiting marker go |
| `thread_list` | B-30 | no | Threads with their status and counts; an Author session also sees ideas, notes and what the continuity check calls overdue |
| `thread_idea_add` | B-29 | yes | Keep an idea that has no place in the story yet; only the author can ever see it |
| `thread_promote` | B-29 | yes | Give an idea the position where the story raises it, making it an open thread |
| `thread_pay` | B-30 | yes | Record where the story keeps a promise |
| `thread_drop` | B-30 | yes | Record that the story will not pay it |
| `thread_reopen` | B-30 | yes | Make a paid or dropped thread open again |
| `canon_true_at` | B-22 | no | The facts true of one entity at a story position, as far as the scope knows them (old name: `facts-at`) |
| `continuity_check` | B-35 | no | Run the continuity check over the story or a range; Author only (old name: `check`) |
| `kit_leak_test` | B-42 | no | Export reader and translator kits to a temporary folder and verify nothing hidden is in them; Author only (old name: `leaktest`) |
| `archive_import` | B-46 | yes | Import a whole project from an Author archive; a scoped kit is refused |
| `plan_list` | B-32 | no | The plan nodes the scope can see, with span, status and synopsis; an Author session also sees each summary and the threads and facts it carries |
| `plan_save` | B-32 | yes | Add a plan node or change one by id: label, span, parent, order, status, summary, synopsis, threads, facts to establish and to plant |
| `plan_context` | B-17 | no | The plan nodes covering a position, innermost first; the Desk shows these above the editor |
| `voice_phase_list` | B-34 | no | Voice phases with span and SillyTavern card; a reader gets the name it was told and never the author's system prompt |
| `voice_phase_save` | B-34 | yes | Add or change a voice phase: label, span, card fields; other card keys are kept |
| `canon_here` | B-14 | no | For a position and its prose: each entity mentioned, as the reader knows it there, with later facts apart; Author only |
| `prose_early_names` | B-15 | no | Names in prose (saved or not) used before the reader learns them, with the reason; UTF-8 byte offsets; Author only |
| `story_lines` | B-33 | no | Every thread across the chapters: where it is raised, touched, kept or dropped, where it goes quiet, the scenes threads share, each with the scene to open; a reader's map stops at its bound and shows no plan and no check |

The older commands `byron init`, `byron import md`, `byron publish`,
`byron kit export` and `byron kit diff` now run these actions. They kept their names and arguments; two behaviours
changed with the idempotence rule. `init` on a folder that already holds
the same project succeeds and changes nothing (it used to fail), and
`publish` into a folder that already holds the same publication succeeds
and changes nothing; a destination holding anything else is still refused.

## Command line

```
byron do <action> --project <dir> [--scope author|reader|translator]
         [--through-chapter N | --upto b.c.s] [--args '<json object>'] [--dry-run]
```

The result is printed as JSON. A refused action prints
`{"error": …, "next": …}` and exits with status 2.

```
byron do canon_at --project series.byron --scope reader --through-chapter 12
byron do kit_export --project series.byron --args '{"through_chapter": 12}' --dry-run
```

## MCP server

```
byron mcp --project <dir> --scope reader --through-chapter 12
```

It speaks the Model Context Protocol over stdin and stdout: JSON-RPC 2.0,
one message per line. `tools/list` is the registry; `tools/call` runs an
action. Only JSON-RPC messages are written to stdout. A failed action is a
tool result with `isError: true` and the `error` and `next` fields, so the
agent can read it and continue.

A client configuration looks like this:

```json
{
  "mcpServers": {
    "byron": {
      "command": "byron",
      "args": ["mcp", "--project", "/path/to/series.byron", "--scope", "reader", "--through-chapter", "12"]
    }
  }
}
```

Give an agent the narrowest session that does the job. An agent that
drafts or checks chapter 13 gets `--scope reader --through-chapter 12`; it
cannot read what has not been revealed, whatever it is asked.

## Tests

- `crates/byron-app/tests/actions.rs`: for every bound in a 12-chapter
  series, no read tool returns anything from a later chapter, the heroine's
  real name appears exactly from the chapter that reveals it, and no
  author-only note appears at all (A-04). The test fails when the scope
  filter is removed from `canon_at`; that was checked once by hand. Also:
  dry runs change nothing and writes are idempotent (A-06); the server
  lists exactly the registry and writes only JSON-RPC (A-03).
- `crates/byron-cli/tests/cli_smoke.rs::actions_do_and_mcp_share_one_registry`:
  the built `byron` binary, including a real `byron mcp` process.

- `crates/byron-app/tests/scope_properties_mcp.rs`: the scope properties
  that `byron-core` proves on the store, proved again on what the tools
  return. Both suites build their series from one generator,
  `byron_core::testkit::scope_series`, so their fixtures cannot drift. A property test (random reveal chapter, alias window and bound,
  for Reader, Translator and Drafter sessions) and the 500-chapter series.
  Not covered, because no tool exposes them: retrieval packs, and a
  Drafter session with planted facts.

## In the desktop app

The Slint app's command palette (Ctrl+K) and its Actions menu list every
action in the registry, by the registry's title, and find it by its name,
its old names and its journey id. `app/src/main.rs` builds those entries
in a loop over `byron_app::actions::registry()`; nothing is written per
action.

Choosing an action calls `Workspace::open_action`. An action that only
reads and needs no parameter runs at once. Any other opens a form with one
field per parameter, built from the registry's parameter list; an action
that writes has Preview (the dry run) beside Run. `Workspace::run_action`
lends the open project to an Author `AgentSession` and calls
`actions::call`, the same function `byron do` and the MCP server call.
Before a write it saves the scene being edited, and afterwards the panels
show the project as the action left it.

Tests: `crates/byron-app/tests/workspace.rs` (an action run in the
workspace returns what an agent's session returns; every registry action
opens a form; a form previews, then runs; a write saves the draft first).
The app's self-test opens the palette with Ctrl+K, types, runs the
continuity check with Enter, and then runs `byron do continuity_check` in
another process on the same project and requires the same JSON (A-01,
A-02, A-03, B-35). It needs `BYRON_CLI` set to the built `byron` binary.

## The round trip across both apps (A-05)

`crates/byron-cli/tests/cross_app_mcp.rs` starts `byron mcp` and Housecat's
`housecat-headless --db <scratch> mcp` as child processes and drives the
three cross-app journeys through their tools and nothing else:

- X-01: `kit_export` through chapter 2, then Housecat's `kit_import`. The
  translator's side has both chapters, the one fact a reader knows and the
  name in its glossary, and nothing Housecat returns at any point contains
  the chapter-3 secret or the author's private note.
- X-02: Housecat's `kit_note_add` on a segment and on a fact, then
  `returns_export`; Byron's `returns_import`. Each note lands once in the
  queue with status `verified`, a repeat adds nothing, Housecat refuses to
  write inside the `.byron` folder, and canon is unchanged.
- X-03: the translator delivers both segments, the author rewrites one
  scene and exports a second kit. Byron's `kit_diff` and Housecat's
  `kit_diff` name the same change and the same chunk, and Housecat lists
  exactly the one delivered segment it touches.

It needs a built Housecat, so it is ignored unless asked for:

```sh
HOUSECAT_HEADLESS=/path/to/housecat-headless   cargo test -p byron-cli --test cross_app_mcp -- --ignored
```

Every old command name (`init`, `import`, `canon add`, `canon sync`,
`facts-at`, `kit export`, `kit diff`, `check`, `leaktest`, `publish`) now
runs a registry action; the command line has no canon or kit code of its
own.

## Names are not identities

`canon_record_entity` never treats a name as an identity, because stories
have namesakes. Adding an entity whose name and kind are taken is refused
with the id of the one there is; `allow_same_name: true` creates the
second. `request_key` (any string of the caller's) makes a retry safe: the
entity's id is derived from the key, so the same request sent again finds
what it created. Where an action takes an entity by name (a fact's
subject, an alias's owner) and two share the name, it is refused with
both ids.

For `canon_record_fact`, an empty string for `note` or `true_until` clears
it and leaving the argument out keeps it; an `id` that matches no fact is
refused.

## Not done

- Settings (B-47) are not actions on purpose: they belong to the machine,
  not to a project, and a key must never pass through an action. There is no action to
  delete or edit a marker; the store has no such operation yet.
- The Ledger panel's buttons run registry actions (`thread_*`), and what
  it lists is what `thread_list` returns. The Desk's marker bar does the
  same with `marker_*`, the notebook with `note_*`, and the whole Canon
  panel (entities, facts, names, the reader preview) with `canon_*`. The older panels (Desk,
  Checkpoints, Kits, Returns) still call the workspace's own
  methods, which sit beside the actions and not on top of them; each is to
  be moved onto the actions when it is next worked on.
- The action form shows every parameter as a text field and the result as
  JSON. It has no pickers for folders, scenes or entities.
- No MCP scenario runs in the app's `--selftest`.
- The cross-app round trip (A-05) runs only where a built Housecat is
  given, so it is not in CI yet. See below.
- Two actions are not safely repeatable in every case and say so in their
  results only through `changed`: `manuscript_import` recognises a repeat
  by title and text of the scenes it just added, and a project created
  elsewhere is not adopted by `project_create`.

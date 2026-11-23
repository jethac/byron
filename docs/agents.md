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
| `project_status` | B-02 | no | Title, kind, the session's scope, and how much that scope can see |
| `canon_at` | B-22, A-04 | no | Entities by the name the reader knows, aliases and facts, as of the scope or an earlier position |
| `prose_read` | B-10 | no | The manuscript as chunks with ids and positions, within the scope |
| `canon_record_fact` | B-20 | yes | Record or correct a fact, with its two positions and its source |
| `kit_export` | B-42 | yes | Write a Translator or Reader kit through a chapter; the dry run reports what it would hold |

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
  return. A property test (random reveal chapter, alias window and bound,
  for Reader, Translator and Drafter sessions) and the 500-chapter series.
  Not covered, because no tool exposes them: retrieval packs, and a
  Drafter session with planted facts.

## Not done

- Five actions exist. The Ship journeys need many more (scenes, aliases,
  threads, markers, checkpoints, publishing, divergences, translator
  returns); each new panel is to register its actions here first.
- The Slint app's palette and menus are still written by hand in
  `app/src/main.rs`. They do not read the registry.
- The older `byron` subcommands (`init`, `import`, `canon`, `kit`, `check`,
  `publish`) predate the registry and are separate code.
- No MCP scenario runs in the app's `--selftest`.

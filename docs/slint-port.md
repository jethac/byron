# Porting Byron from Tauri and React to the Slint shell

GOAL step 2. This file is the checklist: what is built, what each of the
435 frontend tests maps to, and what the Slint shell does not give us.
The port is finished: the React frontend and the Tauri crate were deleted
on 2026-11-26. The audit of every test that went with them is in the PR
that removed them; the tables below are kept as the record.
`docs/goal-status.md` has the dated evidence.

## Shape of the port

```
crates/byron-core, byron-formats, byron-studio, …   domain (unchanged)
crates/byron-app                                    application services and UI state, no shell
    session, provider, recovery, translator_returns, divergences   moved out of the former src-tauri
    workspace                                       the snapshot and the Desk state machine
app/                                                the Slint app; its own Cargo workspace
    ui/app.slint                                    layout and bindings only
    src/main.rs                                     callbacks call the workspace, then sync the window
    src/selftest.rs                                 --selftest: drives the real window
```

Three rules hold it together.

1. **State lives in Rust, in `byron-app`.** A Slint file declares
   properties and callbacks and decides nothing. That keeps the behaviour
   testable with `cargo test` in the root workspace, without building
   Slint, Skia or wgpu.
2. **`app/` is a separate Cargo workspace.** The jethaForge shell requires
   it of itself for the same reason: the library crates and their gates do
   not pull in the UI stack. Build it with
   `cargo build --manifest-path app/Cargo.toml`.
3. **The Tauri crate stayed until parity.** Its integration tests ran
   against `byron-app` through one-line adapters while the UI was rebuilt.
   It was deleted on 2026-11-26, with every test whose behaviour still
   exists ported to `byron-app` tests or the self-test.

Pins: jethaForge `d002950` and the `jethac/slint` fork at `688a805`. Both are in
`app/Cargo.toml`; the Slint revision and feature list must match the ones
in jethaForge's `crates/tools-frontend-slint/Cargo.toml`.

## Calls are synchronous, and what that removes

The React stores and panels spent much of their code, and 51 of their tests, on one
problem: a backend call is asynchronous, so its reply can arrive after the
author has typed more, switched scene, or closed the project. In the Slint
app a call into `byron-app` is a function call on the UI thread. A save has
finished by the time the next key is handled. So there is no save in
flight, nothing to coalesce, no late completion, and no session epoch.

Those 51 tests are marked "does not apply" below, with the reason. They are
not dropped silently, and the rule each one protected still holds for a
simpler reason. If a call is ever moved off the UI thread (a slow publish,
a kit export), the same care comes back for that call.

The provider calls are the exception: they are network calls and stay
asynchronous, with their request identity and cancellation, in
`byron_app::provider`.

## Status by area

| Area | React | Slint app | Model in `byron-app` |
|---|---|---|---|
| Launcher: create, open | `App.tsx` | Built | `workspace` |
| Fork, close | `App.tsx` | Built (fork is in the Canon panel) | `workspace` |
| Desk: scenes, editor, save, guards | `DeskPanel`, `editorStore` | Built | `workspace` |
| Draft recovery on the active scene | `DeskPanel`, `editorStore` | Built | `workspace` |
| Recovered drafts of other scenes | `DeskPanel` | Not started | Not started |
| Markers from a selection | `DeskPanel`, `MarkerLinkFields` | Not started | Services only |
| Plan context on the Desk | `PlanContext` | Built (B-17) | `workspace`, `plan_context` |
| Canon | `CanonPanel`, `lib/canon` | Entities and facts built; aliases, entity editing and the Reader preview not | `workspace` (same extent) |
| Ledger | `LedgerPanel`, `lib/threadLifecycle` | Not started | Services only |
| Map (plan, phases) | `MapPanel`, `PlanLinkEditor` | Plan (B-32) and voice phases (B-34) built | `workspace`, `plan_*`, `voice_phase_*` |
| Divergence review | `DivergenceReview`, `divergenceStore` | Built | `workspace` |
| Translator returns | `TranslatorReturnPanel`, `translatorReturnStore` | Built | `workspace` |
| Queue (findings, proposals) | `QueuePanel` | Findings built (B-35); proposals not | `workspace`, `continuity_check` |
| Kits and publishing | `KitsPanel` | Built | `workspace` |
| Checkpoints and restore | `CheckpointHistory` | Built | `workspace` |
| Providers (assistance) | `ProvidersPanel`, `providerStore` | Settings built (B-47); running a model from the Desk not | `settings`, `provider` |
| Docked panels, saved layouts | `registry`, jethaForge React | Not started (one fixed layout) | — |

"Services only" means the backend functions exist in `byron-app` and are
tested through `src-tauri/tests`, but the view state the React store held
(selection, form state, filters) has no Rust model yet.

## The 435 frontend tests

"Ported" means a Rust test asserts the same behaviour and names the
frontend test in its doc comment. Counts are per `it(...)`.

| File | Tests | Ported | Does not apply | Left |
|---|---|---|---|---|
| `stores/editorStore.test.ts` | 17 | 13 | 4 | 0 |
| `stores/editorStore.recovery.test.ts` | 25 | 12 | 7 | 6 |
| `stores/editorStore.saveOrigin.test.ts` | 12 | 3 | 8 | 1 |
| `panels/DeskPanel.discardSwitch.test.tsx` | 3 | 3 | 0 | 0 |
| `panels/DeskPanel.test.tsx` | 16 | 5 | 0 | 11 |
| `panels/DeskPanel.recovery.test.tsx` | 7 | 3 | 0 | 4 |
| `App.test.tsx` | 13 | 2 | 0 | 11 |
| `panels/CheckpointHistory.restore.test.tsx` | 13 | 5 | 8 | 0 |
| `panels/CheckpointHistory.identity.test.tsx` | 5 | 3 | 0 | 2 |
| `panels/KitsPanel.test.tsx` | 27 | 20 | 3 | 4 |
| `panels/CanonPanel.test.tsx` | 24 | 11 | 0 | 13 |
| `panels/DivergenceReview.test.tsx` | 13 | 7 | 3 | 3 |
| `stores/divergenceStore.test.ts` | 14 | 4 | 7 | 3 |
| `stores/translatorReturnStore.test.ts` | 21 | 7 | 9 | 5 |
| `panels/TranslatorReturnPanel.test.tsx` | 11 | 7 | 2 | 2 |
| All 26 other files | 214 | 0 | 0 | 214 |
| **Total** | **435** | **105** | **51** | **279** |

All 105 are in `crates/byron-app/tests/workspace.rs` (36 Rust tests; several
carry more than one frontend test). They run against a real project and a
real journal on disk, where the frontend tests ran against a fake IPC.

### Does not apply (51)

| File | Tests | Why |
|---|---|---|
| `editorStore.test.ts` | "keeps a newer draft dirty when the save resolves after more typing"; "does not let a stale save result cross into another open project"; "coalesces a second save during flight and persists the newest draft"; "blocks the navigation guards while a save is in flight" | A save cannot be in flight. |
| `editorStore.recovery.test.ts` | "newer typing during an in-flight save is journaled immediately after it"; "a queued post-save write never targets another scene after navigation"; "a journal completion after reset lands the entry but cannot leak its token into a fresh session"; "a late journal failure after reset and same-scope reopen cannot flip the new session (M-A)"; "a late successful discard for a previous scene cannot hide the current scene offer (M-B)"; "a refused late discard for a previous scene cannot replace the current scene offer (M-B)"; "a late successful discard after reset and same-scope reopen cannot hide the reopened offer (M-B/M-A)" | Journal writes are not queued and cannot complete late. |
| `editorStore.saveOrigin.test.ts` | The eight "a late save failure…" and "a late SUCCESSFUL save…" tests | A save reply cannot arrive after a navigation, a project switch, a close or a reopen. |
| `CheckpointHistory.restore.test.tsx` | The eight tests about a delayed or stale restore, checkpoint or pending-changes reply after a project switch | A restore, a checkpoint and a diff have finished before the project can change. |
| `KitsPanel.test.tsx` | "does not run the operation when a newer draft outlives the awaited save"; "aborts the operation when the project switches during the save"; "aborts the operation when the scene switches during the save" | The save before an operation has finished before anything else can happen. |
| `DivergenceReview.test.tsx`, `divergenceStore.test.ts` | The ten tests about a pending comparison or a delayed record reply: unmounting, switching project, replies out of order, a dropped reply | A comparison and a decision have finished before the project can change. |
| `translatorReturnStore.test.ts`, `TranslatorReturnPanel.test.tsx` | The eleven tests about an import, decision or list reply that arrives after a project switch, out of order, or overtaking another request | An import, a decision and a list have finished before anything else can happen. |

### Left in the files already started (65)

- `editorStore.recovery.test.ts` (6): the compare-and-swap retry after a
  stale generation; `reset` leaving journal entries in place; a discard
  after an earlier write moved the generation; the token after a cleanup
  (M1); re-recording a moved base (M2); refusing to restore another scene's
  record. The code paths for the first, third and last exist in
  `workspace.rs` without a dedicated test; M1 and M2 concern the cached
  generation token, which the model does not keep (it reads the generation
  before every write).
- `editorStore.saveOrigin.test.ts` (1): "the cleanup-resynced token variant
  also skips the clean enqueue".
- `DeskPanel.test.tsx` (11): the default scene numbers; "typing marks the
  draft dirty", "Ctrl+S saves the scene explicitly" and the accessible save
  error, which the self-test exercises on the real window but no
  `cargo test` does; and the seven marker-annotation tests.
- `DeskPanel.recovery.test.tsx` (4): the conflict notice when the saved
  scene changed (the text is shown, untested), and the three tests about
  other scenes' recovered drafts.
- `CanonPanel.test.tsx` (13): the entity list and per-entity fact view; the
  Reader-position preview (2), which must use the Rust scope predicate;
  pre-story positions; alias windows and alias editing (3); entity
  editing; extracted provenance shown as preserved; reclassifying
  provenance; in-world date, confidence and known-by; canon editing beside
  the review.
- `DivergenceReview.test.tsx` (3) and `divergenceStore.test.ts` (3): a
  copied decision against a different reference; a failed comparison
  keeping the earlier report; keeping the reason after a refusal (done in
  the app, untested in `cargo test`); a failed record; clearing; refusing
  rows of another project (the check exists, untested).
- `translatorReturnStore.test.ts` (5) and `TranslatorReturnPanel.test.tsx`
  (2): refusing to refresh or import with no project open; a failed list
  keeping the earlier notes; a read after a failed change keeping the
  error; the same-path close and reopen; separating notes from other
  queue content (there is no Queue panel yet); a refused decision as a
  visible alert (shown in the app, untested in `cargo test`).
- `KitsPanel.test.tsx` (4): the format selector as a control; importing a
  manuscript (the call exists, untested); publishing Markdown to a fresh
  destination as its own case; loading the history when the panel opens.
- `CheckpointHistory.identity.test.tsx` (2): reloading history when the
  open project changes (it happens in `adopt_project`; no dedicated test),
  and surfacing a real history failure as an error.
- `App.test.tsx` (11): create and open by kind, fork, close and its
  failure, restore on boot, the panel registry, notebook capture, the
  status line.

## Running the app

```
cargo build --manifest-path app/Cargo.toml
cargo run   --manifest-path app/Cargo.toml -- --selftest <empty dir>
```

`--selftest` opens the real window, creates a scratch project in the given
directory, and drives it: create scenes, type with real key events, check
the journal, the unsaved-work prompt, Ctrl+S, a Unicode save / close /
reopen, discard-and-switch, the checkpoint workflow (record, pending changes,
restore as a copy), scoped kit export and diff, and publishing. It writes `report.txt` and a screenshot per
step, and exits non-zero if a step fails. It keeps its journal in the
scratch directory and never touches the author's.

Jetha's rule for this goal (2026-11-23): nothing is left as "needs a
person". Each check a person would have done becomes an automated test:

- The synthetic author workflow from #92 becomes further `--selftest`
  steps, driven through the real window, as the panels it needs are built.
- Japanese IME input and what a screen reader reads from the Desk are
  tested with the shared harness the jethaForge lane is building (it
  drives the real IME and NVDA against an app window). The Desk joins it
  when the harness exists.
- The Linux build and self-test run in CI.

The self-test is organised by the critical user journeys (CUJs) of the
journey list Jetha approved on 2026-11-23. Every Ship-tier journey becomes
a scenario named by its id, driving the real window against isolated data;
a journey counts as done when its scenario passes on Linux CI and on the
Windows desktop. Today there are 56 steps for 38 journeys (2026-11-25). The CI job `app` runs the same
self-test on the Linux runner under `xvfb-run`; each merge's run is the
Linux evidence (main `232b371`: 30 of 30 journeys, 43 of 43 steps). Step 31 needs `BYRON_CLI` set to the built
`byron` binary; without it that step fails.

| Journey | Steps | |
|---|---|---|
| B-01 Start a new project | 1, 2 | |
| B-02 Reopen my project | 9, 55 | the project open when the app closes is reopened on the next launch; `--open`, the self-test and the input checks never do |
| B-03 Close without losing work | 21 to 23 | asks: keep, discard or save |
| B-04 Bring in my Markdown chapters | 24 | |
| B-10 Add a scene and write it | 3, 4, 5, 8, 9 | |
| B-12 Switch scenes without losing a draft | 7, 10 | |
| B-13 Recover what I was typing after a crash | 6, 56 | the journal write; on opening a project the Desk names every other scene with a draft waiting and opens it on a button (or "Open the next scene with a recovered draft" in Ctrl+K), where the draft is offered back |
| B-16 Mark a selection | 36 | kind and note; the selection is made with Shift+arrows and the button reads it from the editor; no thread or fact picker on the bar, no way to remove a marker |
| B-14 Canon at my cursor | 51 | a sidebar beside the editor: each entity the scene mentions, by the names the reader knows at the scene, facts true and told there, the voice phase; later facts apart behind a button. Granularity is the scene, not the caret; no alias-match "Link" offer |
| B-15 Warn me when a name comes too early | 50 | an underline on every early name as it is typed, its label and the sidebar give the reveal position; no fix menu |
| B-17 Plan context on the Desk | 47 | the covering nodes, innermost first, with summary, threads and facts, above the editor; reading them saves nothing |
| B-18 Drop an idea in the notebook | 39, 40 | Ctrl+7, type, Enter, with real keys; the scene being written is not saved or changed; a kit exported afterwards is searched for the note. No edit or delete; "never sent to a model" is not tested, because nothing sends anything to a model yet |
| B-20 Record source canon with citations | 17, 43, 44 | the whole fact: text or entity value, true from and until, revealed at, in-world date, confidence, who knows it, citation, source; a taken name asks before a namesake is added, and namesakes are told apart in every picker and row. A fact cannot be deleted; an "extracted by" provenance is shown but cannot be set |
| B-21 Names the reader learns over time | 41 | name, known from, register; no known-until field on the panel, no edit or delete |
| B-22 What did the reader know at chapter N | 42 | the `canon_at` view, as text; an unrevealed entity shows as kits show it, "[unrevealed character]" |
| B-27 Fork the reference into my fix-it | 18 | |
| B-28 Record my intentional divergences | 19 | |
| B-40 Checkpoint and see what changed | 11, 12 | |
| B-41 Restore a checkpoint as a copy | 13 | |
| B-42 Send my translator a kit through chapter N | 14 | no redaction controls |
| B-43 Show what changed since the last kit | 15 | manual compare |
| B-44 Bring my translator's notes back | 20 | |
| B-45 Publish the manuscript | 16 | |
| B-46 Move my project between machines | 25, 26 | |
| B-47 Settings and theme | 52, 55 | the theme chosen is kept for the next launch (`ui.json` beside `providers.json`); one screen from the palette ("Show settings"): theme; OpenAI-compatible providers with endpoint, model and key name; the key stored in the system keychain and never shown again; which provider each role uses, with a token budget. The self-test keeps settings in its scratch folder with keys in memory. Settings are not registry actions: they belong to the machine, and no key passes through an action |
| B-48 Keyboard, Japanese input and screen reader | 8 | shortcut only; IME is the harness check, NVDA not written |
| B-29 Catch ideas and promote them to threads | 32, 33 | Ctrl+6 lands in the idea field; no entity links or load-bearing switch on the panel yet |
| B-30 Track my promises | 34, 35 | overdue is what the continuity check says; planned-end payoffs need the plan, which has no panel |
| B-32 Plan top-down | 45, 46 | Map on Ctrl+8: label, parent, span, status, summary, synopsis, threads, facts to establish and to plant; an edit loads the whole node; a span that ends before it starts is refused. Nodes cannot be deleted or reordered by dragging; `order` is set through the action only |
| B-31 Reattach markers after I change the prose | 37, 38 | a waiting marker is a notice on its scene; there is no list of every waiting marker across scenes |
| B-35 Run the continuity check | 30, 48 | the check panel on Ctrl+9: findings by severity, with rule, position, evidence in words and the fix; the same findings on a re-run. No rule toggles, no gutter marks except early names (B-15), no "Apply fix" |
| B-34 Define a character's voice phases | 49 | from the palette ("Show voice phases"): character, label, span, description, personality, scenario, example dialogue, examples from the manuscript. No card import and no per-line choice of examples |
| A-01 Do anything from the keyboard | 27 to 30 | every registry action is in Ctrl+K and the Actions menu; only Save and the Go commands have shortcuts |
| A-02 Script a whole job from the command line | 31 | one action compared, not every journey |
| A-03 Let an agent work through MCP | 31 | the palette and `byron do` return the same JSON; the MCP server itself is tested in `cargo test` |
| A-06 Preview before an agent changes anything | 27 | Preview on the action form is the dry run |

| B-33 See the whole story as lines | 53 | Ctrl+0: the `story_lines` action drawn with jethaForge's `ThreadMap`: each thread from where it is raised, its touches (markers linked to it), kept or dropped, quiet stretches (overdue when the check says so), and scenes two threads share; the same as a table. Arrow keys move along a thread; Enter opens the scene on the Desk. Story words only |
| B-49 Dock panels across two screens | 54 | "Move Story Lines to the other screen" opens it in its own window on another monitor (beside the main one when there is one screen); a selection is shared both ways; Enter or "Open on the Desk" there opens the scene in the main window; the window's place is kept and reopened on the next launch. No drag-to-dock: a command moves it |

A-04 and A-05 are tested
outside the window: `crates/byron-app/tests/actions.rs` and
`crates/byron-cli/tests/cross_app_mcp.rs`.

## Changes to behaviour made during the port

- **Kit bounds are given as the author means them.** A Reader or Translator
  kit is bounded by a position, and prose is compared by chunk position
  (`b.c.s.p`), so the scene's own number (`1.1.1`) as a bound exported none
  of that scene. The Kits panel now asks for "through a scene" or "through
  a chapter", resolves it to the bound just after the last possible chunk,
  and shows the resolved bound with a scene and chunk count before
  exporting. An exact position is still available as the advanced choice,
  and a bound that would contain no prose is flagged. Position ordering
  and the scope predicates are unchanged. Tests:
  `a_kit_through_a_scene_includes_all_of_it_and_nothing_after` and
  `a_kit_through_a_chapter_stops_at_the_chapter_end`.
- **Pending changes show which lines were added and removed.** The patch
  had lost its `+` and `-` markers.
- **Closing asks; it does not refuse.** Closing the project or the window
  with unsaved prose offers Keep editing, Discard and close, or Save and
  close (B-03).
- **Opening a scene shows the Desk**, whichever panel was in front.
- **A scoped kit is refused for the right reason.** Importing one into an
  existing project used to fail on whichever row collided first ("scene
  position 1.1.1 is already occupied"); the scope check now runs first.
- **Shortcuts keep working after a project opens.** The control that had
  the focus (a launcher field or button) disappears when the project
  opens, and a window with no focused item receives no keys. The app now
  moves the focus to the workspace. Found by the self-test, when Ctrl+4
  did nothing after creating a project.

## What the Slint shell does not give us

From the jethaForge spike (`docs/slint-text-tools.md` there). Each one is a
decision for Byron, not something to patch in jethaForge from here.

| Gap | Effect on Byron | Plan |
|---|---|---|
| Typing cost grows with scene length: about 9 ms per key at 2,000 words, 17 at 4,000, 25 to 45 at 6,000, 95 at 12,000 | Long scenes will feel slow | Accept for now. If it bites before the fork is fixed, split the editor by scene section. |
| Setting an editor's text from code clears its undo history | Restoring a recovered draft, or accepting a suggestion, cannot be undone with Ctrl+Z | `App::sync` only sets the text when it differs. Restore keeps the previous text in the journal and the saved scene; an explicit Undo for model-made edits is still to do. |
| No click or hover on a mark inside an editor | Marker links are followed from the keyboard (`mark_at`) or from a list beside the editor | Design the marker UI around a list. |
| No spell check, no find and replace, no editor context menu | The webview gave these for free | Ask jethaForge; not blocking. |
| The real IME and a screen reader have not been exercised; Linux was not run | Byron needs Linux and Windows | Automated: the jethaForge IME and NVDA harness for the Desk, and a Linux build with the self-test in CI. |

# Goal status: Byron lane

Living status for the plan in `B:\docs\notes\GOAL.md` (written 2026-11-23). This file
covers the Byron repo only. It is kept on `main`.

Last updated: 2026-12-04 (B-50 studio collaboration and polish).

**State at 2026-12-04 (B-50 / #88 / #59 / #60 / B-49):**
- **50/50 journeys:** added `studio_bundle_export` / `studio_bundle_inspect` / `studio_bundle_import` (deterministic `byron-studio-bundle-v1`, Author-only, dry-run and idempotent) with a conflict-safe FlagReview/KeepLocal/TakeIncoming merge, one `.byron` database per writer, and a dedicated leak test proving Notebook captures, Author-only marker notes and provider keys never enter a bundle. TDD §11 q6 records the multi-writer decision.
- **Kit redaction (#59):** marker notes default to `NoteVisibility::Author`; the Desk marker bar has a one-click `Promote to translator` / `Make author-only` toggle, and the default stays out of translator kits. TDD §3.4 and §11 q5 record the decision.
- **Anthropic (#60):** `ProviderKind::Anthropic`, `AnthropicProvider` (`/v1/messages`, `x-api-key`, `anthropic-version: 2023-06-01`, system separation) and `ProviderConfig::context_window`, wired into the provider builder and covered by loopback conformance tests.
- **B-49 drag-to-detach:** the Story Lines header has a pointer drag handle that opens the existing `MapWindow` after a >48px drag; the button, shortcuts and selftest docking step remain intact.
- **Verification:** workspace tests, clippy and app build pass; `byron-studio --selftest` passes **70/70 steps across all 47 of its journeys**, including the new B-50 step.

**State at 2026-11-26, Wave 3 (Release Build, Selftest & Cross-App Verification):**
- **Fresh Flagship Release Builds (`bd52882`, `--locked`, `D:\build\qa\*`):**
  - `byron.exe` (`D:\build\qa\byron\release\byron.exe`) and `byron-studio.exe` (`D:\build\qa\byron-app\release\byron-studio.exe`) built cleanly in release profile.
  - **Release `--selftest`:** `byron-studio.exe --selftest D:\build\scratch\qa-byron-st` (isolated scratch dir, `BYRON_CLI=D:\build\qa\byron\release\byron.exe`) passed **69/69 steps across 46/46 journeys** (exit 0).
  - **Cross-App MCP (`X-01..X-03`, `A-05`):** `HOUSECAT_HEADLESS=D:\build\qa\housecat\release\housecat-headless.exe cargo test --release -p byron-cli --test cross_app_mcp --locked -- --ignored` passed **1/1** (`an_agent_drives_the_kit_round_trip_across_both_apps`, 10.54s) against freshly built Housecat `96db07a4`.
- **NVDA & Real-Input Prep (`app/checks/byron-nvda.psd1`):**
  - Updated `byron-nvda.psd1` for the Wave 2 tabbed Canon layout (`Author | Reader at...`, `Facts | Names & Aliases`) and added NVDA steps covering Assist (`Ctrl+Shift+A`), Ledger thread edit form (`Title`, `Notes (author only)`, load-bearing checkbox), and Desk marker bar + thread/fact link pickers (`Ctrl+M`).
  - **Interactive desktop rerun owed (`WinSta0\Default`):** automated workers run on an isolated `WinSta0\exebox-*` desktop where `GetForegroundWindow()` returns `0` and `tools/ui-harness` (`SendInput` / `SetForegroundWindow`) rightly refuses to send keys. Run on an interactive desktop (zero rebuild needed; uses the already-built `D:\build\qa\*` binaries and `D:\build\scratch\qa-byron-st` scratch projects):
    ```powershell
    $env:UI_HARNESS_LANE = 'byron'; Remove-Item Env:PSModulePath -ErrorAction SilentlyContinue
    # Google Japanese Input + Microsoft Japanese IME on Desk editor & Notebook field:
    powershell -NoProfile -ExecutionPolicy Bypass -File B:\dev\atelier-ws\jethaforge\tools\ui-harness\Test-Ime.ps1 -Exe D:\build\qa\byron-app\release\byron-studio.exe -Arguments '--open','D:\build\scratch\qa-byron-st\selftest.byron','--scene','Arrival','--journal','D:\build\scratch\qa-byron-ime-journal' -EditName 'Scene text' -ComposingLike 'IME composing*' -ReportPath D:\build\scratch\qa-byron-ime-google.txt
    powershell -NoProfile -ExecutionPolicy Bypass -File B:\dev\atelier-ws\jethaforge\tools\ui-harness\Test-Ime.ps1 -Exe D:\build\qa\byron-app\release\byron-studio.exe -Arguments '--open','D:\build\scratch\qa-byron-st\selftest.byron','--scene','Arrival','--journal','D:\build\scratch\qa-byron-ime-journal' -EditName 'Scene text' -ComposingLike 'IME composing*' -JapaneseIme Microsoft -ReportPath D:\build\scratch\qa-byron-ime-ms.txt
    powershell -NoProfile -ExecutionPolicy Bypass -File B:\dev\atelier-ws\jethaforge\tools\ui-harness\Test-Ime.ps1 -Exe D:\build\qa\byron-app\release\byron-studio.exe -Arguments '--open','D:\build\scratch\qa-byron-st\selftest.byron','--scene','Arrival','--panel','notebook','--journal','D:\build\scratch\qa-byron-ime-journal' -EditName 'New note' -ReportPath D:\build\scratch\qa-byron-ime-note-google.txt
    powershell -NoProfile -ExecutionPolicy Bypass -File B:\dev\atelier-ws\jethaforge\tools\ui-harness\Test-Ime.ps1 -Exe D:\build\qa\byron-app\release\byron-studio.exe -Arguments '--open','D:\build\scratch\qa-byron-st\selftest.byron','--scene','Arrival','--panel','notebook','--journal','D:\build\scratch\qa-byron-ime-journal' -EditName 'New note' -JapaneseIme Microsoft -ReportPath D:\build\scratch\qa-byron-ime-note-ms.txt
    # NVDA (Desk, Ledger + thread edit, Notebook, tabbed Canon, Assist, Command Palette, Marker bar, Story Lines + 2nd window):
    powershell -NoProfile -ExecutionPolicy Bypass -File B:\dev\atelier-ws\jethaforge\tools\ui-harness\Test-Nvda.ps1 -Exe D:\build\qa\byron-app\release\byron-studio.exe -Arguments '--open','D:\build\scratch\qa-byron-st\moved.byron','--scene','Bridge','--journal','D:\build\scratch\qa-byron-nvda-journal' -Steps B:\dev\writing\mundane\app\checks\byron-nvda.psd1 -WorkDirectory D:\build\scratch\qa-byron-nvda -ReportPath D:\build\scratch\qa-byron-nvda.txt
    ```

**State at 2026-11-26, Wave 2 (Slint UI/UX Design-System Overhaul):**
- **Foundation & Modularization:**
  - Pinned `app/Cargo.toml` to `jethaforge` `e1db3661ef0846129aa17aaf35da28f9774c14f4` and `jethac/slint` `769073f182119a8ec012d6b73c5a3271fd35dcc2`.
  - Split the 2,300-line `app/ui/app.slint` monolith into 17 clean modular Slint views (`types.slint`, `app.slint`, `launcher.slint`, `dashboard.slint`, `desk.slint`, `storylines.slint`, `canon.slint`, `ledger.slint`, `map.slint`, `queue.slint`, `voices.slint`, `assist.slint`, `kits.slint`, `checkpoints.slint`, `notebook.slint`, `settings.slint`, `action_form.slint`) using jethaForge's design system (`NavBar`, `SegmentedControl`, `Badge`/`StatusPill`/`Chip`, `Banner`, `SectionHeader`, `Card`/`CollapsibleSection`, `HorizontalSplitPane`/`SplitHandle`, `PathField`, `DiffBlock`, `EmptyState`, `PositionScrubber`, Lucide `Icons`).
- **Elevated Screens (Dark + Light 1440×900 & Narrow 1024×700):**
  - **App Shell & B-09 Overview Dashboard:** 6-tab top `NavBar` (`Overview`, `Desk`, `Story Lines`, `Canon`, `Queue (N)`, `Kits`) + active writing position pill + `Ctrl+K` command search; Series Overview dashboard showing writing position, word/scene/fact/thread metrics, queue breakdown, latest checkpoint, and one-click `New chapter` (B-11) / `Continue on Desk`.
  - **Desk (B-10..B-19, B-31):** Resizable 3-pane layout (Scenes | Prose Editor | Caret Canon/Markers/Notes sidebar — fixes #96), structured collapsible B-17 Plan Context card (`Establish` / `Plant only, do not state` / thread pills), Quick Note floating popover (B-18), `Finish` chapter trigger (B-19), true caret-level B-14 entity cards with struck-through expired aliases, voice phase pill, dimmed `Later (N)` collapsible, B-14 unlinked alias Link/Ignore callout, B-15 early-reveal quick-fix callout (`Replace` / `Move reveal`), contextual Marker bar with thread/fact pickers & edit/delete, and enhanced recovery banner with per-scene discard.
  - **Story Lines (`Main.png` / `GofMap.png` / `GofGrid.png` / `Grammar.png`, B-33, B-49):** Full 3-pane workspace with `THREADS` rail (overdue amber & offstage purple row tints), dashed `UNPLACED IDEAS` (place/drag onto map), `SEEN AS` scope switcher (`Author`, `Reader at ch N`, `Translator kit`), `Map | Grid` toggle, `Arrange by`, `Planned`/`Offstage` toggles, `Grammar` modal, zoom, elevated 2nd-screen `MapWindow`, and right inspector with thread-colored `left-bar` cards, author-only dashed Notebook & Checker callouts.
  - **Canon, Ledger, Map, Queue, Voices, Assist, Kits & Interchange, Checkpoints, Settings:**
    - Master-Detail **Canon** (`Author | Reader at…` with `PositionScrubber`, structured Fact editor + knower chips + provenance toggle, visual `Names & Aliases` timeline bars, Fix-it `DiffBlock`, Backfill).
    - **Ledger** with status filter `Chip`s, `Load-bearing` badges, quick idea capture, inline editor, one-step open thread, orphan markers tab.
    - **Map** indented plan tree with hierarchy connectors, story-method template picker (`plan_apply_template`), reorder/expand/collapse/synopsise/delete.
    - **Unified Queue** uniting Findings (evidence well + `Apply fix`), Waiting Markers (cross-scene), Translator Returns, Proposals & Stale reviews, and live Checker Rules toggles (`checker_rules`/`checker_set_rule`).
    - **Voice Phases** with SillyTavern Card V2/V3 JSON/PNG import/export; **Assist** (`Ask | Critique | Suggest facts | Continue | Rewrite`) with per-item preview exclusion (`exclude_items`, B-38) and scratch pad; **Kits, Publishing & Interchange** with native `PathField` pickers, scope/bound live preview, `Never in a kit` callout, Kit Diff `DiffBlock`, Scrivener/DOCX/Fountain/yWriter/Plottr/Manuskript/Lorebook import, and **Obsidian Vault (#7)** scope-aware Export & Import; **Checkpoints** timeline + `DiffBlock`; **Settings** with visual Dark/Light theme preview cards, OS Keychain indicator, and per-role bindings.
- **Verification:**
  - Added deterministic `--screenshots <out-dir>` visual verification harness (isolated synthetic "The Drowned Bell" project; never touches real user data) and visually verified 20 screenshots across Dark, Light, and 1024×700 layouts.
  - Expanded `--selftest` to **69 steps across 46 journeys** (added B-09 Dashboard, B-11 New chapter, B-36 Unified Queue + live checker rules, Obsidian reader vault export, B-38 `exclude_items` & B-39 Rewrite preview).

**State at 2026-11-26, Wave 1 (core/actions PR #2 & PR #3):**
- **UX-flow & checker "Later" journeys (`feat/core-ux-checker`):**
  - **B-09 / #22:** `series_overview` (strictly scoped dashboard summary: writing position, word/entity/fact/thread counts, overdue threads, queue counts, waiting markers, pending returns, stale flags, recovered drafts, last checkpoint).
  - **B-11 / #31:** `chapter_new` (atomic next chapter position + planned leaf `PlanNode` + first `Scene`).
  - **B-19:** `chapter_finish` (chapter-scoped continuity check, waiting markers, extraction readiness/preview, checkpoint prompt summary).
  - **B-36:** `queue_list` and `queue_act` (unified triage queue over proposed facts/extractions, continuity findings, waiting markers, translator returns, and stale-fact flags).
  - **B-26 / #47:** `byron_core::stale` retcon & chapter-edit stale-fact flagging wired into `canon_record_fact`, `canon_set_provenance`, `scene_save`, and `queue_list`.
  - **B-25 / #70:** `backfill_plan` and `backfill_step` (budgeted chapter-by-chapter walk from ch 1 with progress persistence).
  - **#71 Planner operations:** `plan_expand`, `plan_collapse`, and reveal-gated `plan_synopsise`.
  - **Checker rules & harnesses:** `#39` `glossary_drift` (with auto-fix), `#41` `unplanned_span`, `#43` `free_contradiction` (critic context + `context_sent`), `#44` `level_drift` (ignores stubs), `#45` `voice_drift` (optional, OFF by default), `#48` seeded-error precision/recall benchmark (`checker_benchmark.rs`), `#52` register derivation from relationship facts (`byron_core::register` + `register.yaml`), `#72` dedicated `PlantOnly` proptest (`plant_only_leaks.rs`), and `#87` parametric leak eval harness (`parametric_leak_eval.rs` + `docs/parametric-leak-eval.md`).
  - **Open product decisions kept untouched:** `#59` kit redaction defaults and `#88`/B-50 multi-writer model.
- **Housekeeping & Issue Triage:** removed untracked React/Tauri leftovers (`dist/`, `node_modules/`, `src-tauri/`, `tsconfig.node.tsbuildinfo`) and stale merged worktree (`mundane-rm`); audited all 81 open GitHub issues and closed 31 already-completed issues with commit/test evidence.
- **Ship-adjacent core/action gaps (`feat/core-ship-adjacent`):**
  - **B-14 caret canon & alias linking:** `canon_here` (aliased as `canon_at_offset`) accepts `caret` UTF-8 byte offset, reports `focused_entity`, `at_caret`, and unlinked `alias_candidates` with `suggested_entities`; added `alias_link`, `alias_ignore`, `alias_delete`.
  - **B-15 early-name fix:** `prose_early_names` includes `suggested_replacement`; added `early_name_fix` (`mode: replace | reveal`).
  - **B-38 preview item removal:** every Assist preview item carries stable `id` and `removable`; `exclude_items` drops removable items before prompt build and approval hashing.
  - **B-39 continue & rewrite:** added `ProviderOperation::Continue` / `Rewrite` (`Role::Drafter`) and `assist_continue` / `assist_rewrite` (strictly preview-gated, session-scoped, scratch-only — never mutates manuscript).
  - **Lower #137 gaps:** `marker_waiting_all`, `canon_delete_fact`, `canon_set_provenance`, `marker_edit`, `marker_delete`, `note_edit`, `note_delete`, `plan_delete`, `plan_reorder`, `checker_rules`, `checker_set_rule`, `checker_apply_fix`, `draft_list`, `draft_discard`, `Workspace::drafts_waiting_details` / `discard_waiting_draft`, and enriched `story_lines` (`bands`, `writing_position`, `kit_bound`, offstage quiet counts/labels, author-only `notes` and `overdue_warnings`). (`voice_phase_import_card` is coordinated as an alias on `byron-interchange`'s `card_import`.)

**Earlier on 2026-11-26.** Main was `79ebfc5` (PR #138). Merged since #130, each on green Windows gates and Linux CI:

- **#132:** after the palette ran an action, nothing had the focus and every shortcut was dead until a click. This was the self-test's one-off "Ctrl+6 did not show the Ledger", which only showed when step 31 failed first. Step 32 now presses Ctrl+6 over the open form on every run.
- **#133:** release builds. A tag builds a Linux tarball, a Windows zip and, for stable tags, a per-user MSI. The self-test runs on each unpacked archive and on the installed MSI, which is then uninstalled. The PR's own run passed 38 of 38 journeys on all three. See `docs/releasing.md`.
- **#134:** a thread's title, notes, quiet limit, weight and who it concerns are edited from the Ledger (`thread_edit`).
- **#135:** model assistance.
  - `assist_ask`, `assist_critique`, `assist_extract`, `assist_accept` and `assist_keep` are in the registry, and the Assist panel opens with Ctrl+Shift+A.
  - Nothing is sent before a preview whose approval the send quotes.
  - The context is built in the session's scope: reader and translator sessions never send later facts, unrevealed names, citations or findings.
  - Tests use a loopback model: `tests/assist.rs` and self-test steps 54 to 58.
- **#136:** the #92 author workflow from 2026-10-11, scripted (`byron-studio --workflow`, `docs/author-workflow-92.md`). It passed 12 of 12 on Linux and Windows release builds; the evidence is in `docs/evidence/author-workflow/`.
- **#137:** user-facing React behaviour the audit had counted as shell-only:
  - markers linked to a thread and a fact;
  - scenes in any book;
  - entity rename and notes;
  - names with an end date, edited in place;
  - Mark paid starting where the Desk is;
  - a comparison on show that follows canon edits.

The self-test is now 64 steps for 43 journeys.

Still open:
- **Lower audit gaps, not ported:**
  - waiting markers across scenes;
  - provenance back to authored;
  - a model per role;
  - a quick note on the Desk;
  - recovery details in the banner;
  - one-step open threads;
  - load-bearing shown on the Ledger row.
- **Continue and rewrite with a model (B-39):** not built.
- **Removing items from a preview (B-38):** not built.
- **IME and NVDA:** not rerun on the panels added since `ecb5e13` (Assist, the thread form, the marker bar's links).
- **No tag has been pushed,** so there is no draft release yet.

**Earlier on 2026-11-26.**

**State at 2026-11-26.** Main is `46a79d2` (#130, merged with a merge commit; Windows gates and Linux CI green). The React frontend (`src/`, 41 test files, 421
test cases) and the Tauri crate (`src-tauri/`, 69 tests) are deleted, with
`package.json`, the Vite, ESLint and TypeScript configs, and the CI
`frontend` job. Byron's only desktop is the Slint app in `app/`, and
neither the app nor CI installs Node or `@jethac/tools-frontend-stack`.
Every disappearing test was audited (the table is in the removal PR):
220 frontend tests were already carried by Rust tests or the self-test,
148 tested only the React or IPC boundary, and 41 tested model assistance
(ask, critique, extract), which the Slint app does not offer yet. The gaps
were ported to `byron-app` tests: `provider_service.rs` (36 of the 37
provider tests, through a direct dispatcher instead of Tauri's IPC mock),
`keychain_persistence.rs` (Linux), and new Workspace, action and settings
tests. Two rules the Slint port had quietly reversed are restored: a path
argument keeps its exact bytes (issue #98), and dropping a thread keeps its
recorded payoff. The unused `byron_app::translator_returns` and
`byron_app::divergences` modules (Tauri command bodies) are deleted; the
registry actions cover both.

**Quiet window, 2026-11-26** (release build of main `ecb5e13`, harness lock
and foreground guard): IME on the scene editor, Google 23/0 and Microsoft
18/0; on a panel field (New note), 15/0 and 12/0. NVDA 62/0, including
Story Lines and its own window; the foreground guard accepts the second
window as it is (it checks the foreground process). Step fixes: #129.

Gates on #130: Windows `cargo test --workspace --locked` 453 passed, 0
failed, 2 ignored; workspace and app clippy clean; the app builds; the
self-test passes 38 of 38 journeys, 56 of 56 steps. Linux CI (stadia-testbed,
xvfb): `rust` and `app` green, including the moved `keychain_persistence`
(3 of 3) and `provider_service` (36 of 36) suites. Main has no
`package.json`, no `.ts` or `.tsx` file, no `src-tauri`, and no Tauri or
`tools-frontend-stack` entry in either `Cargo.lock`. `journeys.mjs` marks
the React app removed on every Byron row (writing `f66c002`).

- **Not carried over:** model assistance (ask, critique, extract, accepting
  suggestions). Its service is still in `byron_app::provider`, and its
  tests run there, but no Slint screen exists for it. 41 frontend tests
  covered it. No Ship journey needs it. Also not carried over: editing a
  thread's entities from the Ledger.

**State at 2026-11-25, end of the fourth agent's run.** Main is `d0fe2ae`
(#126 Story Lines, two screens, launch memory, X-04 Byron test; #127 older
panels onto actions, B-13 recovered drafts). Every Byron Ship journey in
`B:\dev\web\writing\data\journeys.mjs` has a self-test step and passes
on Windows and Linux CI: 38 of 38 journeys, 56 of 56 steps (Linux runs
45555383660, 45557428976). The journey list was updated and pushed
(writing `f0759f1`, deployed). A Windows release build of main (`byron`
and `byron-studio`, `D:uild-cache\*
elease`) passes the self-test:
38 of 38, 56 of 56.

- **Done 2026-11-26:** the IME and NVDA reruns owed here (see the top
  of this file).
- **Not built (no Ship journey needs it):** drag-to-dock; deleting facts,
  markers, notes, names and plan nodes; rule toggles and Apply fix; card
  import for voice phases; a Housecat-side X-04 test (Housecat's).


## Resume here

**Handoff, 2026-11-24.** The agent that did the work below stopped here
because its context was full. Everything is merged; the tree is clean; no
branch holds unmerged work and no build or check is running.

- **Main is `1248a09`** (PR #120) plus the PR that adds this block. Since
  then (a new agent took the lane over on 2026-11-24): #122, the IME and
  NVDA reruns with steps for the notebook and Canon; and the wider fact
  form (B-20), which is done: see "Resumed" below.
- **Order of work from the coordinator** (2026-11-24): the wider fact form
  (B-20), Map and plan context (B-17, B-32), the checker queue (B-35),
  voice phases (B-34), the canon sidebar and early-name warning (B-14,
  B-15), settings (B-47), docking (B-49). The Story Lines map (B-33) waits
  for the Map. Merge on green local gates; report STATUS to the
  coordinator (`main`) after each merge; `request_key` alone is enough for
  retries, no time-window variant.
- **How a panel is built here** (copy the Ledger, markers or notebook):
  1. Actions in `crates/byron-app/src/actions_*.rs`, registered in
     `actions.rs`: a dry run for every write, idempotent, errors with a
     next step, Author-only where the data is the author's. Tests in
     `crates/byron-app/tests/actions.rs`, and add any new read tool to the
     reader sweep in `no_tool_returns_canon_or_prose_past_the_sessions_scope`.
  2. A model in `crates/byron-app/src/workspace.rs` that calls
     `panel_action` (never the store), with tests in `tests/workspace.rs`.
  3. The panel in `app/ui/app.slint` and its wiring in `app/src/main.rs`;
     buttons call the model. A button that acts on the editor's selection
     reads it from the editor, and the self-test goes through the same
     function.
  4. Self-test steps in `app/src/selftest.rs` named by journey id, driven
     with real key events where the journey is a keyboard one.
  5. `docs/agents.md`, `docs/slint-port.md` and this file.
- **Gates before a merge:** `cargo fmt --all -- --check`, `cargo test
  --workspace --locked`, `cargo clippy --workspace --all-targets --locked
  -- -D warnings`; in `app/`: `cargo fmt -- --check`, `cargo clippy
  --locked -- -D warnings`, `cargo build`; then `byron-studio --selftest
  <empty dir>` with `BYRON_CLI` set to the built `byron`. With a Housecat
  build: `HOUSECAT_HEADLESS=... cargo test -p byron-cli --test
  cross_app_mcp --locked -- --ignored`. Run app clippy before committing:
  it has caught things the build did not.
- **After a panel that adds text entry or new controls,** run the real
  IME check (Google and `-JapaneseIme Microsoft`) and the NVDA steps, one
  at a time on a quiet machine; commands are in `app/checks/README.md`.
  They were last run on main `8a43b5c` (2026-11-24, after the notebook and
  the Canon changes), on the scene editor and on a notebook and a Canon
  field; results are in `app/checks/README.md`. Use a
  copy of the harness exported from jethaForge main (`git archive
  origin/main tools/ui-harness`), because the shared jethaForge working
  tree is often on another lane's branch.
- **Tooling quirks:** keep build output on D: (the untracked
  `.cargo/config.toml` files do that); a bash heredoc that contains an
  apostrophe fails, so write patch scripts to a file first; `cargo fmt`
  reflows code, so check text anchors against the formatted file; long
  commands get moved to the background, so write results to a file and
  wait for the completion notice.
- **Open with other lanes:** nothing is blocking. Housecat's CI job
  `cross-app` pins Byron `e9f34fd` and was reported green on Linux.
  jethaForge said the next shell change lets shortcuts work with nothing
  focused; it is in `72e41e1`, and the re-focus on every panel change in
  `app/ui/app.slint` was left as it is.
- **Linux CI is green** (2026-11-24, run 45352065599 on main `232b371`):
  the `rust`, `app` and `frontend` jobs passed on the runner, and the app
  job's self-test under `xvfb-run` passed 30 of 30 journeys, 43 of 43
  steps. The packages are installed and the runner's full disk was
  cleaned. Check each merge's run with `gh run list -R jethac/byron`.
- **Known gaps to pick up when in the area:** markers, notes and
  names cannot be edited or deleted; the marker bar has no thread or fact
  picker; a name has no known-until field on the panel; the action form
  is plain text fields with a JSON result; issues were not triaged
  against the work merged since #111.

**Resumed 2026-11-24.** `app/` is pinned to jethaForge `72e41e1` and Slint
`688a805`. Checked on that pin, Windows debug: build, clippy and fmt
clean; self-test 27 of 27 journeys, 38 of 38 steps; real Japanese IME 23
passed, 0 failed with Google Japanese Input and 18 passed, 0 failed with
Microsoft's; NVDA steps 27 passed, 0 failed.

- That pin keeps shortcuts working after the focused control goes away,
  so the re-focus on every panel change in `app/ui/app.slint` could be
  reduced to the two places where the focus should land somewhere
  particular (the idea field, the scene editor). Not done; it works as
  it is.
- Housecat reported Byron's cross-app test green on Linux in Housecat's
  CI (Housecat master `2dc0b7e`, run 45242805990, Byron `e9f34fd`). Not
  checked from this side.
- Markers (B-16, B-31) are in: four `marker_*` actions, a marker bar on
  the Desk, marks drawn over the text, and waiting markers as notices.
  Self-test 27 of 27 journeys, 38 of 38 steps.
  Follow-ups recorded, not built: no way to edit or remove a marker (the
  store has no such operation); no thread or fact picker on the marker
  bar (the action takes both); no list of waiting markers across scenes.
- The notebook (B-18) is in: `note_list`, `note_add`, a panel on Ctrl+7.
  Self-test 28 of 28 journeys, 40 of 40 steps. Follow-ups, not built: no
  edit or delete for a note; "never sent to a model" has no test because
  no model call exists in the app yet.
- Names and the reader preview (B-21, B-22) are in, on the Canon panel,
  and the whole Canon panel now runs registry actions (add entity, save
  fact, record name, preview). Self-test 30 of 30 journeys, 43 of 43
  steps. A taken name is refused unless a namesake is meant
  (`allow_same_name`), by the coordinator's rule that a name is not an
  identity; `request_key` makes a retry safe. Follow-ups, not built: no
  known-until field for a name on the panel; names cannot be edited or
  deleted; "exact repeat within a short window" was not implemented as a
  second way to recognise a retry.
- The wider fact form (B-20) is in. `canon_record_fact` takes `known_by`
  and `when`; the Canon form has the value as text or an entity, true
  until, the in-world date, confidence and who knows it, loads all of it
  back for an edit, and can leave an edit ("Stop editing"). Namesakes are
  told apart in pickers and fact rows ("Mira (object)", "Mira (character,
  …PY7W)"). This also fixes a bug: editing a fact whose value was an
  entity used to save the entity's id as text. Self-test 30 of 30
  journeys, 44 of 44 steps. Not built: deleting a fact; setting an
  "extracted by" provenance by hand. The form is now tall, so on a small
  window few fact rows show without scrolling. The NVDA steps for Canon
  count Tab stops and were updated for the new fields.
- **2026-11-25, a third agent took the lane over.** B-20 merged as #123.
  Plan top-down (B-32) and plan context (B-17) are in: three actions
  (`plan_list`, `plan_save`, `plan_context`) in
  `crates/byron-app/src/actions_plan.rs`; the Map panel on Ctrl+8 (label,
  parent, span, status, summary, synopsis, threads, facts to establish and
  to plant; a click on a row edits it); the covering nodes above the Desk
  editor, innermost first. A reader's session sees a node's synopsis, never
  its summary or links. Self-test 32 of 32 journeys, 47 of 47 steps. Not
  built: deleting or reordering nodes in the panel (`order` is in the
  action only); the Map has no tree drawing, only an indented list.
- #124 merged (B-32, B-17), green on Linux CI (run 45523739934: 32 of 32
  journeys, 47 of 47 steps).
- Then, on branch `checks/queue-and-voices`: the check panel (B-35,
  Ctrl+9: findings by severity, evidence in words, stable ids); voice
  phases (B-34: `voice_phase_list`, `voice_phase_save`, a panel from the
  palette); the Desk sidebar (B-14: `canon_here`) and early-name
  underlines as the author types (B-15: `prose_early_names`, built on
  `byron_core::checker::early_names`); settings (B-47: theme, providers,
  keys in the keychain, role bindings; `byron_app::settings`, not
  registry actions on purpose). Self-test 36 of 36 journeys, 52 of 52 steps on Windows.
  Not built: rule toggles and "Apply fix" on findings; card import and
  per-line example choice for voice phases; caret-level (not scene-level)
  sidebar and the alias-match "Link" offer; a fix menu on early names.
- Next: docking (B-49: re-pin jethaForge to `58b0caf` or later, use
  `tools_frontend_slint::windows::WindowHost::detach_to` with
  `monitors()` and `point_on_other_monitor` from jethaForge PR #83), Story
  Lines (B-33: jethaForge `ThreadMap`; a `story_lines` action is drafted),
  then the older panels onto actions (Desk, Checkpoints, Kits, Returns),
  then IME and NVDA reruns. The journey list's `slint`/`test` fields live
  in `B:\dev\web\writing\data\journeys.mjs`; update them when a
  journey passes on Linux CI (push to that repo's main redeploys the site).

- **2026-11-25, a fourth agent took the lane over** (Jetha's priority now:
  every journey's function in, no visual polish; plain stock controls).
  Branch `lines/story-lines-and-screens`: Story Lines (B-33: the
  `story_lines` action, jethaForge `ThreadMap` and `ThreadGrid` on Ctrl+0,
  re-pinned to jethaForge `d002950`); two screens (B-49: "Move Story Lines
  to the other screen" opens it in its own window on another monitor, a
  selection is shared, Enter or "Open on the Desk" opens the scene in the
  main window, and the window's place is kept for the next launch); the
  app remembers the open project and the theme (B-02 reopen on launch,
  B-47) in `ui.json` beside `providers.json` (`byron_app::prefs`, not an
  action: it is the machine's, not the project's). X-04's Byron side has a
  test: a translator kit carries each voice phase as a decided boundary
  with its card, and nothing past the bound or the author's direction.
  Not built: drag-to-dock (a command moves the window instead).
  Merged as #126 (Linux CI run 45555383660: 38 of 38 journeys, 55 of
  55 steps).
- Branch `panels/onto-actions`: every older panel now runs registry
  actions: the Desk's scene add and save (`scene_add`, `scene_save`),
  Checkpoints (`checkpoint_list`, `checkpoint_pending`,
  `checkpoint_record`, `checkpoint_restore`), Kits (`kit_export`,
  `archive_export`, `publish`, `manuscript_import`, `archive_import`,
  `kit_diff`), Returns (`returns_list`, `returns_import`,
  `returns_decide`) and the fix-it (`project_fork`, `divergence_compare`,
  `divergence_decide`). `checkpoint_record` now returns its archive and
  manuscript paths, `divergence_compare` each side in words, and
  `returns_list` the translator's own note id. Only creating, opening and
  closing a project (which make the session) and the local draft journal
  stay outside the registry. Errors are the action's, with its next step.
  Also B-13: opening a project names the other scenes with a draft
  waiting from an earlier run.
- **Main** is ahead of everything else; there is no long-lived branch.
  Merged so far: #103 (steps 0 and 4), #105 to #111 (the Slint port, the
  action registry, the MCP server), #112 (the cross-app scenario and the
  last CLI commands onto the registry), #113 (actions in the desktop
  app), #114 (re-pin to jethaForge `085e26f`), and the PR that carries
  this update (the Ledger, NVDA steps).
- **Merging:** Jetha's standing authorization (2026-11-23, relayed by the
  coordinator): merge your own PRs when the local gates pass, with the
  gate results in the PR or merge commit; close issues the merged work
  completes, with evidence. No force-push to main. The git remote URL
  stays as it is.
- **Peers:** messages go through `SendMessage`. `main` is the coordinator.
  The Housecat lane changed hands on 2026-11-24; its address is
  `a1c40e0685f8d4bbe`.
- **Build output stays off B:.** Root workspace
  `D:/build-cache/byron-target`, the Slint app
  `D:/build-cache/byron-slint-target` (set by untracked
  `.cargo/config.toml` files). Under WSL set
  `CARGO_TARGET_DIR=/mnt/d/build-cache/byron-linux-target`.
- **CI runner** (`sg-byron`, machine `stadia-testbed`): has `xvfb` and
  `gnome-keyring` now; Linux CI passes (see "Resume here").
- **Waiting on the Housecat lane:** the result of its CI job `cross-app`,
  which runs Byron's cross-app test on Linux at a pinned Byron commit.
  After this PR merges, send it the new commit: the test now uses
  Housecat's `kit_segment_list` and `kit_record_list` (Housecat master
  `1a44bf5` or later).
- **Panels route through actions.** The coordinator's rule (2026-11-24):
  a panel's buttons call the registry actions, so the panel, the palette
  and MCP are one code path. The Ledger does. Desk, Checkpoints, Kits,
  and Returns are to be moved when they are next worked on. The Ledger,
  markers, the notebook and Canon are done.
- **Next, in order:** wider fact form (B-20), Map
  and plan context (B-17, B-32), checker queue (B-35), voice phases
  (B-34), canon sidebar and early-name warning (B-14, B-15), settings
  (B-47), docking (B-49). The Story Lines map (B-33) waits for the Map.

## Agents: one registry for the palette, the command line and MCP

Reference: `docs/agents.md`.

| What | Evidence |
|---|---|
| `byron_app::actions`: 40 actions, each with a name after its journey, a parameter list, a dry run if it writes, idempotent writes, and errors that say what to do next. `byron actions`, `byron do` and `byron mcp` read it. | `cargo test -p byron-app --test actions --locked`: 10 passed (2026-11-24). |
| A-04: nothing past a session's scope comes back from any read tool, for every bound of a 12-chapter series; an entity is found by a name only where the scope knows it. The store's scope property tests also run through the tools. | Same suite, and `scope_properties_mcp.rs`. |
| Every older command (`init`, `import`, `canon add`, `canon sync`, `facts-at`, `kit export`, `kit diff`, `check`, `leaktest`, `publish`) runs a registry action. The command line has no canon or kit code of its own. | `crates/byron-cli/tests/cli_smoke.rs` passes unchanged. |
| A-05: X-01, X-02 and X-03 driven across `byron mcp` and Housecat's `housecat-headless mcp`, tools only. | `HOUSECAT_HEADLESS=... cargo test -p byron-cli --test cross_app_mcp -- --ignored`: 1 passed on Windows against Housecat master `37c8b73` (2026-11-24). Not run on Linux, not in CI. |
| The desktop app: every registry action is in Ctrl+K and an Actions menu, generated from the registry. An action that needs parameters opens a form built from its parameter list, with Preview for writes. `Workspace::run_action` calls the same `actions::call` as `byron do` and MCP. | `cargo test -p byron-app --test workspace --locked`: 43 passed. Self-test steps 27 to 31: the palette runs the continuity check and `byron do` returns the same JSON. |

| The Ledger (B-29, B-30): ideas, promotion to a thread, open / overdue / paid / dropped with counts. Six `thread_*` actions; the panel (Ctrl+6) lists what `thread_list` returns and its buttons run the actions. Overdue is whatever the continuity check reports for the thread. A reader's session never sees an idea, a note or a warning. | `actions.rs::ideas_become_threads_and_the_ledger_shows_what_is_owed`, `workspace.rs::the_ledger_catches_ideas_and_tracks_promises_through_the_actions`; self-test steps 32 to 35. |
| Markers (B-16, B-31): words are marked by quoting them or by selection; a marker whose words are rewritten waits with its note and links until it is reattached or let go. A reader's session sees a marker only on prose it can read, and never the author's note. | `actions.rs::prose_is_marked_and_a_marker_survives_a_rewrite_by_waiting`, `workspace.rs::the_desk_marks_a_selection_and_reattaches_it_after_a_rewrite`; self-test steps 36 to 38. |
| Screen reader (B-48): NVDA steps for panels, the editor, save, the Ledger, the palette and an action. | `app/checks/byron-nvda.psd1`: 26 passed, 0 failed, 1 known gap (2026-11-24). Real IME: 21 passed, 1 failed, the failure a shell bug fixed in jethaForge's next pin. Both in `app/checks/README.md`. |

Not done here: the five older panels still call the workspace's own
methods and not the actions; the action form is text fields and a JSON
result; no action yet for markers, the notebook, the plan or voice phases.

## Step 0: housekeeping

### Pull

Local `main` was 124 commits behind and is now at `58b4bee`
(`git pull --ff-only`).

### One repo, one tracker

`splatterfacegames/byron` and `jethac/byron` are the same repository after a
transfer, not two trackers:

```
$ gh api repos/splatterfacegames/byron --jq '.full_name,.id'
jethac/byron
1377156781
$ gh api repos/jethac/byron --jq '.full_name,.id'
jethac/byron
1377156781
```

Both `gh issue list` calls return the same 101 open issues (#1 to #90 and
#92 to #102; #91 is a merged PR). There is nothing to pick or transfer.
The local `origin` URL still names the old owner and works through the
redirect; it was left alone on the coordinator's instruction. The workspace
`repository` field in `Cargo.toml` was corrected to `jethac/byron` on this
branch.

### Branch triage

`git cherry origin/main <branch>` reports patches missing from main on 14
remote branches. Four of them are `review/*` names for the same commit as a
`delivery/*` branch, so there are 10 distinct tips and 14 distinct commits.

Method: for each unmerged commit, find a commit on main with the same
subject; count how many of the lines the commit adds are present in main's
copy of the same file today; and list the later commits on main that
reworked those files. A trial merge (`git merge-tree --write-tree`)
conflicts for every branch, which fits: main carries rewritten versions of
the same files.

| Branch (tip) | Unmerged commits | Verdict | Why |
|---|---|---|---|
| `delivery/assistance` (`252274c`) | `485f629`, `ecec374` | Superseded | Same-subject commits on main: `0d50349`, `dbc010f`. 89% and 94% of the added lines are in main. The rest was reworked by `7714a25`, `99ff662`, `463b590` and `2e0879f` (request identity, production handlers, guarded acceptance). |
| `delivery/formats` (`adb3500`) | `adb3500` | Superseded | On main as `51cfec8`. One of 671 added lines differs, in `export.rs`, later changed by `1ad92e8`, `b846c26` and `f650bea`. |
| `delivery/recovery` (`3b2e2c0`), twin `review/recovery-final` | `3b2e2c0` | Superseded | On main as `b162db4`. 96% of lines present; `editorStore.ts` was reworked by `f4ee3aa`, `232fc8f` and `748dd25`. |
| `delivery/recovery-corrections` (`69ce537`), twin `review/recovery-corrections-final` | `b14d703`, `80a9924` | Superseded | Same two commits as above after a rebase: on main as `b162db4` and `2a73f2d` (0 of 11 lines missing). The branch's other 12 commits are already patch-identical to main. |
| `delivery/recovery-integration` (`ddc5dce`) | `b14d703`, `80a9924` | Superseded | Same two commits again; its other 10 commits are on main. |
| `delivery/plan-links` (`fcb483b`), twin `review/plan-links-final` | `b14d703`, `80a9924`, `5952e93` | Superseded | The two recovery commits as above, plus `5952e93`, on main as `24c5e4f` (3 of 588 lines differ, reworked by `dcd08fd`). |
| `delivery/translator-returns` (`ee4eae8`), twin `review/translator-returns-final` | `41fe4d7`, `e99b40a` | Superseded | On main as `0a46afb` and `d931cda`; 97% of lines present, the rest replaced by the corrections `4fc1082`, `22c4743` and `f27bc54`. |
| `devin/wf-core` (`bac6902`) | `01ad983`, `d170cee`, `bac6902` | Superseded | Squash-merged as PR #91 (`317707b`). 98% of `01ad983` is in main; both CI commits are fully present. |
| `devin/wf-vendor` (`5b113fe`) | `01ad983`, `5b113fe` | Superseded by a different design | `5b113fe` vendors Housecat's `git/` and `mt/` modules (5,363 lines from Housecat `bf7c509`). 99% of it is absent from main, on purpose: main has its own, much smaller `byron-git` and `byron-providers`. See TDD §2, "Reconciliation". Keep the branch only as the record of what was not taken. |
| `devin/wf-embed` (`4103a28`) | `01ad983`, `4103a28` | Needs work; no PR | `4103a28` is the only unmerged substance: a real `byron-embed` (ONNX runner, embedder, queue) and a semantic retrieval leg, 1,177 lines, for #62 and #63. Main's `byron-embed` is a six-line stub. The branch is based on the 2026-09-20 core, which main has since rewritten (`retrieve.rs`, `repo/scenes.rs`), so it cannot be merged or rebased as it stands. It is the starting point when embeddings are scheduled; the README lists them as future work. |

No branch was worth a PR as it stood.

### Branches deleted (2026-11-23)

With Jetha's approval, relayed by the coordinator, 55 remote branches were
deleted: the 13 triaged as superseded, and 42 whose every patch is on main
(12 are ancestors of main; 30 were rebased or squashed in, so `git cherry
origin/main <branch>` lists no `+` commit). Each was re-checked with
`git cherry` and `git merge-base --is-ancestor` immediately before deletion.
The remote now has `main`, `integration/kit-reader`, `slint/port` and
`devin/wf-embed`.

Everything can be restored. Before deleting, each tip was saved twice:

- as a local ref `refs/archive/<branch>` in the checkout at
  `B:\dev\writing\mundane`;
- in the bundle `B:\dev\writing\byron-deleted-branches-2026-11-23.bundle`
  (verified with `git bundle verify`), which holds all 55 refs.

To restore one: `git push origin refs/archive/<branch>:refs/heads/<branch>`,
or from another clone
`git fetch <bundle> refs/archive/<branch>:refs/heads/<branch>`.

| Branch | Tip | Why it could go |
|---|---|---|
| `debug/native-wal` | `66b5163b73505cb96f04d15848335e7e5109877c` | merged into main |
| `delivery/assistance` | `252274cf26ab35e0af223cc94b3206df470f03fc` | superseded (2 commit(s) not on main; see the triage table) |
| `delivery/assistance-integration` | `e4683de818a04953195b8ab88336a48bf13bed6f` | every patch is on main |
| `delivery/author-guide` | `56bc802a32d677e048af8b99fbba4226475b06e6` | every patch is on main |
| `delivery/author-studio` | `58b4bee0d5c1c38878c9cc13bc7347066324db4a` | merged into main |
| `delivery/checker` | `f0f2c131ac778f56200ea06afba95382a2b027ec` | every patch is on main |
| `delivery/checkpoint-transition-epoch` | `7997c70300817586224cf17ce48d430d9e1baec7` | every patch is on main |
| `delivery/desk-navigation-save-origin` | `4c88932d36c40f974078bc799546cd8599865065` | every patch is on main |
| `delivery/desktop` | `3f11777e3fbfa8a3fa6fa374047ccb12cadb6b95` | every patch is on main |
| `delivery/desktop-io` | `8f63842ae7075de43af064a7867bb5779b5fa795` | every patch is on main |
| `delivery/divergence-integration` | `c666a0104047cff4f3be8ff299af58b873ca8f22` | every patch is on main |
| `delivery/divergence-labels` | `4d5416b44bc07509cde35e944311327dc167bc7e` | every patch is on main |
| `delivery/divergence-races` | `f9226e8748195e4df6320ac6862987d5cbdead81` | every patch is on main |
| `delivery/divergences` | `0010c1d9b9ab0fc2172fdc0e33cf1f79011e9154` | every patch is on main |
| `delivery/formats` | `adb35000af8d0cf97f394f160c03e1a4c8ca8384` | superseded (1 commit(s) not on main; see the triage table) |
| `delivery/kits-corrections` | `c973c0f4a866a70072793d5d685f2a27f8ceb09c` | every patch is on main |
| `delivery/ledger` | `0f099b70c0f782b61dc34b88035884d0f218ff2b` | every patch is on main |
| `delivery/ledger-integration` | `ab87b926bc9109c9bef224e0c985470c65867d10` | every patch is on main |
| `delivery/plan-links` | `fcb483b561fe692b7ff8e1e058c8f64c35b270ac` | superseded (3 commit(s) not on main; see the triage table) |
| `delivery/plan-scope-corrections` | `cf1a7f1608be28599c8bcf0d99a84a54a9d82ea4` | every patch is on main |
| `delivery/provider-request-identity` | `2b2844b8195bfe03fa47573c6d1301d4a121a74e` | every patch is on main |
| `delivery/providers-git` | `0971dca9bb8d144915beb503157e1091e0a02877` | every patch is on main |
| `delivery/publishing` | `bf230ede4aeee9b1ef15339a8e5cfc66942b69cf` | every patch is on main |
| `delivery/recovery` | `3b2e2c06ea1649da17360a67bbe4204cacd5cd37` | superseded (1 commit(s) not on main; see the triage table) |
| `delivery/recovery-boundary-corrections` | `da821f67dc993b139bbcbac26947568886a123cd` | every patch is on main |
| `delivery/recovery-corrections` | `69ce53735ab31258e01e8df1cf790b7178e4308f` | superseded (2 commit(s) not on main; see the triage table) |
| `delivery/recovery-integration` | `ddc5dcef2bc326f69d7c0784e4b6485c4ee53ae0` | superseded (2 commit(s) not on main; see the triage table) |
| `delivery/review` | `6ec82437eaacf467d10e5e999a279d995c5c4418` | merged into main |
| `delivery/scoped-import-guard` | `e217f3f47d4bd067dc7aa04954da873f27e08ef4` | every patch is on main |
| `delivery/thread-settlement-scope` | `1493bb160c4193b25faa73e64101e74902433466` | every patch is on main |
| `delivery/translator-return-corrections` | `77c33d513ba18063c1c89c5680ddb5dac7ee9c3b` | every patch is on main |
| `delivery/translator-return-integration` | `7d401044db360ed9b8208e805c3cceacb943dfdd` | merged into main |
| `delivery/translator-returns` | `ee4eae87a67c459e691387facb1153fc2b43daae` | superseded (2 commit(s) not on main; see the triage table) |
| `delivery/writing-layout` | `5609ec9ff1effd4a523d8dc114cbb7916575e55a` | every patch is on main |
| `devin/wf-core` | `bac6902f32fe1aa67a70ddf73aa2d55fbede59fe` | superseded (3 commit(s) not on main; see the triage table) |
| `devin/wf-vendor` | `5b113fea341c2bac537b0fb82ad4baca70fdbea5` | superseded (2 commit(s) not on main; see the triage table) |
| `review/delivery-requirements` | `62a75d1c02801e73f05f575ede6acae9b248b97c` | merged into main |
| `review/divergence-final` | `7bcadcf17c803feacbe4c32ae9184e1fdd98e560` | merged into main |
| `review/editor-recovery-final` | `573901e6002c21c88b48a8167eae4b6265839da2` | merged into main |
| `review/editor-recovery-followup` | `748dd255afcb7481a246ef7467bb5ee5256de776` | merged into main |
| `review/final-author-requirements` | `39c330c4a0ce563b20048e16fb54d630a54b815a` | merged into main |
| `review/kits` | `62a75d1c02801e73f05f575ede6acae9b248b97c` | merged into main |
| `review/linux-handoff-final` | `97739e2b386f16ad9c4ce5ea94cd4ee03ea83e45` | merged into main |
| `review/plan-links-final` | `fcb483b561fe692b7ff8e1e058c8f64c35b270ac` | superseded (3 commit(s) not on main; see the triage table) |
| `review/plan-scope-final` | `cf1a7f1608be28599c8bcf0d99a84a54a9d82ea4` | every patch is on main |
| `review/provider-identity-final` | `2b2844b8195bfe03fa47573c6d1301d4a121a74e` | every patch is on main |
| `review/recovery-boundary-final` | `da821f67dc993b139bbcbac26947568886a123cd` | every patch is on main |
| `review/recovery-corrections-final` | `69ce53735ab31258e01e8df1cf790b7178e4308f` | superseded (2 commit(s) not on main; see the triage table) |
| `review/recovery-final` | `3b2e2c06ea1649da17360a67bbe4204cacd5cd37` | superseded (1 commit(s) not on main; see the triage table) |
| `review/scoped-import` | `e217f3f47d4bd067dc7aa04954da873f27e08ef4` | every patch is on main |
| `review/thread-settlement-final` | `1493bb160c4193b25faa73e64101e74902433466` | every patch is on main |
| `review/translator-return-corrections-final` | `77c33d513ba18063c1c89c5680ddb5dac7ee9c3b` | every patch is on main |
| `review/translator-returns-final` | `ee4eae87a67c459e691387facb1153fc2b43daae` | superseded (2 commit(s) not on main; see the triage table) |
| `review/writing-layout` | `5609ec9ff1effd4a523d8dc114cbb7916575e55a` | every patch is on main |
| `verify/plant-properties` | `0b95c517346fba8fb9c48717e4f534a9e59008fe` | merged into main |

### Issue triage

All 101 open issues were judged against their own "Done when" line, reading
`origin/main` `58b4bee` and the delivery evidence on #92, #97 and #102. The
pass was read-only and did not run the tests it cites; the gate results
below are the runs that happened. Jetha approved closing the first two rows and rewriting the three
superseded issues on 2026-11-23, relayed by the coordinator. That was done
the same day (see
"Issue actions taken" below).

| Verdict | Count | Issues |
|---|---|---|
| Close | 14 | #3, #5, #6, #13, #14, #38, #42, #50, #55, #92, #93, #97, #101, #102 |
| Close; the UI half is React, so re-verify after the Slint port | 5 | #94, #95, #98, #99, #100 |
| Delivered on React only; keep open until the port re-delivers it | 4 | #32, #33, #34, #96 |
| Superseded by the Slint decision | 3 | #21, #89, #90 |
| Unsure; needs an owner's call | 14 | #7, #10, #11, #16, #19, #26, #29, #36, #49, #51, #61, #67, #68, #72 |
| Keep open | 61 | all others |

**Issue actions taken (2026-11-23).** Closed, each with a comment citing
its test or commit: #3, #5, #6, #13, #14, #38, #42, #50, #55, #92, #93,
#97, #101, #102, and (backend complete, UI to be redone) #94, #95, #98,
#99, #100. Opened #104 to track the Slint port, with those five UIs on its
list. Rewrote #21, #89 and #90 as Slint tasks and left them open. The 14
"unsure" issues are untouched. #53 and #57 were closed when PR #103
merged. Open issues: 81.

Evidence for the 14:

| # | Evidence on main |
|---|---|
| 3 | `crates/byron-core/src/position.rs` tests `ordering`, `roundtrip`, `sort_keys_prefix`, `canon_positions_have_no_para` |
| 5 | `repo/entities.rs`; `byron-core/tests/scope_leaks.rs::aliases_follow_known_from` |
| 6 | `repo/facts.rs`; `scope_leaks.rs::facts_gate_on_revealed_clock_not_true_clock` |
| 13 | `byron-core/tests/scope_properties.rs::a_500_chapter_series_filters_before_lexical_and_entity_retrieval` (`0b95c51`) |
| 14 | `byron-formats/tests/roundtrip.rs::author_roundtrip_preserves_ids_and_content`, `private_archive.rs` |
| 38 | `checker.rs::thread_rules` and its tests; `src-tauri/tests/ipc_threads.rs` |
| 42 | `checker.rs::contradictions` and `contradiction_fires_on_overlapping_windows_conflicting_objects` |
| 50 | `byron-formats/tests/kit_clip.rs`, `privacy.rs::translator_cards_rebuild_examples_from_scoped_chunks_only` |
| 55 | `byron-studio/tests/translator_returns.rs`, `docs/translator-returns.md` |
| 92 | Its own final comment: acceptance complete at `58b4bee` |
| 93 | Fixes `232fc8f` and `748dd25` |
| 97 | Audit report on the issue; the gaps became #98 to #101 |
| 101 | `byron-formats/tests/scoped_import_guard.rs`; `cli_smoke.rs::canon_sync_refuses_scoped_kit_without_truncating_author_scene` |
| 102 | `scope_properties.rs::arbitrary_explicit_plants_do_not_unlock_other_future_data` (`0b95c51`) |

Why the 14 "unsure" issues are unsure: the "Done when" asks for something
stricter than what shipped. #7 says the type system prevents a positioned
bunny, and main checks at runtime. #11 says no query bypasses scope, and
several by-ID helpers are unscoped. #19 and #72 say "in CI", and CI has
never been green. #36 and #16 name a property suite and timings that were
not measured. #26, #29, #61, #67 and #68 are React behaviour that differs in
detail from the issue text. #10, #49 and #51 lack one named test or check.

This branch changes two issues:

- **#53** (kit diff with affected-chunk mapping): the mapping is implemented
  here, `byron_formats::kit::affected_chunks`.
- **#57** (reconcile vendored crates): the decision is recorded in TDD §2.
  Nothing was ever vendored on main, the two sides share no code, and no
  shared crate will be extracted.

Places where the issue text and the delivered design differ, for whoever
rewrites the issues: #2 and #57 (vendoring never happened); #23 (explicit
Save, not autosave; the debounce only feeds the crash journal); #34 (one
HTML and one DOCX file for the whole manuscript, not one per chapter); #52
(`register.yaml` comes from each alias's register label, not from
relationship facts); #60 (one OpenAI-compatible adapter, no Anthropic or
llama.cpp adapter); #4 and #59 (decided in code comments only, TDD §11 still
lists them as open).

### CI

CI has never passed on main. The only run for `58b4bee` (run
`40894044140`, 2026-10-29) fails both jobs at "Authenticate private
shared-stack dependency", and the repository has no secrets. It needs
`BYRON_SHARED_STACK_DEPLOY_KEY` or `BYRON_SHARED_STACK_READ_TOKEN`, which is
a settings change and so is with the coordinator and Jetha. CI also runs
only on a self-hosted Linux runner; nothing checks Windows.

### Gates on Windows

Machine: Windows 11, rustc 1.98.1, cargo 1.98.1, Node 24.15.0, npm 11.12.1.

**Pristine `origin/main` `58b4bee`:**

| Gate | Result |
|---|---|
| `npm ci` | OK (the private jethaForge dependency resolved with the machine's git credentials) |
| `npm run build` | OK |
| `npm run lint` | OK |
| `npm run typecheck` | OK |
| `npm test` | 433 of 435 passed. Two tests in `src/App.test.tsx` ("forks the open project to a fix_it series", "asks before forking while the editor holds unsaved prose") hit the 5 s timeout. A cargo build was using every core at the time; see the rerun below. |
| `cargo fmt --all -- --check` | OK |
| `cargo test --workspace --locked` | **Does not build.** `src-tauri`: `icons/icon.ico not found; required for generating a Windows Resource file during tauri-build`. |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | **Does not build.** `crates/byron-formats/tests/markdown.rs:340`: `cannot find unix in os` (also `tests/malformed.rs:205`). |

Those two errors were only the first. Getting to a full run on Windows took
nine fixes, all on this branch (approved by the coordinator). One of them
is a real defect in the product; the rest are build and test portability.

| # | What failed on Windows | Fix |
|---|---|---|
| 1 | `src-tauri` build: no `icons/icon.ico` | Added, generated from the existing `icon.png` with `tauri icon`. |
| 2 | Two `byron-formats` tests create symlinks through `std::os::unix` | `#[cfg(unix)]`. The code under test is platform-independent. |
| 3 | `markdown_import_rejects_oversized_files_before_reading`: `set_len` on a file opened with `append(true)` is refused | Opens with `write(true)`. |
| 4 | `byron-git` test binaries do not link: `LNK2019 __imp_GetNamedSecurityInfoW`, `__imp_RegCloseKey` | Vendored libgit2 needs `advapi32` and `libgit2-sys` 0.17 does not ask for it; `byron-git` declares the link on Windows. |
| 5 | **Product defect.** `extract_returns_validated_regular_files_under_prefix`: a checkpoint of `"…\r\n…"` came back as `"…\n…"`. libgit2 honoured the user's global `core.autocrlf=true` (the Git for Windows default), so checkpoints rewrote the author's line endings and a restore was not byte-exact. | `byron-git` now sets `core.autocrlf=false` in the project repository's own config and writes `* -text` to `.git/info/attributes` whenever it opens or creates the repository. Files already committed with converted endings stay as they are until they next change. |
| 6 | `src-tauri/tests/keychain_persistence.rs` pins `keyring::default::SsCredential`, a Linux-only type | The suite is `#![cfg(target_os = "linux")]`; it is about the Secret Service backend. |
| 7 | Every `src-tauri` integration test exits with `STATUS_ENTRYPOINT_NOT_FOUND` | Test executables had no Common Controls v6 manifest. `build.rs` embeds `windows-test-manifest.xml` into them at link time. |
| 8 | Every IPC test: `create_series not allowed. Plugin not found` | The tests sent requests from `tauri://localhost`; on Windows the app origin is `http://tauri.localhost`, and anything else is treated as remote. The tests use the platform's origin. |
| 9 | `command_wrappers_are_registered_and_reachable_through_the_tauri_harness`: "The project changed since this request was prepared" | The test echoed the path it asked to create, not the canonical path in the snapshot (`\\?\C:\…` on Windows). It reads the path from the snapshot, as the app does. |

Not fixed, and not Windows-specific: CI (above).

**Branch `integration/kit-reader`:** see "Gate runs on this branch" at the
end of this file for the run against the current tip.

## Step 4: Byron and Housecat integration

### Agreed interface

Agreed with the `housecat` lane on 2026-11-23, before either side wrote code
against it.

1. **Dependency.** Housecat takes `byron-formats` as a git dependency from
   `https://github.com/jethac/byron`, pinned by rev, and `byron-core` as a
   dev-dependency for test fixtures. Both repos are on `rusqlite` 0.32, so
   `libsqlite3-sys` does not conflict. They must move together.
2. **Layout.** Housecat reads the kit folder as the exporter writes it
   (TDD §5, corrected: the three derived files are at the folder root).
   It never writes into it.
3. **Reader.** `byron_formats::kit::read_kit`. Housecat does not import a
   kit into a canon store and does not chunk prose itself.
4. **Phases.** `[from, until)`, compared as parsed `Position`s, never as
   strings. A boundary is placed at the first segment whose chunk position
   is `>= from`, recorded as human-decided.
5. **Kit diff.** `diff_kits` plus `byron_formats::kit::affected_chunks`.
   Housecat filters the result to segments it has delivered.
6. **Returns.** Format v1 as in `docs/translator-returns.md`, written with
   `byron_formats::returns::write_translator_notes`. Note ids are
   `hc-<uuid>`, stable per note; an edited note gets a new id.
7. **Round trip.** TDD §9.1.

Byron stays the only writer of `.byron` data. Housecat has no scope logic
and no notebook code path: `read_kit` refuses anything that is not a scoped
kit.

### What this branch adds

| Piece | Where |
|---|---|
| Store-free kit reader: typed rows, phases with cards (parsed and verbatim), scenes with chunk ids, positions and bodies | `crates/byron-formats/src/kit.rs` |
| Kit diff to affected chunks | `kit::affected_chunks` |
| Translator returns v1 types, limits, validator, fingerprint, writer; `byron-studio` re-exports them under the old names | `crates/byron-formats/src/returns.rs` |
| Deterministic cross-repo fixture series and kit pair | `crates/byron-formats/src/fixture.rs` |
| Explicit chunk-id hash, public `chunk_id_for` and `chunk_scene_text` | `crates/byron-core/src/chunker.rs` |
| Tests | `byron-core/tests/chunk_id_golden.rs`, `byron-formats/tests/kit_reader.rs`, one new test in `byron-studio/tests/translator_returns.rs` |
| Docs | TDD §2 (reconciliation), §5 (layout), §5.2 (reading a kit), §9.1 (round trip); `docs/translator-returns.md` (producing a return file) |

### Chunk ids

Chunk ids are not stored in a kit; a reader derives them. They were
computed with `std::hash::DefaultHasher`, whose algorithm std does not
specify, and Housecat will persist them. On the coordinator's ruling the
chunker now uses its own SipHash-1-3 (zero key) over

```
scene_id UTF-8 || 0xFF || chunk index as u64 little-endian || body UTF-8 || 0xFF
```

No id changed, so existing projects need no migration:

- Four golden vectors were recorded from the `DefaultHasher` implementation
  before the switch and still pass (`chunk_ids_match_the_pinned_vectors`).
- A separate Python SipHash-1-3 over the byte string above produced the
  same four values.
- `explicit_hash_matches_the_default_hasher_it_replaced` compares the new
  hash with `DefaultHasher` over 4,800 generated inputs (every tail length,
  CJK, emoji). It passed on rustc 1.98.1. It is `#[ignore]`d, because it
  depends on std's current behaviour; run it with `--include-ignored`.

### Housecat's half (reported by the housecat lane, 2026-11-23)

Housecat pinned rev `2c078d2` and reports that its side of TDD §9.1 passes:
nine tests in `crates/housecat-core/tests/byron_round_trip.rs` on its
branch `byron/kit-integration`, covering steps 2 to 6. It needed no API
change. This is the housecat lane's report; those tests were not run from
this repo.

- Housecat's TBX parser used to drop any `termEntry` with a single
  `langSet`, so Byron's glossary imported as nothing. Housecat fixed its
  parser. Byron's `glossary.tbx` is source-language only by design: one
  `langSet` per entry.
- Housecat puts the kit's scope in `source.scope` as the serialised scope
  object. Byron stores `source` verbatim and never reads it.
- The fixture in `byron_formats::fixture` is frozen from rev `2c078d2`.
  Housecat commits a returns file produced from it, and both repos test
  against that file, so a change to the fixture has to be agreed first.

Checked from this repo: `crates/byron-studio/tests/housecat_returns.rs`
imports the returns file Housecat wrote from the fixture kit (a byte copy
of its committed artifact at Housecat commit `a4b6316`). All three notes
import as `verified`, which also confirms that the chunk id Housecat stored
is the author store's. After the fixture's revision the rank note is
`edited`, the untouched fact stays `verified`, and the note on the
rewritten scene's chunk is `missing`. Run on Windows on 2026-11-23:
1 passed.

Not built on the Housecat side: importing a newer kit over an older one
(carrying translations across by chunk id; only the diff report exists),
and any UI for kit records and notes (CLI only,
`housecat-headless byron ...`).

### Still open in step 4

- The cross-repo run in CI. The scenario exists
  (`crates/byron-cli/tests/cross_app_mcp.rs`) and passes on Windows. The
  Housecat lane will host the CI run, pinning a Byron commit.

## Step 2: port to the Slint shell

In progress on branch `slint/port` (stacked on `integration/kit-reader`).
The checklist is `docs/slint-port.md`; the tracking issue is #104.

SPIKE-VERDICT from the jethaForge lane, 2026-11-23: go, with caveats. Pin
jethaForge `b5d03a5` (branch `slint/text-tools`, jethaForge PR 66, not
merged) and the `jethac/slint` fork at `f40541c`.

### Done

| What | Evidence |
|---|---|
| The five Tauri command modules moved into a shell-free crate, `crates/byron-app`. The code is moved, not rewritten; `src-tauri` keeps its 50 commands as generated one-line adapters. | After the move, on Windows: `cargo test --workspace --locked` 402 passed, 0 failed, 1 ignored; the 66 `src-tauri` integration tests run unchanged against `byron-app`; clippy clean. |
| `byron_app::workspace`: the snapshot and the Desk editor state machine in Rust (save and retry, unsaved-work guards, discard-and-switch, draft journal, recovery offers). | `cargo test -p byron-app --test workspace --locked`: 36 passed. They carry 105 of the frontend tests, each named in a doc comment. |
| Translator returns: import, review against current canon, resolve or reject; a panel on Ctrl+5. | One of those 36 tests, which plays both sides with the shared reader and writer; self-test step 20. |
| Pinned to jethaForge main `57d2af0` and `jethac/slint` `cf25089`: an edit reshapes only its paragraph (jethaForge measured 12,000 words at about 9 ms per key, from 51), and restoring a draft is one undoable edit. | Self-test passes on it. Byron has no long-scene typing measurement of its own yet. |
| Canon (entities, cited facts, edit in place), the fix-it fork and the divergence review, in the model and as a panel on Ctrl+4. Kit bounds by scene or chapter with a preview. | Five of those 35 tests; self-test steps 14 and 17 to 19. |
| Real Japanese IME on the Desk, through the jethaForge harness. | 17 of 17 checks, 2026-11-23; `app/checks/README.md`. |
| Kits and publishing: scoped export, kit diff, Markdown / HTML / DOCX, import; a panel on Ctrl+3. File operations save unsaved prose first, as the React guard did. | Six of those 30 tests; self-test steps 14 to 16. |
| Checkpoints: history, record, pending changes, restore as a copy, in the model and as a panel (Ctrl+2). | Four of those 25 tests; self-test steps 11 to 13. |
| Found while porting: the pending-changes patch had no `+`/`-` markers, so added and removed lines looked the same. `byron-git` puts them back. | `checkpoints_record_saved_state_and_list_newest_first` asserts both. |
| `app/`: the Slint application (own Cargo workspace). Launcher (create, open), scene list, add scene, `ProseEditor`, save by button and Ctrl+S, the three notices, close guard. | `cargo build --manifest-path app/Cargo.toml` and `cargo clippy` clean on Windows. `byron-studio.exe --selftest <dir>`: 20 of 20 steps pass, driving the real window with real key events. Pinned to jethaForge main `f32c66f` since PR 66 merged. |

The self-test's ten steps: launcher shown; create a fix-it project; a scene
at chapter 0 refused; two scenes listed in reading order; typing (including
CJK) through key events reaches the model and marks the scene dirty; the
draft reaches the journal after the debounce; switching scenes with unsaved
work asks, and Keep editing keeps the draft; Ctrl+S saves through the
shell's shortcut and clears the journal entry; whitespace, CJK and an emoji
survive save, close and reopen exactly; Discard and switch lands on the
target's saved text and leaves the abandoned scene's saved text alone.

### Not done

- **279 of the 435 frontend tests are not ported** (105 ported; 51 do not
  apply, because calls are synchronous now; the table and the reasons are
  in `docs/slint-port.md`).
- **Panels not built**: Ledger, Map, Queue, Providers, markers, plan
  context, docking; and in Canon, aliases, entity editing
  and the Reader-position preview. Their services are in `byron-app`.
- **One editor per scene, not per scene section.** The coordinator asked
  for one `ProseEditor` per scene section, because typing slows past about
  2,000 words in one editor (9 ms per key at 2,000 words, 95 at 12,000).
  The Desk has one editor for the whole scene today, so long scenes will
  lag. Sectioning changes how selection, markers and save map onto the
  text, and is on the #104 list. Marks are not drawn yet, so there is no
  re-marking to debounce.
- **The #92 author workflow runs as an automated test on Windows only.**
  All of its steps are in the self-test and pass on a Windows debug
  build. It has not run on Linux, on a release build, or in CI.
- **Linux: built and self-tested locally, not yet on CI.** `app/` builds
  on Ubuntu under WSL and the self-test passes there under a virtual
  display (18 of 18 journeys, 26 of 26 steps, 2026-11-23). The CI job
  `app` does the same on the runner; it has not run there yet, and the
  runner may lack packages (it checks for them first).
- `TDD.md` §1.0 still describes the Tauri and React stack.

### Shell gaps to raise with jethaForge

None blocking so far. Found while building: `Label` has no wrapping (use
`Paragraph`), and there is no subtle danger colour in the palette for a
warning banner (the notices use a coloured edge instead). The gaps the
spike already listed (undo history cleared when text is set from code, no
click on a mark, no spell check or find) are in `docs/slint-port.md` with
Byron's plan for each.

## Latest gate run (2026-11-24, Windows 11)

On the branch `ledger/threads`, before it merged.

| Gate | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check`, and the same in `app/` | clean |
| Rust tests | `cargo test --workspace --locked` | 460 passed, 0 failed, 2 ignored |
| Cross-app | `cargo test -p byron-cli --test cross_app_mcp --locked -- --ignored` with `HOUSECAT_HEADLESS` set | 1 passed |
| Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| App clippy | `cargo clippy --locked -- -D warnings` in `app/` | clean |
| Self-test | `byron-studio.exe --selftest <dir>` with `BYRON_CLI` set | 25 of 25 journeys, 35 of 35 steps |
| Screen reader | `Test-Nvda.ps1` with `app/checks/byron-nvda.psd1` | 26 passed, 0 failed, 1 known gap; on the `86fa16e` pin afterwards, 27 passed, 0 failed |
| Japanese IME | `Test-Ime.ps1` on the Desk | 21 passed, 1 failed on `085e26f`; on the `86fa16e` pin afterwards, 23 passed, 0 failed |

Not run in this pass: the frontend gates (no frontend file changed), any
Linux build, a release build.

## Gate runs on the first branch (2026-11-23)


Run on Windows 11 on 2026-11-23 against the working tree that became the
branch's first four commits, with
`CARGO_TARGET_DIR=D:/build-cache/byron-target`.

| Gate | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | OK (exit 0) |
| Rust tests | `cargo test --workspace --locked --no-fail-fast` | exit 0; 401 passed, 0 failed, 1 ignored |
| Ignored test | `cargo test -p byron-core --test chunk_id_golden --locked -- --include-ignored` | 3 passed, 0 failed |
| Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` | OK (exit 0) |
| Frontend lint | `npm run lint` | OK (run on `58b4bee`; the branch changes no frontend file) |
| Frontend types | `npm run typecheck` | OK (same) |
| Frontend tests | `npm test` | 41 files, 435 of 435 passed, with the machine otherwise idle. The two timeouts in the first run were load. |
| Frontend build | `npm run build` | OK (run on `58b4bee`) |

The count agrees with the delivery's 398 on Linux (#92). This branch adds
8 tests that run (2 chunk-id tests, 5 in `kit_reader.rs`, 1 in
`byron-studio`) and 1 that is ignored. On Windows 5 tests are compiled out
(2 symlink tests and the 3 tests of the Linux keychain suite).
398 + 8 - 5 = 401. The Linux number itself was not re-measured here.

Not run: the synthetic author workflow on a real build. It is a gate for
the Slint port (step 2), which has not started, and the Tauri build it was
last run on is being retired.

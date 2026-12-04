# Track: B-50 Multi-Writer Studio Canon Sharing, Kit Redaction (#59), Anthropic Provider (#60), and Drag-to-Detach (B-49)

- **Slug:** `b50-studio-collab-and-polish`
- **Program Lane:** `tooling`
- **Distribution Targets:** `github`
- **Locked:** `2026-12-04`
- **Journeys & Issues:** `B-50` (`#88`), `B-42` (`#59`), `#60`, `B-49`

## Goal & Feel

Close the final remaining journey (`B-50` — bringing Byron to **50/50 journeys**) and the last open code/decision issues (`#88`, `#59`, `#60`, plus `B-49` drag-to-detach):
1. **B-50 / #88 Multi-Writer Studio Canon Sharing:** One `.byron` database per writer with deterministic `byron-studio-bundle-v1` export, inspect, and conflict-safe merge of shared canon, plan, voice phases, and threads — while keeping every writer's `Notebook` and `Author`-only marker notes strictly local and never exported.
2. **#59 (B-42) Kit Redaction Defaults:** Formalize the `TDD.md` §3.4 & §11 decision (`NoteVisibility::Author` by default, explicit one-click promote to `Translator` visibility) and expose a one-click `Promote to translator` / `Author only` toggle on Desk markers.
3. **#60 Native Anthropic Messages API Provider & `context_window`:** Add `ProviderKind::Anthropic` and `AnthropicProvider` (`/v1/messages`, `x-api-key`, `anthropic-version: 2023-06-01`, system prompt separation, `context_window: Option<u32>`) with loopback conformance tests.
4. **B-49 Drag-to-Detach Story Lines:** Add a pointer drag-to-detach handle on the Story Lines header bar (`app/ui/storylines.slint`) that invokes the existing `MapWindow` detach path when dragged past a threshold, keeping all existing keyboard shortcuts and `MapWindow` docking intact.

## Non-Goals / Guardrails

- **Zero SQLite schema/DDL changes** (keep `SCHEMA_VERSION = 2` and all migration tests intact).
- **Zero new external Cargo dependencies** (`--locked` must continue to pass cleanly on both root workspace and `app/`).
- **Hard privacy invariant (B-50):** A studio bundle MUST NEVER contain `Notebook` notes, `Author`-only marker notes, or provider API keys. Prove this with a dedicated leak test (`studio_bundle_never_leaks_private_notebook_or_author_notes`).
- **One action registry & scope safety:** Every new `studio_bundle_*` action lives in `crates/byron-app`'s single action registry (automatically exposed in `Ctrl+K`, `byron do`, and `byron mcp`), is strictly **Author-only**, supports `dry_run` + idempotency (`changed: false` on re-import), and returns `{ error, next }` refusals. Keep `crates/byron-app/tests/actions.rs` and `scope_properties_mcp.rs` green!
- **No React / Tauri references** (deleted in PR #130).

## Architecture & Exact Requirements

### 1. B-50 / #88 Multi-Writer Studio Canon Bundles (`crates/byron-formats/src/studio.rs`, `crates/byron-app/src/actions_studio.rs`)
- Record decision `#88` in `TDD.md` §11 q6: **One `.byron` database per writer + deterministic shared-canon studio bundles (`byron-studio-bundle-v1`), keeping every writer's Notebook and Author-only notes strictly local.**
- `crates/byron-formats/src/studio.rs`:
  - `STUDIO_BUNDLE_FORMAT = "byron-studio-bundle-v1"`.
  - Deterministic canonical JSON serialization with `writer_id: String`, `exported_at` (optional/deterministic in tests), `content_sha256: String` (verified on inspect & import; tampered bundles refused), and sorted arrays of shared records: `entities`, `aliases`, `facts` (non-notebook), `voice_phases`, `plan_nodes`, `threads` (with `notes` redacted/empty so writer-private thread notebook scratch never leaks, or only shared title/status/positions/load_bearing/max_gap/entities), and `markers` (ONLY markers with `note_visibility != Author`, or with `note` stripped to `None` if `Author`). **`notebook_notes` table is NEVER queried or serialized.**
  - `export_studio_bundle(store, out_path, writer_id, dry_run) -> StudioExportReport`
  - `inspect_studio_bundle(bundle_path) -> StudioInspectReport` (validates format, SHA-256 checksum, counts, writer_id; refuses corrupt/tampered files).
  - `import_studio_bundle(store, bundle_path, conflict_policy: ConflictPolicy, dry_run) -> StudioImportReport`
    - `ConflictPolicy`: `FlagReview` (default — preserves local conflicting fact/entity/node/thread and records a conflict summary in report + inserts a `Proposed` fact / conflict item where applicable so the Unified Queue surfaces it), `KeepLocal`, `TakeIncoming`.
    - Idempotent: re-importing the same bundle produces `changed: false` and 0 writes.
- Register `studio_bundle_export`, `studio_bundle_inspect`, `studio_bundle_import` in `crates/byron-app/src/actions.rs` (Author-only, journey `"B-50"`), and add tests in `crates/byron-app/tests/actions.rs` + `scope_properties_mcp.rs`.
- Expose **Studio Sync** in `app/ui/kits.slint` (Kits & Interchange view) with `PathField`, writer label, `Export studio bundle`, `Inspect bundle`, and `Merge studio bundle` buttons wired via `Workspace::run_action`.
- Add a **`B-50`** step in `app/src/selftest.rs`: Writer A creates a shared fact + plan node + a private Notebook note, exports a studio bundle, verifies the private notebook note is absent from the bundle JSON, and imports the bundle into Writer B's series verifying the shared fact and plan node arrive while Writer B's own notebook stays intact!

### 2. #59 (B-42) Kit Redaction Defaults (`TDD.md`, `crates/byron-app/src/actions_markers.rs`, `app/ui/desk.slint`)
- Record decision `#59` in `TDD.md` §3.4 & §11 q5: **Marker notes default to `Author`-only (`NoteVisibility::Author`), with explicit one-click promote to `Translator` visibility.**
- Verify `marker_add` defaults to `NoteVisibility::Author` when `note_visibility` is omitted (never `Translator`), add a one-click `Promote to translator` / `Make author-only` toggle button on the Desk marker bar (`app/ui/desk.slint` calling `marker_edit`), and add a regression test proving default marker notes stay out of translator kits until promoted.

### 3. #60 Native Anthropic Messages API Provider (`crates/byron-providers/`)
- Add `ProviderKind::Anthropic` to `crates/byron-providers/src/roles.rs` and optional `context_window: Option<u32>` on `ProviderConfig` (`#[serde(default, skip_serializing_if = "Option::is_none")]`).
- Implement `AnthropicProvider` in `crates/byron-providers/src/anthropic.rs` (re-exported from `lib.rs`):
  - Default base URL `https://api.anthropic.com` (overridable for loopback tests / proxies), POST `<base>/v1/messages` with headers `x-api-key`, `anthropic-version: 2023-06-01`, `content-type: application/json`, separating `system` messages from `messages` array, parsing `content[].text` blocks, and mapping HTTP 401/403/429 cleanly.
  - Wire `ProviderKind::Anthropic` into `byron-app`'s provider builder (`crates/byron-app/src/provider.rs`) and add loopback conformance tests verifying request headers, system/user split, response parsing, and error mapping.

### 4. B-49 Drag-to-Detach on Story Lines (`app/ui/storylines.slint`, `app/src/main.rs`)
- Add a clean pointer drag affordance on the Story Lines top bar (`Drag to pop out` / grab handle) in `app/ui/storylines.slint` using Slint `TouchArea` (`pointer-event` / `moved`): when dragged > 48px from pointer-down, invoke the existing `detach-story-lines` callback to open `MapWindow` on the other screen. Preserve the existing button, shortcut, and `B-49` selftest step 60.

## Acceptance Proof
- [ ] `cargo fmt --all -- --check` and `cargo fmt --manifest-path app/Cargo.toml -- --check` pass
- [ ] `cargo test --workspace --locked` passes (all existing tests + B-50 studio bundle leak/merge/idempotency tests, #59 marker default redaction test, #60 Anthropic wire conformance tests, and updated `scope_properties_mcp.rs`)
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` passes
- [ ] `cargo clippy --manifest-path app/Cargo.toml --locked -- -D warnings` passes
- [ ] `cargo build --manifest-path app/Cargo.toml --locked` succeeds
- [ ] `xvfb-run -a` `byron-studio --selftest <tmp-dir>` (with `BYRON_CLI` set to built `byron`) passes 100% including the new B-50 step (delete temp dir before commit)

# Execution Plan — B-50 Studio Canon Sharing, Kit Redaction (#59), Anthropic Provider (#60), and Drag-to-Detach (B-49)

## Steps

- [ ] **Step 1** (`lane: code`, `mode: amazon-ergo`): Implement `crates/byron-formats/src/studio.rs` (`byron-studio-bundle-v1` export/inspect/merge + privacy leak & conflict tests), `crates/byron-providers/src/anthropic.rs` (`AnthropicProvider` + `ProviderKind::Anthropic` + `context_window` + loopback conformance tests), record decisions `#59` & `#88` in `TDD.md`, and register `studio_bundle_export`/`inspect`/`import` + wire `AnthropicProvider` + `#59` default test in `crates/byron-app/`.
  - **Allowed files:** `TDD.md`, `crates/byron-formats/src/lib.rs`, `crates/byron-formats/src/studio.rs`, `crates/byron-formats/tests/**`, `crates/byron-providers/src/**`, `crates/byron-providers/tests/**`, `crates/byron-app/src/**`, `crates/byron-app/tests/**`, `crates/byron-cli/tests/**`
  - **Checks:**
    - `cargo fmt --all -- --check`
    - `cargo test --workspace --locked`
    - `cargo clippy --workspace --all-targets --locked -- -D warnings`

- [ ] **Step 2** (`lane: code`, `mode: amazon-ergo`): Wire Studio Sync UI in `app/ui/kits.slint`, one-click marker visibility promote toggle (`#59`) in `app/ui/desk.slint`, Story Lines pointer drag-to-detach (`B-49`) in `app/ui/storylines.slint`, handlers in `app/src/main.rs`, and the `B-50` selftest step in `app/src/selftest.rs`.
  - **Allowed files:** `app/ui/kits.slint`, `app/ui/desk.slint`, `app/ui/storylines.slint`, `app/ui/app.slint`, `app/ui/types.slint`, `app/src/main.rs`, `app/src/selftest.rs`, `docs/goal-status.md`
  - **Checks:**
    - `cargo fmt --manifest-path app/Cargo.toml -- --check`
    - `cargo clippy --manifest-path app/Cargo.toml --locked -- -D warnings`
    - `cargo build --manifest-path app/Cargo.toml --locked`
    - `xvfb-run -a` selftest run of `byron-studio --selftest <tmp-dir>` with `BYRON_CLI` set to built `byron` (keep temp dir under `./target/selftest-b50` and delete before commit)

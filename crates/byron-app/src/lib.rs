//! byron-app: Byron's application services, with no UI shell in them.
//!
//! Everything a desktop shell needs to drive Byron lives here as plain
//! functions over plain state: the single open project ([`session`]), the
//! provider service ([`provider`]), the unsaved-draft journal and
//! checkpoint restore ([`recovery`]), translator returns
//! ([`translator_returns`]) and fix-it divergences ([`divergences`]).
//! [`workspace`] is the UI state on top of them: the snapshot and the Desk's
//! editor state machine, which a shell binds its widgets to.
//!
//! A shell is an adapter. It owns one [`session::StudioState`], one
//! [`provider::ProviderState`] and one [`recovery::DraftJournalState`], and
//! calls these functions with references to them. The Tauri crate wraps
//! each function in a `#[tauri::command]`; a native shell calls them
//! directly. Errors are the user-facing strings the shells show verbatim.

pub mod divergences;
pub mod provider;
pub mod recovery;
pub mod runtime;
pub mod session;
pub mod translator_returns;
pub mod workspace;

//! byron-app: Byron's application services, with no UI shell in them.
//!
//! Everything a desktop shell needs to drive Byron lives here as plain
//! functions over plain state: the single open project ([`session`]), the
//! provider service ([`provider`]), the unsaved-draft journal and
//! checkpoint restore ([`recovery`]), translator returns
//! ([`translator_returns`]) and fix-it divergences ([`divergences`]).
//! [`actions`] is the registry of everything Byron can be asked to do; the
//! palette, the command line and the MCP server ([`mcp`]) are generated
//! from it.
//!
//! [`workspace`] is the UI state on top of them: the snapshot and the Desk's
//! editor state machine, which a shell binds its widgets to.
//!
//! A shell is an adapter. It owns one [`session::StudioState`], one
//! [`provider::ProviderState`] and one [`recovery::DraftJournalState`], and
//! calls these functions with references to them. The Tauri crate wraps
//! each function in a `#[tauri::command]`; a native shell calls them
//! directly. Errors are the user-facing strings the shells show verbatim.

pub mod actions;
mod actions_checks;
mod actions_here;
mod actions_lines;
mod actions_markers;
mod actions_notebook;
mod actions_phases;
mod actions_plan;
mod actions_project;
mod actions_threads;
pub mod divergences;
pub mod mcp;
pub mod prefs;
pub mod provider;
pub mod recovery;
pub mod runtime;
pub mod session;
pub mod settings;
pub mod translator_returns;
pub mod workspace;

//! Repositories: every public query takes a [`Scope`] and compiles it as the
//! first WHERE clause. There is deliberately no unscoped read path — the
//! leak property tests rely on this being the only way data leaves the store.
//!
//! Column-level gating: `notes`, `summary`, and marker `note` are selected
//! as empty strings (or stripped) under non-Author scopes, so notebook fields
//! have no code path out of the store.

pub mod entities;
pub mod facts;
pub mod markers;
pub mod phases;
pub mod plans;
pub mod queue;
pub mod scenes;
pub mod threads;

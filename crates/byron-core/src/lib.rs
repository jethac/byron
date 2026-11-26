//! byron-core: the canon store for the Byron fiction studio.
//!
//! One SQLite database per series (WAL mode). All reads go through
//! repositories that take a [`Scope`] — the scope compiles to a SQL WHERE
//! fragment applied before any search, so there is no unscoped read path.
//! Notebook fields (`notes`, `summary`) are never selected for non-Author
//! scopes.

pub mod checker;
pub mod chunker;
pub mod error;
pub mod ids;
pub mod invariant;
pub mod model;
pub mod position;
pub mod register;
pub mod repo;
pub mod retrieve;
pub mod reveal;
pub mod schema;
pub mod scope;
pub mod stale;
pub mod store;
pub mod testkit;

pub use error::{Error, Result};
pub use ids::*;
pub use model::*;
pub use position::{Position, StoryTime};
pub use retrieve::{
    fuse_rrf, hybrid_retrieve, semantic_leg, ContextPack, HybridOpts, RankedChunk, RetrieveOpts,
};
pub use scope::{Redaction, Scope, ScopedTable};
pub use store::Store;

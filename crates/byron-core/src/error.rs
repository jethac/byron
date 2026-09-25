use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid position string: {0}")]
    BadPosition(String),
    #[error("store error: {0}")]
    Store(#[from] rusqlite::Error),
    #[error("migration error at version {from} -> {to}: {msg}")]
    Migration { from: i64, to: i64, msg: String },
    #[error("invariant violated: {0}")]
    Invariant(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("serialization: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("yaml: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

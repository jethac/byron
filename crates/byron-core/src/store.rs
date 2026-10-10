use crate::error::{Error, Result};
use crate::schema::{MIGRATIONS, SCHEMA_VERSION};
use rusqlite::Connection;
use std::path::Path;

/// One SQLite database per series, WAL mode (TDD §8).
pub struct Store {
    pub(crate) conn: Connection,
}

struct AtomicGuard<'a> {
    connection: &'a Connection,
    name: String,
    active: bool,
}

impl Drop for AtomicGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self
                .connection
                .execute_batch(&format!("ROLLBACK TO {}; RELEASE {}", self.name, self.name));
        }
    }
}

impl Store {
    /// Commit related changes together; any error rolls the whole operation back.
    pub fn atomic<T>(&self, operation: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        let name = format!("byron_{}", ulid::Ulid::new());
        self.conn.execute_batch(&format!("SAVEPOINT {name}"))?;
        let mut transaction = AtomicGuard {
            connection: &self.conn,
            name,
            active: true,
        };
        let result = operation(self)?;
        self.conn
            .execute_batch(&format!("RELEASE {}", transaction.name))?;
        transaction.active = false;
        Ok(result)
    }

    /// Copy a consistent SQLite snapshot, including committed WAL pages.
    pub fn backup_to(&self, path: impl AsRef<Path>) -> Result<()> {
        self.conn.backup(rusqlite::DatabaseName::Main, path, None)?;
        Ok(())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.init()?;
        Ok(store)
    }

    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init()?;
        Ok(store)
    }

    fn init(&self) -> Result<()> {
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        self.migrate()?;
        #[cfg(debug_assertions)]
        crate::invariant::check_invariants(self)?;
        Ok(())
    }

    fn schema_version(&self) -> Result<i64> {
        let has_meta: bool = self.conn.query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type='table' AND name='meta'",
            [],
            |r| r.get(0),
        )?;
        if !has_meta {
            return Ok(0);
        }
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(None);
        Ok(v.and_then(|s| s.parse().ok()).unwrap_or(0))
    }

    fn migrate(&self) -> Result<()> {
        let mut from = self.schema_version()?;
        for (to, sql) in MIGRATIONS {
            if from < *to {
                self.conn.execute_batch(sql).map_err(|e| Error::Migration {
                    from,
                    to: *to,
                    msg: e.to_string(),
                })?;
                self.conn.execute(
                    "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?1)",
                    [to.to_string()],
                )?;
                from = *to;
            }
        }
        debug_assert_eq!(self.schema_version()?, SCHEMA_VERSION);
        Ok(())
    }
}

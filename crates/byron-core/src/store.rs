use crate::error::{Error, Result};
use crate::schema::{MIGRATIONS, SCHEMA_VERSION};
use rusqlite::{Connection, OpenFlags};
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

    /// Open an existing canon database strictly for reading (issue #95
    /// source comparison). No init, no journal-mode write, no migrations:
    /// suitable for inspecting a source project that must never be mutated.
    /// The database must exist and already carry the supported schema
    /// version; committed WAL pages of an actively edited source stay
    /// visible because the connection is a plain read-only one (never
    /// `immutable`).
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let conn =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| {
                Error::Other(format!(
                    "Source project database {} cannot be opened read-only: {e}",
                    path.display()
                ))
            })?;
        let store = Self { conn };
        store.validate_read_only_schema()?;
        Ok(store)
    }

    fn validate_read_only_schema(&self) -> Result<()> {
        let has_meta: bool = self.conn.query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type='table' AND name='meta'",
            [],
            |r| r.get(0),
        )?;
        if !has_meta {
            return Err(Error::Other(
                "not a Byron canon database: the meta table is missing".into(),
            ));
        }
        let version = self.schema_version()?;
        if !(1..=SCHEMA_VERSION).contains(&version) {
            return Err(Error::Other(format!(
                "canon database schema version {version} cannot be read by this build's \
                 read-only open (supported: 1..={SCHEMA_VERSION}); open the project once in \
                 Byron to upgrade it"
            )));
        }
        Ok(())
    }

    fn init(&self) -> Result<()> {
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        self.migrate()?;
        #[cfg(debug_assertions)]
        crate::invariant::check_invariants(self)?;
        Ok(())
    }

    /// Read a key from the store's `meta` table (Author-side project metadata).
    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let mut st = self.conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = st.query([key])?;
        Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
    }

    /// Write a key in the store's `meta` table (Author-side project metadata).
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    /// Delete a key from the store's `meta` table.
    pub fn delete_meta(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?
            > 0)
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

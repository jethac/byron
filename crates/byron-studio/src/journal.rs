//! Durable journal for unsaved author drafts (#94).
//!
//! Drafts live in app-private data storage, outside every project,
//! interchange and checkpoint folder, so ordinary exports and history can
//! never capture them. Entries are keyed by canonical project path plus the
//! stable scene id, preserve exact text (empty/Unicode/whitespace), and are
//! written atomically.
//!
//! Cleanup is generation-based: every entry carries a monotonic `generation`
//! (never reused, high-water mark kept in a sidecar); `record` is
//! compare-and-swap on the generation it expects; `confirm` and `discard`
//! clear only that exact generation — and every operation holds the journal
//! mutex, so a delayed or out-of-order write can never erase or replace a
//! newer unsaved draft. Text equality alone never clears anything.
//!
//! Stored entries are validated against the requested canonical project path
//! and scene id on every read/list/replace/delete: an FNV key collision or a
//! corrupt entry is refused with an explicit error instead of exposing or
//! overwriting another project's data.
//!
//! When no durable data directory can be resolved the journal refuses to
//! invent a temporary fallback: callers surface the error and keep editing.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Current journal record schema version.
pub const JOURNAL_VERSION: u32 = 1;

/// Upper bound for scene ids used as journal file names.
const MAX_SCENE_ID_LEN: usize = 128;

fn next_generation(current: u64) -> Result<u64> {
    current
        .checked_add(1)
        .context("Draft journal generation exhausted")
}

/// One persisted unsaved draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRecord {
    pub version: u32,
    pub project_path: String,
    pub scene_id: String,
    /// Exact unsaved text: empty, Unicode and whitespace preserved.
    pub draft: String,
    /// The last confirmed saved base seen while this draft was typed.
    pub base_text: String,
    /// Unix seconds when the draft was last journaled.
    pub updated_at: i64,
    /// Monotonic per (project, scene) revision; never reused. CAS token for
    /// confirm/discard/record; 0 in a returned record means "no entry".
    pub generation: u64,
}

/// A pending-draft summary for one project, safe to list in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSummary {
    pub scene_id: String,
    pub updated_at: i64,
    pub draft_bytes: usize,
}

/// Host platform layout used to resolve the durable data root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

fn platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::MacOs
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

/// Resolves the journal root for a platform. Empty or whitespace-only
/// variables count as unset. Missing everything is an explicit error —
/// never a temporary-directory fallback.
pub fn resolve_root(
    platform: Platform,
    xdg_data_home: Option<&str>,
    home: Option<&str>,
    appdata: Option<&str>,
) -> Result<PathBuf> {
    fn usable(value: Option<&str>) -> Option<&str> {
        match value {
            Some(v) if !v.trim().is_empty() => Some(v),
            _ => None,
        }
    }
    let root = match platform {
        Platform::Linux => {
            if let Some(xdg) = usable(xdg_data_home) {
                PathBuf::from(xdg)
            } else if let Some(home) = usable(home) {
                PathBuf::from(home).join(".local").join("share")
            } else {
                bail!(
                    "Durable application data directory unavailable; draft journaling is disabled"
                )
            }
        }
        Platform::MacOs => {
            let home = usable(home).ok_or_else(|| {
                anyhow::anyhow!(
                    "Durable application data directory unavailable; draft journaling is disabled"
                )
            })?;
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
        }
        Platform::Windows => {
            let appdata = usable(appdata).ok_or_else(|| {
                anyhow::anyhow!(
                    "Durable application data directory unavailable; draft journaling is disabled"
                )
            })?;
            PathBuf::from(appdata)
        }
    };
    Ok(root.join("byron").join("drafts"))
}

/// The journal root on this machine, under the OS app-private data dir.
pub fn default_root() -> Result<PathBuf> {
    let xdg = std::env::var("XDG_DATA_HOME").ok();
    let home = std::env::var("HOME").ok();
    let appdata = std::env::var("APPDATA").ok();
    resolve_root(
        platform(),
        xdg.as_deref(),
        home.as_deref(),
        appdata.as_deref(),
    )
}

/// FNV-1a 64-bit over the path text: a stable, dependency-free directory key
/// for canonical project paths (not security-sensitive; collisions across a
/// realistic number of local projects are negligible, and stored identities
/// are validated against the request on every operation).
fn project_key(project_path: &Path) -> String {
    let canonical = fs::canonicalize(project_path).unwrap_or_else(|_| project_path.to_path_buf());
    let text = canonical.to_string_lossy();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Scene ids become journal file names: validate them as a single safe path
/// component at the backend boundary instead of trusting incoming strings.
fn validate_scene_id(scene_id: &str) -> Result<()> {
    let reject = |reason: &str| anyhow::anyhow!("Unsafe scene id {scene_id:?}: {reason}");
    if scene_id.is_empty() || scene_id.trim().is_empty() {
        return Err(reject("empty"));
    }
    if scene_id.trim() != scene_id {
        return Err(reject("leading or trailing whitespace"));
    }
    if scene_id.len() > MAX_SCENE_ID_LEN {
        return Err(reject("too long"));
    }
    if scene_id == "." || scene_id == ".." {
        return Err(reject("path traversal"));
    }
    for ch in scene_id.chars() {
        if matches!(ch, '/' | '\\') {
            return Err(reject("path separator"));
        }
        if ch.is_control() {
            return Err(reject("control character"));
        }
    }
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
}

fn now_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// The draft journal over one storage root.
pub struct DraftJournal {
    root: PathBuf,
    /// Serializes EVERY operation (record/read/confirm/discard/list) in this
    /// process, so writes, clears and CAS checks can never interleave.
    guard: Mutex<()>,
}

impl DraftJournal {
    /// A journal over an explicit root (the resolved app-private dir).
    pub fn open(root: PathBuf) -> Self {
        Self {
            root,
            guard: Mutex::new(()),
        }
    }

    fn project_dir(&self, project_path: &Path) -> PathBuf {
        self.root.join(project_key(project_path))
    }

    /// The storage directory for one project's entries. Test-only accessor
    /// for collision/corruption simulations.
    #[doc(hidden)]
    pub fn test_entry_dir(&self, project_path: &Path) -> PathBuf {
        self.project_dir(project_path)
    }

    fn entry_path(&self, project_path: &Path, scene_id: &str) -> PathBuf {
        self.project_dir(project_path)
            .join(format!("{scene_id}.json"))
    }

    fn high_water_path(&self, project_path: &Path, scene_id: &str) -> PathBuf {
        self.project_dir(project_path)
            .join(format!("{scene_id}.gen"))
    }

    /// The canonical project path text used for stored-identity validation.
    fn canonical_project(project_path: &Path) -> String {
        let canonical =
            fs::canonicalize(project_path).unwrap_or_else(|_| project_path.to_path_buf());
        canonical.to_string_lossy().into_owned()
    }

    fn read_high_water(&self, project_path: &Path, scene_id: &str) -> Result<u64> {
        let path = self.high_water_path(project_path, scene_id);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("Reading draft journal generation {}", path.display())
                })
            }
        };
        text.trim()
            .parse()
            .with_context(|| format!("Invalid draft journal generation {}", path.display()))
    }

    /// Persists the generation high-water mark BEFORE any state change, so a
    /// crash can never cause generation reuse (a delayed confirm or discard
    /// must never match a future entry).
    fn write_high_water(&self, project_path: &Path, scene_id: &str, value: u64) -> Result<()> {
        let path = self.high_water_path(project_path, scene_id);
        let dir = self.project_dir(project_path);
        fs::create_dir_all(&dir)
            .with_context(|| format!("Creating draft journal directory {}", dir.display()))?;
        let temporary = dir.join(format!(".gen-tmp-{}", ulid::Ulid::new()));
        let result = (|| -> Result<()> {
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temporary)?;
            write!(file, "{value}")?;
            file.sync_all()?;
            fs::rename(&temporary, &path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        } else {
            sync_dir(&dir);
        }
        result.with_context(|| format!("Updating draft journal generation for scene {scene_id}"))
    }

    /// Reads one entry file with strict stored-identity validation: the
    /// stored canonical project path and scene id must match the request, so
    /// a hash collision or corrupt file can never be served or modified.
    fn read_entry_validated(
        &self,
        entry: &Path,
        project: &str,
        scene_id: &str,
    ) -> Result<Option<DraftRecord>> {
        let bytes = match fs::read(entry) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(anyhow::Error::from(error)
                    .context(format!("Reading draft journal entry {}", entry.display())))
            }
        };
        let record: DraftRecord = serde_json::from_slice(&bytes)
            .with_context(|| format!("Invalid draft journal entry at {}", entry.display()))?;
        if record.project_path != project || record.scene_id != scene_id {
            bail!(
                "Draft journal entry identity mismatch at {}: stored {:?}/{:?} does not belong to \
                 {:?}/{:?}; refusing to serve or modify it",
                entry.display(),
                record.project_path,
                record.scene_id,
                project,
                scene_id
            );
        }
        Ok(Some(record))
    }

    /// Removes the exact entry file; ignores a concurrently-vanished file.
    fn remove_entry(&self, path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(anyhow::Error::from(error)
                .context(format!("Removing draft journal entry {}", path.display()))),
        }
    }

    /// Journals the newest draft as a compare-and-swap write: the caller
    /// passes the generation it currently sees (0 = no entry known). A stale
    /// or out-of-order write is refused with an explicit conflict error so
    /// it can never overwrite a newer unsaved draft. When the draft equals
    /// the confirmed base there is nothing to recover: the exact current
    /// entry is cleared (generation-guarded), anything newer is untouched.
    /// Returns the stored record (with its new generation), or generation 0
    /// when nothing is journaled.
    pub fn record(
        &self,
        project_path: &Path,
        scene_id: &str,
        draft: &str,
        base_text: &str,
        expected_generation: u64,
    ) -> Result<DraftRecord> {
        let _guard = self
            .guard
            .lock()
            .map_err(|_| anyhow::anyhow!("Draft journal state poisoned"))?;
        validate_scene_id(scene_id)?;
        let project = Self::canonical_project(project_path);
        let dir = self.project_dir(project_path);
        let entry = self.entry_path(project_path, scene_id);
        let stored = self.read_entry_validated(&entry, &project, scene_id)?;
        let stored_generation = stored.as_ref().map(|r| r.generation).unwrap_or(0);
        if expected_generation != stored_generation {
            bail!(
                "Draft journal generation conflict for scene {scene_id}: expected generation \
                 {expected_generation}, current is {stored_generation}; refresh and retry"
            );
        }
        if draft == base_text {
            // Nothing unsaved: the exact current entry (generation-checked
            // above) is cleared; a high-water bump keeps its generation from
            // ever matching a future entry. The bump never rewinds a greater
            // durable mark (crash/failure sequences can leave the mark ahead
            // of the stored entry): max(high_water, stored) + 1.
            if stored.is_some() {
                let high_water = self
                    .read_high_water(project_path, scene_id)?
                    .max(stored_generation);
                self.write_high_water(project_path, scene_id, next_generation(high_water)?)?;
                self.remove_entry(&entry)?;
                sync_dir(&dir);
            }
            return Ok(DraftRecord {
                version: JOURNAL_VERSION,
                project_path: project,
                scene_id: scene_id.to_string(),
                draft: draft.to_string(),
                base_text: base_text.to_string(),
                updated_at: now_unix_seconds(),
                generation: 0,
            });
        }
        // Monotonic assignment: never reuse a generation, even after deletes.
        let high_water = self
            .read_high_water(project_path, scene_id)?
            .max(stored_generation);
        let generation = next_generation(high_water)?;
        let record = DraftRecord {
            version: JOURNAL_VERSION,
            project_path: project,
            scene_id: scene_id.to_string(),
            draft: draft.to_string(),
            base_text: base_text.to_string(),
            updated_at: now_unix_seconds(),
            generation,
        };
        let bytes = serde_json::to_vec_pretty(&record)?;
        fs::create_dir_all(&dir)
            .with_context(|| format!("Creating draft journal directory {}", dir.display()))?;
        // The high-water mark is durable before the entry lands.
        self.write_high_water(project_path, scene_id, generation)?;
        let temporary = dir.join(format!(".tmp-{}", ulid::Ulid::new()));
        let result = (|| -> Result<()> {
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&temporary, &entry)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        } else {
            sync_dir(&dir);
        }
        result.with_context(|| format!("Journaling draft for scene {scene_id}"))?;
        Ok(record)
    }

    /// The journaled draft for this project + scene, if any.
    pub fn read(&self, project_path: &Path, scene_id: &str) -> Result<Option<DraftRecord>> {
        let _guard = self
            .guard
            .lock()
            .map_err(|_| anyhow::anyhow!("Draft journal state poisoned"))?;
        validate_scene_id(scene_id)?;
        let project = Self::canonical_project(project_path);
        self.read_entry_validated(&self.entry_path(project_path, scene_id), &project, scene_id)
    }

    /// Every pending draft for one project, isolated from all others.
    /// Entries whose stored identity does not match this project are skipped
    /// and never exposed.
    pub fn list(&self, project_path: &Path) -> Result<Vec<DraftSummary>> {
        let _guard = self
            .guard
            .lock()
            .map_err(|_| anyhow::anyhow!("Draft journal state poisoned"))?;
        let project = Self::canonical_project(project_path);
        let dir = self.project_dir(project_path);
        let mut summaries = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(summaries),
            Err(error) => {
                return Err(anyhow::Error::from(error)
                    .context(format!("Reading draft journal {}", dir.display())))
            }
        };
        for entry in entries {
            let entry =
                entry.with_context(|| format!("Reading draft journal {}", dir.display()))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(record) = serde_json::from_slice::<DraftRecord>(&fs::read(&path)?) else {
                // Corrupt or foreign-shaped files are never exposed.
                continue;
            };
            if record.project_path != project {
                continue;
            }
            summaries.push(DraftSummary {
                scene_id: record.scene_id,
                updated_at: record.updated_at,
                draft_bytes: record.draft.len(),
            });
        }
        Ok(summaries)
    }

    /// Clears the entry only when BOTH match the caller's knowledge: the
    /// exact generation AND the exact confirmed saved text. A delayed
    /// confirmation against a replaced entry (same text or not) is refused.
    /// Returns whether an entry was cleared.
    pub fn confirm(
        &self,
        project_path: &Path,
        scene_id: &str,
        saved_text: &str,
        expected_generation: u64,
    ) -> Result<bool> {
        let _guard = self
            .guard
            .lock()
            .map_err(|_| anyhow::anyhow!("Draft journal state poisoned"))?;
        validate_scene_id(scene_id)?;
        let project = Self::canonical_project(project_path);
        let entry = self.entry_path(project_path, scene_id);
        let Some(record) = self.read_entry_validated(&entry, &project, scene_id)? else {
            return Ok(false);
        };
        if record.generation == expected_generation && record.draft == saved_text {
            // Bump the high-water mark first: this generation must never
            // match a future entry even if the process dies mid-clear. The
            // bump never rewinds a greater durable mark.
            let high_water = self
                .read_high_water(project_path, scene_id)?
                .max(record.generation);
            self.write_high_water(project_path, scene_id, next_generation(high_water)?)?;
            self.remove_entry(&entry)?;
            sync_dir(&self.project_dir(project_path));
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Explicit author discard of exactly this project + scene entry at the
    /// exact generation the decision was made against. A delayed discard of
    /// a replaced entry is refused and the replacement survives. Returns
    /// whether an entry was removed.
    pub fn discard(
        &self,
        project_path: &Path,
        scene_id: &str,
        expected_generation: u64,
    ) -> Result<bool> {
        let _guard = self
            .guard
            .lock()
            .map_err(|_| anyhow::anyhow!("Draft journal state poisoned"))?;
        validate_scene_id(scene_id)?;
        let project = Self::canonical_project(project_path);
        let entry = self.entry_path(project_path, scene_id);
        let Some(record) = self.read_entry_validated(&entry, &project, scene_id)? else {
            return Ok(false);
        };
        if record.generation == expected_generation {
            // The bump never rewinds a greater durable mark (see `record`).
            let high_water = self
                .read_high_water(project_path, scene_id)?
                .max(record.generation);
            self.write_high_water(project_path, scene_id, next_generation(high_water)?)?;
            self.remove_entry(&entry)?;
            sync_dir(&self.project_dir(project_path));
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

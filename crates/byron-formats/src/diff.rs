//! Structural diff of two interchange folders, by id per JSONL table plus
//! prose files and voice cards (TDD §5: kit diffs are by ID, not by name).

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffChange {
    Added,
    Removed,
    Changed,
}

impl std::fmt::Display for DiffChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiffChange::Added => write!(f, "+"),
            DiffChange::Removed => write!(f, "-"),
            DiffChange::Changed => write!(f, "~"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitDiffEntry {
    /// `entities`, `aliases`, `facts`, `threads`, `markers`, `plans`,
    /// `phases`, or `prose` (then `id` is the file's relative path).
    pub table: String,
    pub id: String,
    pub change: DiffChange,
}

const TABLES: &[&str] = &["entities", "aliases", "facts", "threads", "markers"];

/// Diff interchange folder `a` against `b` (what moved from a to b).
/// Output is deterministic: tables in fixed order, ids sorted.
pub fn diff_kits(a: &Path, b: &Path) -> Result<Vec<KitDiffEntry>> {
    let sa = snapshot(a).with_context(|| format!("reading kit {}", a.display()))?;
    let sb = snapshot(b).with_context(|| format!("reading kit {}", b.display()))?;

    let mut out = Vec::new();
    for table in TABLES {
        diff_table(&sa, &sb, table, &mut out);
    }
    diff_table(&sa, &sb, "plans", &mut out); // plans/tree.jsonl
    diff_table(&sa, &sb, "phases", &mut out);

    // Derived artifacts and prose: keyed by relative path, compared by
    // content bytes.
    let content_of = |s: &BTreeMap<String, Vec<u8>>| -> BTreeMap<String, Vec<u8>> {
        s.iter()
            .filter(|(k, _)| k.starts_with("prose/") || DERIVED_FILES.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    let (pa, pb) = (content_of(&sa), content_of(&sb));
    for k in pa
        .keys()
        .chain(pb.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let change = match (pa.get(k), pb.get(k)) {
            (Some(_), None) => DiffChange::Removed,
            (None, Some(_)) => DiffChange::Added,
            (Some(x), Some(y)) if x != y => DiffChange::Changed,
            _ => continue,
        };
        let table = if k.starts_with("prose/") {
            "prose"
        } else {
            "derived"
        };
        out.push(KitDiffEntry {
            table: table.to_string(),
            id: k.clone(),
            change,
        });
    }
    Ok(out)
}

/// Derived kit artifacts, regenerated from canon on export.
const DERIVED_FILES: &[&str] = &["glossary.tbx", "register.yaml", "lorebook.json"];

/// Full folder snapshot: relative path -> bytes, with interchange-level
/// validation (manifest must be present and understood).
fn snapshot(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    crate::manifest::read_canon_manifest(root)?;
    let mut out = BTreeMap::new();
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let ft = e.file_type()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if ft.is_dir() {
                walk(&p, &child_rel, out)?;
            } else if ft.is_file() {
                out.insert(child_rel, fs::read(&p)?);
            }
        }
        Ok(())
    }
    walk(root, "", &mut out)?;
    Ok(out)
}

/// Compare one JSONL table by the `id` field; for `phases` the synthetic
/// key is `<entity>/<phase>` derived from the voice tree files.
fn diff_table(
    sa: &BTreeMap<String, Vec<u8>>,
    sb: &BTreeMap<String, Vec<u8>>,
    table: &str,
    out: &mut Vec<KitDiffEntry>,
) {
    let rows_of = |s: &BTreeMap<String, Vec<u8>>| -> BTreeMap<String, Vec<u8>> {
        let mut m = BTreeMap::new();
        match table {
            "phases" => {
                for (k, v) in s {
                    if let Some(rest) = k.strip_prefix("style/voice/") {
                        if let Some((eid, file)) = rest.rsplit_once('/') {
                            if file == "phases.yaml" {
                                m.insert(eid.to_string(), v.clone());
                            } else if let Some(pid) = file.strip_suffix(".json") {
                                m.insert(format!("{eid}/{pid}"), v.clone());
                            }
                        }
                    }
                }
            }
            _ => {
                let file = if table == "plans" {
                    "plans/tree.jsonl".to_string()
                } else {
                    format!("{table}.jsonl")
                };
                if let Some(bytes) = s.get(file.as_str()) {
                    for line in String::from_utf8_lossy(bytes).lines() {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let id = serde_json::from_str::<serde_json::Value>(line)
                            .ok()
                            .and_then(|v| v.get("id").and_then(|i| i.as_str().map(String::from)));
                        if let Some(id) = id {
                            m.insert(id, line.as_bytes().to_vec());
                        }
                    }
                }
            }
        }
        m
    };
    let (ra, rb) = (rows_of(sa), rows_of(sb));
    for id in ra
        .keys()
        .chain(rb.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let change = match (ra.get(id), rb.get(id)) {
            (Some(_), None) => DiffChange::Removed,
            (None, Some(_)) => DiffChange::Added,
            (Some(x), Some(y)) if x != y => DiffChange::Changed,
            _ => continue,
        };
        out.push(KitDiffEntry {
            table: table.to_string(),
            id: id.clone(),
            change,
        });
    }
}

/// Render a diff the way `byron kit diff` prints it.
pub fn format_diff(entries: &[KitDiffEntry]) -> String {
    let mut out = String::new();
    for e in entries {
        out.push_str(&format!("{} {}\t{}\n", e.change, e.table, e.id));
    }
    out
}

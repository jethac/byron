//! Kit leak-test harness (TDD §9/§10): export kits at the given scopes and
//! scan the produced folders for spoilers, notebook text, bunnies, facts
//! beyond the scope's reveal clock, and ungated marker notes.

use anyhow::{bail, Context, Result};
use std::path::Path;

use byron_core::reveal::{self, SpoilerReason};
use byron_core::{Position, Scope, Store};

#[derive(Debug, Clone)]
pub struct LeakCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct LeakReport {
    pub results: Vec<LeakCheck>,
}

impl LeakReport {
    pub fn is_clean(&self) -> bool {
        self.results.iter().all(|c| c.passed)
    }
}

/// Run the leak suite: for every non-Author scope, export a kit under
/// `work_dir` and verify privacy properties file-by-file. Kit folders are
/// left in place for inspection; the report names them.
pub fn run_leaktest(store: &Store, scopes: &[Scope], work_dir: &Path) -> Result<LeakReport> {
    std::fs::create_dir_all(work_dir)
        .with_context(|| format!("creating {}", work_dir.display()))?;
    let mut report = LeakReport::default();

    for (i, scope) in scopes.iter().enumerate() {
        let tag = crate::wire::scope_tag(scope);
        if scope.is_author() {
            report.results.push(LeakCheck {
                name: format!("{tag}: author scope"),
                passed: true,
                detail: "author scope is not a hand-over kit; skipped".to_string(),
            });
            continue;
        }
        let kit_dir = work_dir.join(format!("kit-{i:02}-{tag}", tag = tag.replace('@', "-")));
        crate::export_series(store, scope, &kit_dir)
            .with_context(|| format!("exporting kit for {tag}"))?;

        let upto: Position = match scope.upto() {
            Some(p) => *p,
            None => unreachable!("non-author scopes always carry an upto"),
        };

        // ---- 1. spoiler strings must not appear ----
        let spoilers = reveal::spoilers_at(store, scope)?;
        let files = collect_files(&kit_dir)?;
        let mut leaks: Vec<String> = Vec::new();
        for (rel, text) in &files {
            let is_prose = rel.starts_with("prose/");
            for s in &spoilers {
                // Canonical-unrevealed spoilers may legitimately occur in the
                // prose the reader already saw; alias-window spoilers may not
                // occur anywhere, not even in prose.
                if (!is_prose || s.reason != SpoilerReason::CanonicalUnrevealed)
                    && contains_word(text, &s.found)
                {
                    leaks.push(format!("{rel}: {:?}", s.found));
                }
            }
        }
        leaks.sort();
        leaks.dedup();
        report.results.push(LeakCheck {
            name: format!("{tag}: no spoiler strings"),
            passed: leaks.is_empty(),
            detail: if leaks.is_empty() {
                format!(
                    "checked {} spoiler strings across {} files (kit: {})",
                    spoilers.len(),
                    files.len(),
                    kit_dir.display()
                )
            } else {
                format!("leaked:\n{}", leaks.join("\n"))
            },
        });

        // ---- 2. facts within the reveal clock ----
        let mut bad_facts: Vec<String> = Vec::new();
        for line in lines_of(&files, "facts.jsonl") {
            let v: serde_json::Value = serde_json::from_str(line)?;
            let revealed: Position = Position::parse(v["revealed_at"].as_str().unwrap_or(""))?;
            if !revealed.within(&upto) {
                bad_facts.push(format!(
                    "fact {} revealed at {} > {upto}",
                    v["id"].as_str().unwrap_or("?"),
                    revealed
                ));
            }
        }
        report.results.push(LeakCheck {
            name: format!("{tag}: facts within reveal clock"),
            passed: bad_facts.is_empty(),
            detail: if bad_facts.is_empty() {
                "all exported facts are revealed at or before N".to_string()
            } else {
                format!("violations:\n{}", bad_facts.join("\n"))
            },
        });

        // ---- 3. no bunnies ----
        let bunnies: Vec<String> = lines_of(&files, "threads.jsonl")
            .filter(|l| {
                serde_json::from_str::<serde_json::Value>(l)
                    .map(|v| v["status"] == "bunny")
                    .unwrap_or(false)
            })
            .map(String::from)
            .collect();
        report.results.push(LeakCheck {
            name: format!("{tag}: no bunnies"),
            passed: bunnies.is_empty(),
            detail: if bunnies.is_empty() {
                "no bunny threads in export".to_string()
            } else {
                format!("bunny rows:\n{}", bunnies.join("\n"))
            },
        });

        // ---- 4. notebook fields empty ----
        let mut notebook_leaks: Vec<String> = Vec::new();
        for line in lines_of(&files, "entities.jsonl") {
            let v: serde_json::Value = serde_json::from_str(line)?;
            if !v["notes"].as_str().unwrap_or("").is_empty() {
                notebook_leaks.push(format!("entity {} notes", v["id"].as_str().unwrap_or("?")));
            }
        }
        for line in lines_of(&files, "threads.jsonl") {
            let v: serde_json::Value = serde_json::from_str(line)?;
            if !v["notes"].as_str().unwrap_or("").is_empty() {
                notebook_leaks.push(format!("thread {} notes", v["id"].as_str().unwrap_or("?")));
            }
        }
        for line in lines_of(&files, "plans/tree.jsonl") {
            let v: serde_json::Value = serde_json::from_str(line)?;
            if !v["summary"].as_str().unwrap_or("").is_empty() {
                notebook_leaks.push(format!("plan {} summary", v["id"].as_str().unwrap_or("?")));
            }
        }
        report.results.push(LeakCheck {
            name: format!("{tag}: notebook fields empty"),
            passed: notebook_leaks.is_empty(),
            detail: if notebook_leaks.is_empty() {
                "entity notes, thread notes and plan summaries are empty".to_string()
            } else {
                format!("leaked:\n{}", notebook_leaks.join("\n"))
            },
        });

        // ---- 5. marker notes respect the scope's read level ----
        let level = scope.note_level();
        let min = scope.marker_note_min();
        let mut marker_leaks: Vec<String> = Vec::new();
        for line in lines_of(&files, "markers.jsonl") {
            let v: serde_json::Value = serde_json::from_str(line)?;
            let note = v["note"].as_str().unwrap_or("");
            let vis: byron_core::model::NoteVisibility =
                serde_json::from_value(v["note_visibility"].clone())?;
            if !note.is_empty() && (vis > level || vis < min) {
                marker_leaks.push(format!(
                    "marker {} note ({vis:?} > scope level {level:?})",
                    v["id"].as_str().unwrap_or("?")
                ));
            }
        }
        report.results.push(LeakCheck {
            name: format!("{tag}: marker notes gated"),
            passed: marker_leaks.is_empty(),
            detail: if marker_leaks.is_empty() {
                format!("marker notes respect the {level:?} read level")
            } else {
                format!("ungated:\n{}", marker_leaks.join("\n"))
            },
        });

        // ---- 6. private lanes never leave the author archive ----
        let mut private_leaks: Vec<String> = Vec::new();
        for (rel, _) in &files {
            if rel == "notebook/captures.jsonl" || rel == "review/proposals.jsonl" {
                private_leaks.push(format!("{rel} present in a non-Author kit"));
            }
        }
        // Notebook capture bodies and archived proposal notes must not
        // surface in any exported file.
        for (_, body, _) in store.notebook(&Scope::Author)? {
            if body.len() < 8 {
                continue;
            }
            for (rel, text) in &files {
                if contains_word(text, &body) {
                    private_leaks.push(format!("{rel}: notebook capture {body:?}"));
                }
            }
        }
        for r in store.proposal_records(&Scope::Author)? {
            if let Some(note) = r.payload.get("note").and_then(|n| n.as_str()) {
                if note.len() < 8 {
                    continue;
                }
                for (rel, text) in &files {
                    if contains_word(text, note) {
                        private_leaks.push(format!("{rel}: proposal {} note {note:?}", r.id));
                    }
                }
            }
        }
        private_leaks.sort();
        private_leaks.dedup();
        report.results.push(LeakCheck {
            name: format!("{tag}: no private lanes"),
            passed: private_leaks.is_empty(),
            detail: if private_leaks.is_empty() {
                "notebook and review archives are absent and their text is not exported".to_string()
            } else {
                format!("leaked:\n{}", private_leaks.join("\n"))
            },
        });
    }

    if report.results.is_empty() {
        bail!("no scopes given for leak test");
    }
    Ok(report)
}

fn collect_files(root: &Path) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) -> Result<()> {
        for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if p.is_dir() {
                walk(&p, &child_rel, out)?;
            } else if p.is_file() {
                let bytes = std::fs::read(&p)?;
                out.push((child_rel, String::from_utf8_lossy(&bytes).into_owned()));
            }
        }
        Ok(())
    }
    walk(root, "", &mut out)?;
    Ok(out)
}

fn lines_of<'a>(
    files: &'a [(String, String)],
    name: &'a str,
) -> impl Iterator<Item = &'a str> + 'a {
    files
        .iter()
        .filter(move |(rel, _)| rel == name)
        .flat_map(|(_, text)| text.lines())
        .filter(|l| !l.trim().is_empty())
}

/// Whole-word substring test (word characters bound the match), matching
/// the reveal gate's notion of a name occurring in text.
fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(off) = haystack[start..].find(needle) {
        let idx = start + off;
        let before_ok = haystack[..idx]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_idx = idx + needle.len();
        let after_ok = haystack[after_idx..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        start = idx + needle.len();
    }
    false
}

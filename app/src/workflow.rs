//! `--workflow <dir>`: the synthetic author workflow from issue #92, run
//! through the real window as one continuous piece of work.
//!
//! On 2026-10-11 the workflow was checked by hand on the former Linux
//! AppImage. Here it is scripted so that it can be repeated on every release
//! build. The author:
//! - records source canon with citations in a reference project;
//! - forks it into a fix-it, which leaves the reference's files untouched;
//! - writes Unicode prose that survives save, close and reopen byte for byte;
//! - changes a fact and decides the divergence, with a reason;
//! - keeps a private note in the notebook;
//! - exports a translator kit through chapter 1, then a second kit after an
//!   edit, and diffs the two;
//! - publishes Markdown, HTML and DOCX;
//! - records checkpoints and restores the first one into a new copy.
//!
//! Each step checks what is on disk, not only what the window shows. The run
//! writes `report.txt`, one screenshot per step and `evidence.txt` (the
//! fingerprints, file sizes and versions) into `<dir>`. Like the self-test, it
//! keeps its projects, journal, settings and keys in `<dir>`; nothing of the
//! author's is read or written.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{Model, Timer, TimerMode};

use crate::selftest::{MAX_WAITS, Step, WAIT, check, press, scene_id, screenshot, type_text};
use crate::{App, DeskState};

/// Prose with what has gone wrong before: leading and trailing spaces, a
/// blank line, a tab, CJK, an emoji outside the BMP, a ZWJ sequence and a
/// combining accent.
const ARRIVAL: &str = "  Mira came in on the tide — 東京の港 🌊👩\u{200d}✈\u{fe0f} cafe\u{301}.\n\n\tThe second paragraph keeps its tab.  ";
const QUAY: &str = "「ミラ艦長、ブリッジへ」\n\nThe quay was empty.";
/// The edit made between the two kits and the two checkpoints.
const ARRIVAL_REVISED: &str = "  Mira came in on the evening tide — 東京の港 🌊👩\u{200d}✈\u{fe0f} cafe\u{301}.\n\n\tThe second paragraph keeps its tab.  ";
const CITATION: &str = "Book 1, ch. 1, p. 12: “Cadet Mira reporting.”";
const NOTE: &str = "WORKFLOW-PRIVATE-NOTE what if the tide never turned";

fn source(dir: &Path) -> PathBuf {
    dir.join("source.byron")
}
fn fix(dir: &Path) -> PathBuf {
    dir.join("fix.byron")
}
fn path_arg(path: &Path) -> slint::SharedString {
    path.to_string_lossy().as_ref().into()
}

/// Every file under `root` with its size and a 64-bit FNV-1a hash, sorted.
/// SQLite's `-wal` and `-shm` side files are left out: they exist only while
/// a project is open.
fn fingerprint(root: &Path) -> Result<Vec<String>, String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                walk(root, &path, out)?;
                continue;
            }
            let name = path.to_string_lossy();
            if name.ends_with("-wal") || name.ends_with("-shm") {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in &bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            out.push(format!(
                "{hash:016x} {:>9} {}",
                bytes.len(),
                relative.to_string_lossy().replace('\\', "/")
            ));
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort();
    Ok(out)
}

/// The first file under `dir` whose bytes contain `needle`.
fn carries(dir: &Path, needle: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = carries(&path, needle) {
                return Some(found);
            }
        } else if std::fs::read(&path)
            .map(|bytes| String::from_utf8_lossy(&bytes).contains(needle))
            .unwrap_or(false)
        {
            return Some(path);
        }
    }
    None
}

fn set_scene(app: &App, title: &str, text: &str) -> Result<(), String> {
    let id = scene_id(app, title)?;
    app.window.invoke_select_scene(id.clone());
    check(
        app.window.get_active_scene() == id,
        format!("could not open {title}"),
    )?;
    app.window.set_draft_text(text.into());
    app.window.invoke_draft_edited(text.into());
    app.window.invoke_save();
    check(
        app.window.get_desk_state() == DeskState::Clean,
        format!("saving {title} failed: {}", app.window.get_save_error()),
    )
}

/// The scene's text as another reader of the project folder sees it.
fn text_on_disk(project: &Path, title: &str) -> Result<String, String> {
    let snapshot = byron_studio::StudioProject::open(project)
        .and_then(|p| p.snapshot())
        .map_err(|e| format!("{e:#}"))?;
    snapshot
        .scenes
        .iter()
        .find(|s| s.title == title)
        .map(|s| s.text.clone())
        .ok_or_else(|| format!("no scene {title} on disk"))
}

fn evidence(dir: &Path, line: String) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("evidence.txt"))
        .map_err(|e| e.to_string())?;
    writeln!(file, "{line}").map_err(|e| e.to_string())
}

const STEPS: &[Step] = &[
    ("the reference project holds two scenes", |app, dir| {
        app.window.invoke_create_project(
            path_arg(&source(dir)),
            "The Source".into(),
            "reference".into(),
        );
        check(
            app.window.get_project_kind() == "Reference canon",
            format!(
                "project is {:?}: {}",
                app.window.get_project_kind(),
                app.window.get_launcher_error()
            ),
        )?;
        app.window
            .invoke_create_scene("Arrival".into(), "1".into(), "1".into());
        app.window
            .invoke_create_scene("The quay".into(), "2".into(), "1".into());
        set_scene(app, "Arrival", "Mira came in on the tide.")?;
        set_scene(app, "The quay", QUAY)?;
        Ok(format!("{} scenes", app.window.get_scenes().row_count()))
    }),
    ("source canon is recorded with citations", |app, _| {
        press(app, slint::platform::Key::Control, Some('4'));
        check(
            app.window.get_view() == "canon",
            "Ctrl+4 did not show Canon",
        )?;
        app.window
            .invoke_add_entity("Mira".into(), "character".into());
        check(
            app.window.get_entity_options().row_count() == 1,
            format!("entity not added: {}", app.window.get_canon_error()),
        )?;
        for (predicate, object, from, note) in [
            ("rank", "cadet", "1.1.1", CITATION),
            ("serves_on", "Halcyon", "1.2.1", "Book 1, ch. 2, p. 40"),
        ] {
            app.window.set_fact_predicate(predicate.into());
            app.window.set_fact_object(object.into());
            app.window.set_fact_from(from.into());
            app.window.set_fact_revealed(from.into());
            app.window.set_fact_note(note.into());
            app.window.set_fact_source("Book 1".into());
            app.window.invoke_save_fact();
            check(
                app.window.get_canon_error() == "",
                format!("{predicate} refused: {}", app.window.get_canon_error()),
            )?;
        }
        let rows: Vec<(String, String)> = app
            .window
            .get_facts()
            .iter()
            .map(|row| (row.statement.to_string(), row.note.to_string()))
            .collect();
        check(
            rows.contains(&("Mira · rank · cadet".into(), CITATION.into()))
                && rows.contains(&(
                    "Mira · serves_on · Halcyon".into(),
                    "Book 1, ch. 2, p. 40".into(),
                )),
            format!("facts are {rows:?}"),
        )?;
        Ok(format!("{} cited facts", rows.len()))
    }),
    (
        "the reference is closed and its files are fingerprinted",
        |app, dir| {
            app.window.invoke_close_project();
            check(
                !app.window.get_project_open(),
                "the reference did not close",
            )?;
            let print = fingerprint(&source(dir))?;
            std::fs::write(dir.join("source-before.txt"), print.join("\n") + "\n")
                .map_err(|e| e.to_string())?;
            evidence(
                dir,
                format!("reference files before the fork: {}", print.len()),
            )?;
            Ok(format!("{} files", print.len()))
        },
    ),
    (
        "the fix-it fork remembers its source and copies its canon",
        |app, dir| {
            app.window.invoke_open_project(path_arg(&source(dir)));
            check(
                app.window.get_project_open(),
                format!("reopen failed: {}", app.window.get_launcher_error()),
            )?;
            press(app, slint::platform::Key::Control, Some('4'));
            app.window
                .invoke_fork_project(path_arg(&fix(dir)), "The Fix".into());
            check(
                app.window.get_canon_error() == "" && app.window.get_is_fix_it(),
                format!("fork failed: {}", app.window.get_canon_error()),
            )?;
            check(
                app.window.get_facts().row_count() == 2,
                "the fork did not copy the canon",
            )?;
            // Compared with its source, a fresh fork has no divergence.
            app.window.invoke_compare_divergences();
            check(
                app.window.get_divergence_error() == "",
                format!("compare failed: {}", app.window.get_divergence_error()),
            )?;
            check(
                app.window.get_reference_title() == "The Source",
                "the fork does not name its source",
            )?;
            let kinds: Vec<String> = app
                .window
                .get_divergences()
                .iter()
                .map(|row| row.kind.to_string())
                .collect();
            check(
                kinds == ["Unchanged", "Unchanged"],
                format!("a fresh fork differs: {kinds:?}"),
            )?;
            Ok(format!(
                "{} ({}), fix-it of {}",
                app.window.get_project_title(),
                app.window.get_project_kind(),
                app.window.get_reference_title()
            ))
        },
    ),
    (
        "Unicode prose survives save, close and reopen byte for byte",
        |app, dir| {
            press(app, slint::platform::Key::Control, Some('1'));
            set_scene(app, "Arrival", ARRIVAL)?;
            app.window.invoke_close_project();
            check(!app.window.get_project_open(), "the fork did not close")?;
            let disk = text_on_disk(&fix(dir), "Arrival")?;
            check(disk == ARRIVAL, format!("on disk after close: {disk:?}"))?;
            app.window.invoke_open_project(path_arg(&fix(dir)));
            check(
                app.window.get_project_open(),
                format!("reopen failed: {}", app.window.get_launcher_error()),
            )?;
            app.window.invoke_select_scene(scene_id(app, "Arrival")?);
            let shown = app.window.get_draft_text();
            check(shown == ARRIVAL, format!("after reopen: {shown:?}"))?;
            evidence(
                dir,
                format!(
                    "Unicode scene: {} bytes, {} chars, identical in the editor and on disk",
                    ARRIVAL.len(),
                    ARRIVAL.chars().count()
                ),
            )?;
            Ok(format!("{} bytes round-tripped", ARRIVAL.len()))
        },
    ),
    (
        "a changed fact is reviewed against its source and decided with a reason",
        |app, _| {
            press(app, slint::platform::Key::Control, Some('4'));
            let id = app
                .window
                .get_facts()
                .iter()
                .find(|row| row.statement == "Mira · rank · cadet")
                .ok_or("no rank fact")?
                .id;
            app.window.invoke_edit_fact(id.clone());
            app.window.set_fact_object("captain".into());
            app.window.set_fact_note("my change".into());
            app.window.invoke_save_fact();
            check(
                app.window.get_canon_error() == "",
                format!("edit refused: {}", app.window.get_canon_error()),
            )?;
            app.window.invoke_compare_divergences();
            let changed: Vec<_> = app
                .window
                .get_divergences()
                .iter()
                .filter(|row| row.kind == "Changed")
                .collect();
            check(
                changed.len() == 1,
                format!("{} changed rows", changed.len()),
            )?;
            let row = &changed[0];
            check(
                row.source == "Mira · rank · cadet"
                    && row.working == "Mira · rank · captain"
                    && row.source_note == CITATION,
                format!("{} / {} / {}", row.source, row.working, row.source_note),
            )?;
            app.window.set_divergence_fact(id.clone());
            app.window.invoke_decide_divergence(
                id.clone(),
                true,
                "The premise of the fix-it.".into(),
            );
            let decided = app
                .window
                .get_divergences()
                .iter()
                .find(|row| row.kind == "Changed")
                .ok_or("the changed row vanished")?;
            check(
                decided.decision == "Intentional: The premise of the fix-it.",
                format!("decision is {:?}", decided.decision),
            )?;
            Ok(format!(
                "{} -> {}; {}",
                row.source, row.working, decided.decision
            ))
        },
    ),
    ("a private note goes into the notebook", |app, _| {
        if app.window.get_view() != "notebook" {
            press(app, slint::platform::Key::Control, Some('7'));
        }
        check(
            app.window.get_view() == "notebook",
            format!("{WAIT}Ctrl+7 did not show the notebook"),
        )?;
        if app.window.get_notebook_notes().row_count() == 0 {
            type_text(app, NOTE);
            press(app, slint::platform::Key::Return, None);
        }
        let note = app
            .window
            .get_notebook_notes()
            .row_data(0)
            .ok_or(format!("{WAIT}the note is not listed"))?;
        check(note == NOTE, format!("the note reads {note:?}"))?;
        Ok("kept".into())
    }),
    (
        "a translator kit through chapter 1 holds that chapter only, and nothing private",
        |app, dir| {
            press(app, slint::platform::Key::Control, Some('3'));
            check(app.window.get_view() == "kits", "Ctrl+3 did not show Kits")?;
            let out = dir.join("kit-1");
            app.window.set_kit_bound_mode("chapter".into());
            app.window.set_kit_bound_chapter("1".into());
            app.window.invoke_kit_bound_changed();
            app.window
                .invoke_export_kit("translator".into(), "chapter".into(), path_arg(&out));
            check(
                app.window.get_kit_error() == "",
                format!("export failed: {}", app.window.get_kit_error()),
            )?;
            check(out.join("kit.json").is_file(), "kit.json was not written")?;
            check(
                carries(&out, ARRIVAL).is_some(),
                "the chapter 1 scene is not in the kit byte for byte",
            )?;
            for (what, needle) in [
                ("the chapter 2 scene", "The quay was empty."),
                ("the notebook note", "WORKFLOW-PRIVATE-NOTE"),
                ("the source citation", "Cadet Mira reporting"),
                ("the divergence reason", "The premise of the fix-it."),
            ] {
                if let Some(file) = carries(&out, needle) {
                    return Err(format!("{} carries {what}", file.display()));
                }
            }
            let files = fingerprint(&out)?;
            evidence(
                dir,
                format!(
                    "kit-1 (translator, through chapter 1): {} files",
                    files.len()
                ),
            )?;
            Ok(format!(
                "{} files; nothing past chapter 1 or private",
                files.len()
            ))
        },
    ),
    (
        "after an edit a second kit differs from the first by that scene only",
        |app, dir| {
            press(app, slint::platform::Key::Control, Some('1'));
            set_scene(app, "Arrival", ARRIVAL_REVISED)?;
            press(app, slint::platform::Key::Control, Some('3'));
            let (first, second) = (dir.join("kit-1"), dir.join("kit-2"));
            app.window
                .invoke_export_kit("translator".into(), "chapter".into(), path_arg(&second));
            check(
                app.window.get_kit_error() == "",
                format!("export failed: {}", app.window.get_kit_error()),
            )?;
            app.window
                .invoke_diff_kits(path_arg(&first), path_arg(&second));
            let entries: Vec<String> = app
                .window
                .get_diff_entries()
                .iter()
                .map(|e| e.to_string())
                .collect();
            check(
                entries == ["~ prose  prose/book-01/ch-000001/scene-0001.md"],
                format!("diff is {entries:?}"),
            )?;
            evidence(dir, format!("kit diff: {}", entries.join("; ")))?;
            Ok(entries.join("; "))
        },
    ),
    ("Markdown, HTML and DOCX are published", |app, dir| {
        let mut sizes = Vec::new();
        for format in ["markdown", "html", "docx"] {
            let out = dir.join(format!("published-{format}"));
            app.window.invoke_publish(format.into(), path_arg(&out));
            check(
                app.window.get_kit_error() == "",
                format!("{format}: {}", app.window.get_kit_error()),
            )?;
            // The prose, line by line: a DOCX keeps each paragraph and
            // its tab in XML of its own, stored uncompressed.
            for line in [
                "Mira came in on the evening tide — 東京の港 🌊👩\u{200d}✈\u{fe0f} cafe\u{301}.",
                "The second paragraph keeps its tab.",
                "「ミラ艦長、ブリッジへ」",
            ] {
                check(
                    carries(&out, line).is_some(),
                    format!("{format}: {line:?} is missing"),
                )?;
            }
            if let Some(file) = carries(&out, "WORKFLOW-PRIVATE-NOTE") {
                return Err(format!("{} carries the notebook note", file.display()));
            }
            let files = fingerprint(&out)?;
            sizes.push(format!("{format} {}", files.join(", ")));
        }
        let docx =
            std::fs::read(dir.join("published-docx/manuscript.docx")).map_err(|e| e.to_string())?;
        check(
            docx.starts_with(b"PK") && String::from_utf8_lossy(&docx).contains("word/document.xml"),
            "the DOCX is not a Word document",
        )?;
        let html = std::fs::read_to_string(dir.join("published-html/manuscript.html"))
            .map_err(|e| e.to_string())?;
        check(
            html.contains("pre-wrap"),
            "the HTML does not keep the prose's whitespace",
        )?;
        for line in &sizes {
            evidence(dir, format!("published: {line}"))?;
        }
        Ok(format!("{} formats", sizes.len()))
    }),
    (
        "the first checkpoint is restored into a new copy; the project keeps its later text",
        |app, dir| {
            press(app, slint::platform::Key::Control, Some('2'));
            check(
                app.window.get_view() == "checkpoints",
                "Ctrl+2 did not show Checkpoints",
            )?;
            app.window.invoke_record_checkpoint("evening tide".into());
            press(app, slint::platform::Key::Control, Some('1'));
            set_scene(app, "The quay", "The quay was full of people.")?;
            press(app, slint::platform::Key::Control, Some('2'));
            app.window.invoke_record_checkpoint("a crowded quay".into());
            let messages: Vec<String> = app
                .window
                .get_checkpoints()
                .iter()
                .map(|row| row.message.to_string())
                .collect();
            check(
                messages == ["a crowded quay", "evening tide"],
                format!(
                    "history is {messages:?}: {}",
                    app.window.get_checkpoint_error()
                ),
            )?;
            let original = app.window.get_project_path();
            let first = app.window.get_checkpoints().row_data(1).ok_or("no row")?.id;
            let copy = dir.join("restored.byron");
            app.window.invoke_restore_checkpoint(first, path_arg(&copy));
            check(
                app.window.get_project_path() != original,
                format!(
                    "the restore did not open a copy: {}",
                    app.window.get_checkpoint_error()
                ),
            )?;
            app.window.invoke_select_scene(scene_id(app, "The quay")?);
            check(
                app.window.get_draft_text() == QUAY,
                format!("the copy shows {:?}", app.window.get_draft_text()),
            )?;
            app.window.invoke_open_project(original.clone());
            app.window.invoke_select_scene(scene_id(app, "The quay")?);
            check(
                app.window.get_draft_text() == "The quay was full of people.",
                "the project lost its later text",
            )?;
            app.window.invoke_select_scene(scene_id(app, "Arrival")?);
            check(
                app.window.get_draft_text() == ARRIVAL_REVISED,
                "the Unicode scene changed",
            )?;
            evidence(
                dir,
                "restore: the copy holds the first checkpoint; the project keeps its later text"
                    .into(),
            )?;
            Ok("copy holds the old quay; the project keeps the new".into())
        },
    ),
    (
        "the reference's files are exactly as they were before the fork",
        |app, dir| {
            app.window.invoke_close_project();
            check(!app.window.get_project_open(), "the fork did not close")?;
            let before = std::fs::read_to_string(dir.join("source-before.txt"))
                .map_err(|e| e.to_string())?;
            let after = fingerprint(&source(dir))?.join("\n") + "\n";
            std::fs::write(dir.join("source-after.txt"), &after).map_err(|e| e.to_string())?;
            check(
                before == after,
                format!("the reference changed:\nbefore\n{before}after\n{after}"),
            )?;
            let source_text = text_on_disk(&source(dir), "Arrival")?;
            check(
                source_text == "Mira came in on the tide.",
                format!("the reference's scene reads {source_text:?}"),
            )?;
            evidence(dir, format!("reference unchanged:\n{after}"))?;
            Ok(format!("{} files identical", after.lines().count()))
        },
    ),
];

pub fn run(app: Rc<App>, dir: String, outcome: Rc<RefCell<Option<bool>>>) {
    let dir = PathBuf::from(dir);
    for name in [
        "source.byron",
        "fix.byron",
        "restored.byron",
        "kit-1",
        "kit-2",
        "published-markdown",
        "published-html",
        "published-docx",
        "journal",
        "evidence.txt",
    ] {
        let path = dir.join(name);
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_file(&path);
    }
    std::fs::create_dir_all(&dir).expect("create the workflow directory");
    let _ = evidence(
        &dir,
        format!(
            "byron-studio {} ({} build), {} {}",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    );

    let lines = Rc::new(RefCell::new(vec![format!(
        "byron-studio author workflow (#92): {} steps",
        STEPS.len()
    )]));
    let next = Rc::new(RefCell::new(0usize));
    let failed = Rc::new(RefCell::new(0usize));
    let waits = Rc::new(RefCell::new(0usize));
    let timer = Rc::new(Timer::default());
    let handle = timer.clone();
    timer.start(TimerMode::Repeated, Duration::from_millis(450), move || {
        let index = *next.borrow();
        if index < STEPS.len() {
            let (name, step) = STEPS[index];
            let result = step(&app, &dir);
            if let Err(error) = &result
                && error.starts_with(WAIT)
                && *waits.borrow() < MAX_WAITS
            {
                *waits.borrow_mut() += 1;
                return;
            }
            *waits.borrow_mut() = 0;
            let line = match result {
                Ok(detail) => format!("ok    {:>2}. {name}: {detail}", index + 1),
                Err(error) => {
                    *failed.borrow_mut() += 1;
                    format!("FAIL  {:>2}. {name}: {error}", index + 1)
                }
            };
            println!("{line}");
            lines.borrow_mut().push(line);
            if let Err(error) = screenshot(&app, &dir, &format!("workflow-{:02}", index + 1)) {
                lines
                    .borrow_mut()
                    .push(format!("      screenshot failed: {error}"));
            }
            // One failure stops the run: each step builds on the last.
            if *failed.borrow() > 0 {
                *next.borrow_mut() = STEPS.len();
            } else {
                *next.borrow_mut() += 1;
            }
            return;
        }
        handle.stop();
        let failures = *failed.borrow();
        let summary = if failures == 0 {
            format!(
                "the author workflow passed: {} of {} steps",
                STEPS.len(),
                STEPS.len()
            )
        } else {
            "the author workflow FAILED".to_string()
        };
        println!("{summary}");
        lines.borrow_mut().push(String::new());
        lines.borrow_mut().push(summary);
        let _ = std::fs::write(dir.join("report.txt"), lines.borrow().join("\n") + "\n");
        *outcome.borrow_mut() = Some(failures == 0);
        let _ = slint::quit_event_loop();
    });
}

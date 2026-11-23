//! `--selftest <dir>`: the real window, driven through a short author
//! workflow against a scratch project.
//!
//! It is not a substitute for a person using the app. It proves that the
//! built binary starts, that the window's callbacks reach the workspace,
//! that keys typed into the editor arrive as text, and that what the window
//! shows afterwards is what is on disk. Steps run on a timer so the window
//! renders between them; each writes a line to `report.txt`, and
//! screenshots are saved beside it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use byron_app::recovery;
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model, SharedString, Timer, TimerMode};

use crate::{App, DeskState};

/// Prose with the things that have gone wrong before: leading and trailing
/// whitespace, a blank line, CJK, an emoji outside the BMP.
const UNICODE_SCENE: &str = "  The harbour — 東京の港 🌊\n\nSecond paragraph.  ";

type Step = (&'static str, fn(&App, &Path) -> Result<String, String>);

fn check(condition: bool, what: impl Into<String>) -> Result<(), String> {
    if condition { Ok(()) } else { Err(what.into()) }
}

fn type_text(app: &App, text: &str) {
    for ch in text.chars() {
        let text: SharedString = ch.to_string().into();
        app.window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn press(app: &App, key: slint::platform::Key, then: Option<char>) {
    let key: SharedString = key.into();
    app.window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    if let Some(ch) = then {
        let text: SharedString = ch.to_string().into();
        app.window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    app.window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: key });
}

fn scene_id(app: &App, title: &str) -> Result<SharedString, String> {
    app.window
        .get_scenes()
        .iter()
        .find(|row| row.title == title)
        .map(|row| row.id)
        .ok_or_else(|| format!("no scene titled {title} in the list"))
}

fn project_dir(dir: &Path) -> PathBuf {
    dir.join("selftest.byron")
}

fn journal_draft(app: &App, scene: &str) -> Result<Option<String>, String> {
    let ws = app.workspace.borrow();
    let path = ws.project_path().ok_or("no project open")?.to_string();
    Ok(recovery::journal_read(path, scene.to_string(), ws.journal())?.map(|record| record.draft))
}

const STEPS: &[Step] = &[
    ("launcher is shown with no project", |app, _| {
        check(!app.window.get_project_open(), "a project is open at start")?;
        Ok("no project open".into())
    }),
    ("create a project from the launcher", |app, dir| {
        let path = project_dir(dir);
        app.window
            .set_launcher_path(path.to_string_lossy().as_ref().into());
        app.window.set_launcher_title("Self-test series".into());
        app.window.invoke_create_project(
            app.window.get_launcher_path(),
            app.window.get_launcher_title(),
            "fix_it".into(),
        );
        check(
            app.window.get_project_open(),
            format!("project did not open: {}", app.window.get_launcher_error()),
        )?;
        check(
            path.join("byron.json").is_file(),
            "byron.json was not written",
        )?;
        Ok(format!(
            "{} ({})",
            app.window.get_project_title(),
            app.window.get_project_kind()
        ))
    }),
    ("a scene at position zero is refused", |app, _| {
        app.window
            .invoke_create_scene("Zero".into(), "0".into(), "1".into());
        check(
            app.window.get_scene_error() == "Chapter and scene numbers start at 1",
            format!("unexpected message: {}", app.window.get_scene_error()),
        )?;
        check(
            app.window.get_scenes().row_count() == 0,
            "a scene was created at chapter 0",
        )?;
        Ok(app.window.get_scene_error().to_string())
    }),
    ("add two scenes; the list is in reading order", |app, _| {
        app.window
            .invoke_create_scene("Harbour".into(), "1".into(), "2".into());
        app.window
            .invoke_create_scene("Arrival".into(), "1".into(), "1".into());
        let titles: Vec<String> = app
            .window
            .get_scenes()
            .iter()
            .map(|row| format!("{} {}", row.position, row.title))
            .collect();
        check(
            titles == ["1.1.1 Arrival", "1.1.2 Harbour"],
            format!("scene list is {titles:?}"),
        )?;
        Ok(titles.join(", "))
    }),
    (
        "open a scene and type into the editor with real key events",
        |app, _| {
            let id = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(id.clone());
            check(
                app.window.get_active_scene() == id,
                "the scene did not open",
            )?;
            check(
                app.window.get_desk_state() == DeskState::Clean,
                "a freshly opened scene is not clean",
            )?;
            app.window.invoke_focus_editor();
            type_text(app, "She came in on the tide. 東京");
            let shown = app.window.get_draft_text();
            check(
                shown == "She came in on the tide. 東京",
                format!("editor shows {shown:?}"),
            )?;
            check(
                app.workspace.borrow().desk().draft == shown.as_str(),
                "the workspace draft differs from the editor",
            )?;
            check(
                app.window.get_desk_state() == DeskState::Dirty,
                "typing did not mark the scene dirty",
            )?;
            Ok(format!("{} words typed", app.window.get_draft_words()))
        },
    ),
    (
        "the unsaved draft reaches the journal after the debounce",
        |app, _| {
            let id = app.window.get_active_scene();
            let journaled = journal_draft(app, &id)?;
            check(
                journaled.as_deref() == Some("She came in on the tide. 東京"),
                format!("journal holds {journaled:?}"),
            )?;
            Ok("journaled".into())
        },
    ),
    (
        "switching scenes with unsaved work asks first; Keep editing keeps the draft",
        |app, _| {
            let other = scene_id(app, "Harbour")?;
            let origin = app.window.get_active_scene();
            app.window.invoke_select_scene(other);
            check(
                app.window.get_pending_navigation(),
                "no confirmation was requested",
            )?;
            check(
                app.window.get_pending_title() == "Harbour",
                "the confirmation names the wrong scene",
            )?;
            check(
                app.window.get_active_scene() == origin,
                "the desk switched without a decision",
            )?;
            app.window.invoke_cancel_navigation();
            check(
                !app.window.get_pending_navigation(),
                "the confirmation did not close",
            )?;
            check(
                app.window.get_draft_text() == "She came in on the tide. 東京",
                "the draft changed",
            )?;
            Ok("asked, kept".into())
        },
    ),
    ("Ctrl+S saves through the shell's shortcut", |app, _| {
        app.window.invoke_focus_editor();
        press(app, slint::platform::Key::Control, Some('s'));
        check(
            app.window.get_desk_state() == DeskState::Clean,
            format!("still {:?} after Ctrl+S", app.window.get_desk_state()),
        )?;
        let id = app.window.get_active_scene();
        check(
            journal_draft(app, &id)?.is_none(),
            "the journal entry survived a clean save",
        )?;
        Ok("saved".into())
    }),
    (
        "Unicode and whitespace survive save, close and reopen exactly",
        |app, dir| {
            let id = scene_id(app, "Harbour")?;
            app.window.invoke_select_scene(id.clone());
            check(
                app.window.get_active_scene() == id,
                "could not open the second scene",
            )?;
            app.window.set_draft_text(UNICODE_SCENE.into());
            app.window.invoke_draft_edited(UNICODE_SCENE.into());
            app.window.invoke_save();
            check(
                app.window.get_desk_state() == DeskState::Clean,
                format!("save failed: {}", app.window.get_save_error()),
            )?;
            app.workspace.borrow_mut().close_project()?;
            app.sync();
            check(!app.window.get_project_open(), "the project did not close")?;
            app.window
                .invoke_open_project(project_dir(dir).to_string_lossy().as_ref().into());
            check(
                app.window.get_project_open(),
                format!("reopen failed: {}", app.window.get_launcher_error()),
            )?;
            app.window.invoke_select_scene(id);
            let shown = app.window.get_draft_text();
            check(
                shown == UNICODE_SCENE,
                format!("after reopen the editor shows {shown:?}"),
            )?;
            let first = scene_id(app, "Arrival")?;
            let saved = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .find(|s| s.id == first.as_str())
                .map(|s| s.text.clone());
            check(
                saved.as_deref() == Some("She came in on the tide. 東京"),
                format!("first scene on disk is {saved:?}"),
            )?;
            Ok(format!("{} bytes round-tripped", UNICODE_SCENE.len()))
        },
    ),
    (
        "Discard and switch lands on the target's saved text",
        |app, _| {
            app.window.invoke_focus_editor();
            type_text(app, "x");
            check(
                app.window.get_desk_state() == DeskState::Dirty,
                "typing did not dirty the scene",
            )?;
            let target = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(target.clone());
            check(
                app.window.get_pending_navigation(),
                "no confirmation was requested",
            )?;
            app.window.invoke_confirm_navigation();
            check(
                app.window.get_active_scene() == target,
                "the desk did not switch",
            )?;
            check(
                app.window.get_draft_text() == "She came in on the tide. 東京",
                format!("target shows {:?}", app.window.get_draft_text()),
            )?;
            check(
                app.window.get_desk_state() == DeskState::Clean,
                "the target is not clean",
            )?;
            let harbour = scene_id(app, "Harbour")?;
            let saved = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .find(|s| s.id == harbour.as_str())
                .map(|s| s.text.clone());
            check(
                saved.as_deref() == Some(UNICODE_SCENE),
                "the abandoned scene's saved text changed",
            )?;
            Ok("switched; abandoned scene untouched".into())
        },
    ),
    (
        "Checkpoints: empty state, then record one through the panel",
        |app, _| {
            press(app, slint::platform::Key::Control, Some('2'));
            check(
                app.window.get_view() == "checkpoints",
                "Ctrl+2 did not show Checkpoints",
            )?;
            check(
                app.window.get_checkpoints_empty(),
                "a new project already has history",
            )?;
            check(
                app.window.get_checkpoint_error() == "",
                format!(
                    "empty state shown as an error: {}",
                    app.window.get_checkpoint_error()
                ),
            )?;
            app.window.invoke_show_pending_changes();
            check(
                app.window.get_pending_loaded() && app.window.get_pending_changes() == "",
                "pending changes before the first checkpoint is not an empty result",
            )?;
            app.window.invoke_record_checkpoint("first draft".into());
            check(
                app.window.get_checkpoints().row_count() == 1,
                format!(
                    "history has {} rows: {}",
                    app.window.get_checkpoints().row_count(),
                    app.window.get_checkpoint_error()
                ),
            )?;
            let row = app.window.get_checkpoints().row_data(0).ok_or("no row")?;
            check(row.message == "first draft", "wrong message in the history")?;
            Ok(format!("{} {} ({})", row.short_id, row.message, row.when))
        },
    ),
    (
        "an edit is saved first, then shows as pending changes with added and removed lines",
        |app, _| {
            let id = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(id);
            let revised = "She came in on the evening tide. 東京";
            app.window.set_draft_text(revised.into());
            app.window.invoke_draft_edited(revised.into());
            // Asking for pending changes saves the unsaved scene first.
            check(
                app.window.get_desk_state() == DeskState::Dirty,
                "the edit did not dirty the scene",
            )?;
            app.window.invoke_show_pending_changes();
            let patch = app.window.get_pending_changes();
            check(
                app.window.get_desk_state() == DeskState::Clean,
                "pending changes were computed without saving the scene first",
            )?;
            check(
                patch.contains("+She came in on the evening tide. 東京"),
                "the patch lacks the added line",
            )?;
            check(
                patch.contains("-She came in on the tide. 東京"),
                "the patch lacks the removed line",
            )?;
            app.window.invoke_record_checkpoint("evening tide".into());
            let messages: Vec<String> = app
                .window
                .get_checkpoints()
                .iter()
                .map(|row| row.message.to_string())
                .collect();
            check(
                messages == ["evening tide", "first draft"],
                format!("history is {messages:?}"),
            )?;
            Ok(format!(
                "{} lines of patch; history newest first",
                patch.lines().count()
            ))
        },
    ),
    (
        "restoring the first checkpoint opens a copy and leaves this project alone",
        |app, dir| {
            let original = app.window.get_project_path();
            let first = app
                .window
                .get_checkpoints()
                .row_data(1)
                .ok_or("no first checkpoint")?
                .id;
            app.window
                .invoke_restore_checkpoint(first.clone(), "".into());
            check(
                app.window.get_project_path() == original,
                "a restore ran without a destination",
            )?;
            let dest = dir.join("restored.byron");
            let _ = std::fs::remove_dir_all(&dest);
            app.window
                .invoke_restore_checkpoint(first, dest.to_string_lossy().as_ref().into());
            check(
                app.window.get_project_path() != original,
                format!(
                    "the restore did not switch projects: {}",
                    app.window.get_checkpoint_error()
                ),
            )?;
            let restored = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(restored);
            check(
                app.window.get_draft_text() == "She came in on the tide. 東京",
                format!("the copy shows {:?}", app.window.get_draft_text()),
            )?;
            app.window.invoke_open_project(original.clone());
            check(
                app.window.get_project_path() == original,
                "could not return to the original project",
            )?;
            let id = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(id);
            check(
                app.window.get_draft_text() == "She came in on the evening tide. 東京",
                "the original project changed",
            )?;
            check(
                app.window.get_checkpoints().row_count() == 2,
                "the original lost its history",
            )?;
            Ok("copy holds the old text; original untouched".into())
        },
    ),
    (
        "Kits: 'through scene' previews and exports all of that scene and nothing after",
        |app, dir| {
            press(app, slint::platform::Key::Control, Some('3'));
            check(app.window.get_view() == "kits", "Ctrl+3 did not show Kits")?;
            let out = dir.join("kit-1");
            let _ = std::fs::remove_dir_all(&out);
            let out_arg: SharedString = out.to_string_lossy().as_ref().into();

            // The scene's own number as an exact bound contains none of it;
            // the preview says so in red before anything is exported.
            app.window.set_kit_bound_mode("exact".into());
            app.window.set_kit_upto("1.1.1".into());
            app.window.invoke_kit_bound_changed();
            check(
                app.window.get_kit_preview_problem(),
                "an exact bound of 1.1.1 was not flagged as empty",
            )?;
            check(
                app.window.get_kit_preview().contains("0 of 2 scenes"),
                format!("preview: {}", app.window.get_kit_preview()),
            )?;

            app.window.set_kit_bound_mode("scene".into());
            app.window.set_kit_bound_scene(scene_id(app, "Arrival")?);
            app.window.invoke_kit_bound_changed();
            let preview = app.window.get_kit_preview();
            check(
                !app.window.get_kit_preview_problem(),
                format!("preview flagged: {preview}"),
            )?;
            check(
                preview.contains("through scene 1.1.1 (Arrival)")
                    && preview.contains("1 of 2 scenes"),
                format!("preview: {preview}"),
            )?;
            app.window
                .invoke_export_kit("translator".into(), "scene".into(), out_arg);
            check(
                app.window.get_kit_error() == "",
                format!("export failed: {}", app.window.get_kit_error()),
            )?;
            check(out.join("kit.json").is_file(), "kit.json was not written")?;
            check(
                out.join("glossary.tbx").is_file(),
                "glossary.tbx was not written",
            )?;
            let scene1 = std::fs::read_to_string(out.join("prose/book-01/ch-000001/scene-0001.md"))
                .map_err(|e| format!("the scene inside the bound is missing: {e}"))?;
            check(
                scene1.contains("She came in on the evening tide. 東京"),
                "the scene inside the bound lacks its prose",
            )?;
            check(
                !out.join("prose/book-01/ch-000001/scene-0002.md").exists(),
                "a scene past the bound was exported",
            )?;
            Ok(preview.to_string())
        },
    ),
    (
        "Kits: a second kit after an edit differs by exactly that scene",
        |app, dir| {
            let id = scene_id(app, "Arrival")?;
            app.window.invoke_select_scene(id);
            let revised = "She came in on the morning tide. 東京";
            app.window.set_draft_text(revised.into());
            app.window.invoke_draft_edited(revised.into());
            let (first, second) = (dir.join("kit-1"), dir.join("kit-2"));
            let _ = std::fs::remove_dir_all(&second);
            app.window.invoke_export_kit(
                "translator".into(),
                "scene".into(),
                second.to_string_lossy().as_ref().into(),
            );
            check(
                app.window.get_desk_state() == DeskState::Clean,
                "the export did not save the unsaved scene first",
            )?;
            app.window.invoke_diff_kits(
                first.to_string_lossy().as_ref().into(),
                first.to_string_lossy().as_ref().into(),
            );
            check(
                app.window.get_diff_loaded() && app.window.get_diff_entries().row_count() == 0,
                "a kit differs from itself",
            )?;
            app.window.invoke_diff_kits(
                first.to_string_lossy().as_ref().into(),
                second.to_string_lossy().as_ref().into(),
            );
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
            Ok(entries.join("; "))
        },
    ),
    ("Publishing writes Markdown, HTML and DOCX", |app, dir| {
        for (format, file) in [
            ("markdown", ""),
            ("html", "manuscript.html"),
            ("docx", "manuscript.docx"),
        ] {
            let out = dir.join(format!("published-{format}"));
            let _ = std::fs::remove_dir_all(&out);
            app.window
                .invoke_publish(format.into(), out.to_string_lossy().as_ref().into());
            check(
                app.window.get_kit_error() == "",
                format!("{format}: {}", app.window.get_kit_error()),
            )?;
            check(out.is_dir(), format!("{format}: nothing was written"))?;
            if !file.is_empty() {
                check(
                    out.join(file).is_file(),
                    format!("{format}: {file} is missing"),
                )?;
            }
        }
        let html = std::fs::read_to_string(dir.join("published-html/manuscript.html"))
            .map_err(|e| e.to_string())?;
        check(
            html.contains("She came in on the morning tide. 東京"),
            "the HTML lacks the saved scene",
        )?;
        let docx =
            std::fs::read(dir.join("published-docx/manuscript.docx")).map_err(|e| e.to_string())?;
        check(docx.starts_with(b"PK"), "the DOCX is not a zip")?;
        Ok(format!(
            "html {} bytes, docx {} bytes",
            html.len(),
            docx.len()
        ))
    }),
    (
        "Canon: a reference project with a cited fact",
        |app, dir| {
            let path = dir.join("canon.byron");
            let _ = std::fs::remove_dir_all(&path);
            let _ = std::fs::remove_dir_all(dir.join("fix.byron"));
            app.window.invoke_create_project(
                path.to_string_lossy().as_ref().into(),
                "The Source".into(),
                "reference".into(),
            );
            check(
                app.window.get_project_kind() == "Reference canon",
                format!("project is {}", app.window.get_project_kind()),
            )?;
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
            app.window.set_fact_predicate("rank".into());
            app.window.set_fact_object("cadet".into());
            app.window.set_fact_from("chapter one".into());
            app.window.invoke_save_fact();
            check(
                app.window.get_canon_error().starts_with("True from:"),
                format!(
                    "a bad position was accepted: {:?}",
                    app.window.get_canon_error()
                ),
            )?;
            check(
                app.window.get_fact_object() == "cadet",
                "the form lost its input on a refused save",
            )?;
            app.window.set_fact_from("1.1.1".into());
            app.window
                .set_fact_note("Book 1, ch. 1, p. 12: “Cadet Mira reporting.”".into());
            app.window.set_fact_source("Book 1".into());
            app.window.invoke_save_fact();
            check(
                app.window.get_canon_error() == "",
                format!("fact refused: {}", app.window.get_canon_error()),
            )?;
            let row = app.window.get_facts().row_data(0).ok_or("no fact row")?;
            check(
                row.statement == "Mira · rank · cadet",
                format!("row is {:?}", row.statement),
            )?;
            check(
                row.note == "Book 1, ch. 1, p. 12: “Cadet Mira reporting.”",
                "the citation is not shown exactly",
            )?;
            check(
                row.detail.contains("imported from Book 1"),
                format!("detail is {:?}", row.detail),
            )?;
            Ok(format!("{} ({})", row.statement, row.detail))
        },
    ),
    (
        "Fork as fix-it: the fork remembers its source and the source is untouched",
        |app, dir| {
            let source = app.window.get_project_path();
            let fork = dir.join("fix.byron");
            check(
                !app.window.get_is_fix_it(),
                "a reference project claims to be a fix-it",
            )?;
            app.window
                .invoke_fork_project(fork.to_string_lossy().as_ref().into(), "The Fix".into());
            check(
                app.window.get_canon_error() == "",
                format!("fork failed: {}", app.window.get_canon_error()),
            )?;
            check(
                app.window.get_is_fix_it(),
                "the fork is not a fix-it project",
            )?;
            check(
                app.window.get_project_kind() == "Fix-it fiction",
                "wrong kind after the fork",
            )?;
            check(
                app.window.get_project_path() != source,
                "still in the source project",
            )?;
            check(
                app.window.get_facts().row_count() == 1,
                "the fork did not copy the canon",
            )?;
            app.window.invoke_compare_divergences();
            check(
                app.window.get_divergence_error() == "",
                format!("compare failed: {}", app.window.get_divergence_error()),
            )?;
            let row = app
                .window
                .get_divergences()
                .row_data(0)
                .ok_or("no comparison row")?;
            check(
                row.kind == "Unchanged",
                format!("a fresh fork differs: {}", row.kind),
            )?;
            check(
                app.window.get_reference_title() == "The Source",
                "the reference is not named",
            )?;
            Ok(format!("fix-it of {}", app.window.get_reference_title()))
        },
    ),
    (
        "Divergence review: a changed fact is shown against its source and decided with a reason",
        |app, _| {
            let id = app.window.get_facts().row_data(0).ok_or("no fact")?.id;
            app.window.invoke_edit_fact(id.clone());
            check(
                app.window.get_fact_id() == id && app.window.get_fact_object() == "cadet",
                "the fact did not load into the form",
            )?;
            app.window.set_fact_object("captain".into());
            app.window.set_fact_note("my change".into());
            app.window.invoke_save_fact();
            check(
                app.window.get_canon_error() == "",
                format!("edit refused: {}", app.window.get_canon_error()),
            )?;
            check(
                app.window.get_facts().row_count() == 1,
                "the edit created a second fact",
            )?;
            app.window.invoke_compare_divergences();
            let row = app
                .window
                .get_divergences()
                .row_data(0)
                .ok_or("no comparison row")?;
            check(row.kind == "Changed", format!("kind is {}", row.kind))?;
            check(
                row.source == "Mira · rank · cadet" && row.working == "Mira · rank · captain",
                format!("sides: {} / {}", row.source, row.working),
            )?;
            check(
                row.source_note == "Book 1, ch. 1, p. 12: “Cadet Mira reporting.”",
                "the source citation is not shown",
            )?;
            app.window.set_divergence_fact(id.clone());
            app.window.set_divergence_reason("  ".into());
            app.window.invoke_decide_divergence(
                id.clone(),
                true,
                app.window.get_divergence_reason(),
            );
            check(
                app.window
                    .get_divergences()
                    .row_data(0)
                    .ok_or("no row")?
                    .decision
                    .is_empty(),
                "a decision was recorded without a reason",
            )?;
            app.window
                .set_divergence_reason("The premise of the fix-it.".into());
            app.window
                .invoke_decide_divergence(id, true, app.window.get_divergence_reason());
            let row = app.window.get_divergences().row_data(0).ok_or("no row")?;
            check(
                row.decision == "Intentional: The premise of the fix-it." && !row.stale,
                format!("decision is {:?}", row.decision),
            )?;
            Ok(format!(
                "{} -> {}; {}",
                row.source, row.working, row.decision
            ))
        },
    ),
    (
        "Translator returns: a note written from the exported kit comes back, is checked against the canon and decided",
        |app, dir| {
            // The author exports a kit of the fix-it project.
            let kit_dir = dir.join("fix-kit");
            let _ = std::fs::remove_dir_all(&kit_dir);
            app.window.set_kit_bound_mode("chapter".into());
            app.window.set_kit_bound_chapter("1".into());
            app.window.invoke_kit_bound_changed();
            app.window.invoke_export_kit(
                "translator".into(),
                "chapter".into(),
                kit_dir.to_string_lossy().as_ref().into(),
            );
            check(
                app.window.get_kit_error() == "",
                format!("export failed: {}", app.window.get_kit_error()),
            )?;

            // The translator's side, with nothing but the kit folder: the
            // same reader and writer Housecat uses.
            let kit = byron_formats::read_kit(&kit_dir).map_err(|e| format!("{e:#}"))?;
            let fact = kit.facts.first().ok_or("the kit has no fact")?;
            check(
                fact.note.is_empty(),
                "the author's citation left in the kit",
            )?;
            let returns = dir.join("returns.jsonl");
            byron_formats::returns::write_translator_notes(
                &returns,
                &[byron_formats::returns::TranslatorNoteRow::for_fact(
                    "hc-selftest-1",
                    fact,
                    "Captain already in chapter 1? 艦長?",
                )],
            )
            .map_err(|e| format!("{e:#}"))?;

            // Back on the author's side.
            press(app, slint::platform::Key::Control, Some('5'));
            check(
                app.window.get_view() == "returns",
                "Ctrl+5 did not show translator returns",
            )?;
            app.window
                .set_returns_path(dir.join("missing.jsonl").to_string_lossy().as_ref().into());
            app.window
                .invoke_import_returns(app.window.get_returns_path());
            check(
                app.window.get_returns_error() != "",
                "a missing file was not reported",
            )?;
            check(
                app.window.get_return_notes().row_count() == 0,
                "a failed import added notes",
            )?;
            app.window
                .set_returns_path(returns.to_string_lossy().as_ref().into());
            app.window
                .invoke_import_returns(app.window.get_returns_path());
            check(
                app.window.get_returns_error() == "",
                format!("import failed: {}", app.window.get_returns_error()),
            )?;
            let row = app
                .window
                .get_return_notes()
                .row_data(0)
                .ok_or("no note row")?;
            check(
                row.note == "Captain already in chapter 1? 艦長?",
                format!("note text is {:?}", row.note),
            )?;
            check(
                row.target == "Fact: Mira · rank",
                format!("target is {:?}", row.target),
            )?;
            check(
                row.status == "Matches what the translator saw" && !row.problem,
                format!("status is {:?}", row.status),
            )?;
            check(
                row.decision.is_empty() && app.window.get_return_pending() == 1,
                "the note did not arrive pending",
            )?;
            check(
                app.window.get_facts().row_count() == 1,
                "importing notes changed the canon",
            )?;

            app.window.set_return_selected(row.id.clone());
            app.window.invoke_decide_return(row.id, true);
            let row = app
                .window
                .get_return_notes()
                .row_data(0)
                .ok_or("the decided note vanished")?;
            check(
                row.decision == "Resolved" && app.window.get_return_pending() == 0,
                format!("decision is {:?}", row.decision),
            )?;
            Ok(format!(
                "{}: {} ({}), {}",
                row.target, row.note, row.status, row.decision
            ))
        },
    ),
];

fn screenshot(app: &App, dir: &Path, name: &str) -> Result<(), String> {
    let snapshot = app
        .window
        .window()
        .take_snapshot()
        .map_err(|error| error.to_string())?;
    let file = std::fs::File::create(dir.join(format!("{name}.png")))
        .map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        snapshot.width(),
        snapshot.height(),
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(snapshot.as_bytes()))
        .map_err(|error| error.to_string())
}

pub fn run(app: Rc<App>, dir: String, outcome: Rc<RefCell<Option<bool>>>) {
    let dir = PathBuf::from(dir);
    if project_dir(&dir).exists() {
        let _ = std::fs::remove_dir_all(project_dir(&dir));
    }
    let _ = std::fs::remove_dir_all(dir.join("restored.byron"));
    let _ = std::fs::remove_dir_all(dir.join("journal"));
    std::fs::create_dir_all(&dir).expect("create the self-test directory");

    let lines = Rc::new(RefCell::new(vec![format!(
        "byron-studio self-test, {} steps",
        STEPS.len()
    )]));
    let next = Rc::new(RefCell::new(0usize));
    let failed = Rc::new(RefCell::new(0usize));
    let timer = Rc::new(Timer::default());
    let handle = timer.clone();
    // Longer than the journal debounce, so a step sees the previous step's
    // journal write.
    timer.start(TimerMode::Repeated, Duration::from_millis(450), move || {
        let index = *next.borrow();
        if index < STEPS.len() {
            let (name, step) = STEPS[index];
            let line = match step(&app, &dir) {
                Ok(detail) => format!("ok    {:>2}. {name}: {detail}", index + 1),
                Err(error) => {
                    *failed.borrow_mut() += 1;
                    format!("FAIL  {:>2}. {name}: {error}", index + 1)
                }
            };
            println!("{line}");
            lines.borrow_mut().push(line);
            if let Err(error) = screenshot(&app, &dir, &format!("{:02}", index + 1)) {
                lines
                    .borrow_mut()
                    .push(format!("      screenshot failed: {error}"));
            }
            *next.borrow_mut() += 1;
            return;
        }
        handle.stop();
        let failures = *failed.borrow();
        lines.borrow_mut().push(format!(
            "{} of {} steps passed",
            STEPS.len() - failures,
            STEPS.len()
        ));
        let _ = std::fs::write(dir.join("report.txt"), lines.borrow().join("\n") + "\n");
        *outcome.borrow_mut() = Some(failures == 0);
        // Nothing is left unsaved by the last step, so the window may close.
        let _ = slint::quit_event_loop();
    });
}

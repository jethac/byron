//! `--selftest <dir>`: the real window, driven through Byron's critical
//! user journeys against a scratch project.
//!
//! Each step belongs to one or more journeys from the CUJ list (`B-01`
//! "Start a new project", `B-10` "Add a scene and write it", and so on; see
//! [`JOURNEYS`]). A journey passes when every one of its steps passes. The
//! report lists the steps and then the journeys.
//!
//! It is not a substitute for a person using the app. It proves that the
//! built binary starts, that the window's callbacks reach the workspace,
//! that keys typed into the editor arrive as text, and that what the window
//! shows afterwards is what is on disk. Steps run on a timer so the window
//! renders between them; each writes a line to `report.txt`, and
//! screenshots are saved beside it. Events are injected into this process's
//! own window, so it needs no input lock and types into nothing else. All
//! data, the draft journal included, lives under `<dir>`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use byron_app::recovery;
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model, SharedString, Timer, TimerMode};

use crate::{
    App, DeskState, EditorMark, FindingView, HereRow, MapSharedScene, MapSpan, MapSpanStyle,
    MapThread, MarkStyle, VoiceRow,
};

/// Prose with the things that have gone wrong before: leading and trailing
/// whitespace, a blank line, CJK, an emoji outside the BMP.
/// Two chapter files as a writer would have them: `#` headings start
/// scenes, with CJK, an emoji and trailing whitespace in the prose.
const MD_CHAPTER_1: &str = "# Arrival

She came in on the tide.

# The quay

Nobody met her. 🌊
";
const MD_CHAPTER_2: &str = "# 港

「ミラ艦長、ブリッジへ」

  Indented line.  
";
/// The scene texts those files must produce. The heading becomes the title
/// and the text is everything under it, without the blank lines around it;
/// inside, every character is kept, the trailing spaces included.
const MD_SCENE_TEXTS: [&str; 3] = [
    "She came in on the tide.",
    "Nobody met her. 🌊",
    "「ミラ艦長、ブリッジへ」

  Indented line.  ",
];

const UNICODE_SCENE: &str = "  The harbour — 東京の港 🌊\n\nSecond paragraph.  ";

/// A step that fails with this prefix is tried again on the next tick, up
/// to [`MAX_WAITS`] times, before it counts as failed.
pub(crate) const WAIT: &str = "WAIT: ";
pub(crate) const MAX_WAITS: usize = 10;

pub(crate) type Step = (&'static str, fn(&App, &Path) -> Result<String, String>);

pub(crate) fn check(condition: bool, what: impl Into<String>) -> Result<(), String> {
    if condition { Ok(()) } else { Err(what.into()) }
}

pub(crate) fn type_text(app: &App, text: &str) {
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

pub(crate) fn press(app: &App, key: slint::platform::Key, then: Option<char>) {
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

/// The markers drawn on the Desk, without the early-name underlines.
fn marker_marks(app: &App) -> Vec<EditorMark> {
    app.window
        .get_scene_marks()
        .iter()
        .filter(|m| m.style != MarkStyle::Squiggle)
        .collect()
}

pub(crate) fn scene_id(app: &App, title: &str) -> Result<SharedString, String> {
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

/// The journeys each step of [`STEPS`] belongs to, in the same order.
const JOURNEYS: &[&[&str]] = &[
    &["B-01"],                 //  1 launcher shown
    &["B-01"],                 //  2 create a project
    &["B-10"],                 //  3 scene at position zero refused
    &["B-10"],                 //  4 add scenes, reading order
    &["B-10"],                 //  5 type with real key events
    &["B-13"],                 //  6 draft reaches the journal
    &["B-12"],                 //  7 switching asks; keep
    &["B-10", "B-48"],         //  8 Ctrl+S
    &["B-02", "B-10"],         //  9 Unicode save, close, reopen
    &["B-12"],                 // 10 discard and switch
    &["B-40"],                 // 11 first checkpoint
    &["B-40"],                 // 12 pending changes
    &["B-41"],                 // 13 restore as a copy
    &["B-42"],                 // 14 kit through a scene
    &["B-43"],                 // 15 kit diff
    &["B-45"],                 // 16 publish
    &["B-20"],                 // 17 canon with citations
    &["B-27"],                 // 18 fix-it fork
    &["B-28"],                 // 19 divergence review
    &["B-44"],                 // 20 translator returns
    &["B-03"],                 // 21 close asks: keep
    &["B-03"],                 // 22 close: discard
    &["B-03"],                 // 23 close: save
    &["B-04"],                 // 24 Markdown chapters in
    &["B-46"],                 // 25 author archive to another machine
    &["B-46"],                 // 26 scoped kit refused as a project move
    &["A-01", "A-06"],         // 27 an action's form previews, then runs
    &["A-01"],                 // 28 Ctrl+K opens the palette
    &["A-01"],                 // 29 the palette finds an action by typing
    &["A-01", "B-35"],         // 30 the palette runs the continuity check
    &["A-02", "A-03"],         // 31 `byron do` returns the same result
    &["B-29"],                 // 32 Ledger: catch an idea
    &["B-29"],                 // 33 Ledger: promote it to a thread
    &["B-30"],                 // 34 Ledger: overdue at a glance, as the check says
    &["B-30"],                 // 35 Ledger: paid, dropped, reopened
    &["B-30"],                 // 36 Ledger: edit a thread and who it concerns
    &["B-16"],                 // 37 mark a selection made with the keyboard
    &["B-31"],                 // 38 a rewrite makes the marker wait; reattach it
    &["B-31"],                 // 39 a second rewrite; let it go
    &["B-18"],                 // 40 Ctrl+7 opens the notebook mid-sentence
    &["B-18"],                 // 41 type a note, Enter; the draft is untouched
    &["B-21"],                 // 42 names the reader learns, with where
    &["B-22"],                 // 43 what a reader knows before and after the reveal
    &["B-20"],                 // 44 a taken name asks before adding a namesake
    &["B-20"],                 // 45 the whole fact: entity value, end, date, confidence, who knows
    &["B-32"],                 // 46 Map: Ctrl+8, an act and a scene under it, with links
    &["B-32"],                 // 47 Map: edit keeps the links; a bad span is refused
    &["B-17"],                 // 48 Desk: covering plan nodes above the editor
    &["B-35"],                 // 49 Ctrl+9: findings by severity, evidence, stable
    &["B-34"],                 // 50 voice phases from the palette, span and card
    &["B-15"],                 // 51 an early name is underlined as it is typed
    &["B-14"],                 // 52 the sidebar: who is here, as the reader knows them
    &["B-47"],                 // 53 settings: theme, a provider, its key, a role
    &["B-37"],                 // 54 Assist: a stand-in model bound to ask, critic, extractor
    &["B-38", "B-23"],         // 55 Assist: a question previewed item by item, nothing sent
    &["B-23"],                 // 56 Assist: sent; the answer kept in the notebook
    &["B-39"],                 // 57 Assist: the saved scene critiqued; nothing written
    &["B-24"],                 // 58 Assist: a suggested fact accepted as proposed
    &["B-33"],                 // 59 Story Lines: threads across chapters, quiet and shared
    &["B-49"],                 // 60 Story Lines to the other screen, selection shared
    &["B-20", "B-21"],         // 61 Canon: an entity renamed with notes; a name gets an end
    &["B-10", "B-16", "B-30"], // 62 book 2; a marker linked to a thread and a fact; paid at the Desk
    &["B-02", "B-47"],         // 63 the project and the theme are kept for next launch
    &["B-13"],                 // 64 after a crash the project says which scene has a draft
    &["B-09"], // 65 Series Overview dashboard reflects position, counts and checkpoint
    &["B-11"], // 66 New chapter creates next chapter scene and opens it on the Desk
    &["B-36", "B-35"], // 67 Unified Queue surfaces items and toggles checker rules live
    &["B-42", "B-46"], // 68 Kits Obsidian Vault exports a scoped reader vault cleanly
    &["B-38", "B-39"], // 69 Assist exclude_items drops excluded items & Rewrite previews cleanly
    &["B-50"], // 70 Studio Sync exports/merges shared canon without private notebooks
];

/// One line per journey, for the report and the docs.
const JOURNEY_NAMES: &[(&str, &str)] = &[
    ("B-01", "Start a new project"),
    ("B-02", "Reopen my project"),
    ("B-03", "Close without losing work"),
    ("B-04", "Bring in my Markdown chapters"),
    ("B-09", "Series overview dashboard"),
    ("B-10", "Add a scene and write it"),
    ("B-11", "Start a new chapter"),
    ("B-12", "Switch scenes without losing a draft"),
    ("B-13", "Recover what I was typing after a crash"),
    ("B-16", "Mark a selection"),
    ("B-18", "Drop an idea in the notebook"),
    ("B-20", "Record source canon with citations"),
    ("B-21", "Names the reader learns over time"),
    ("B-22", "What did the reader know at chapter N"),
    ("B-27", "Fork the reference into my fix-it"),
    ("B-28", "Record my intentional divergences"),
    ("B-40", "Checkpoint and see what changed"),
    ("B-41", "Restore a checkpoint as a copy"),
    ("B-42", "Send my translator a kit through chapter N"),
    ("B-43", "Show what changed since the last kit"),
    ("B-44", "Bring my translator's notes back"),
    ("B-45", "Publish the manuscript"),
    ("B-46", "Move my project between machines"),
    ("B-47", "Settings and theme"),
    ("B-48", "Keyboard, Japanese input and screen reader"),
    ("B-49", "Dock panels across two screens"),
    ("B-23", "Ask the canon a question"),
    ("B-24", "Review extraction proposals"),
    ("B-37", "Set up models per role"),
    ("B-38", "See what the model will be sent"),
    ("B-39", "Continue, rewrite or critique with a model"),
    ("B-14", "Canon at my cursor"),
    ("B-15", "Warn me when a name comes too early"),
    ("B-17", "Plan context on the Desk"),
    ("B-32", "Plan top-down"),
    ("B-33", "See the whole story as lines (Story Lines map)"),
    ("B-34", "Define a character's voice phases"),
    ("B-29", "Catch ideas and promote them to threads"),
    ("B-30", "Track my promises"),
    ("B-31", "Reattach markers after I change the prose"),
    ("B-35", "Run the continuity check"),
    (
        "B-36",
        "Triage findings, waiting markers, returns and proposals in Queue",
    ),
    ("A-01", "Do anything from the keyboard"),
    ("A-02", "Script a whole job from the command line"),
    ("A-03", "Let an agent work through MCP"),
    ("A-06", "Preview before an agent changes anything"),
    (
        "B-50",
        "Share canon between writers without sharing notebooks",
    ),
];

/// A stand-in for an OpenAI-compatible model on a loopback port, so the
/// Assist steps make real HTTP requests and no live call. It records every
/// request body; an extraction is answered with a fact about the character
/// named in the request's entity list.
struct StandIn {
    base_url: String,
    bodies: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

fn stand_in() -> &'static StandIn {
    static STAND_IN: std::sync::OnceLock<StandIn> = std::sync::OnceLock::new();
    STAND_IN.get_or_init(|| {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the stand-in model");
        let base_url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&bodies);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    head.push(byte[0]);
                }
                let length: usize = String::from_utf8_lossy(&head)
                    .to_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().to_string()))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; length];
                let _ = stream.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).into_owned();
                let content = if body.contains("Extract canon facts") {
                    // `- id: ent_x · kind: character · name: Mira`
                    let id = body
                        .split("- id: ")
                        .skip(1)
                        .find(|rest| rest.contains("kind: character"))
                        .and_then(|rest| rest.split_whitespace().next())
                        .unwrap_or("ent_unknown")
                        .to_string();
                    serde_json::json!({"facts": [{
                        "subject": id,
                        "predicate": "keeps_watch_on",
                        "object": {"literal": "the bridge"},
                        "true_from": "1.1.1",
                        "revealed_at": "1.1.1"
                    }]})
                    .to_string()
                } else if body.contains("Critique this scene") {
                    "SELFTEST-CRITIQUE Tighten the second paragraph.".to_string()
                } else {
                    "SELFTEST-ANSWER She is a cadet [1].".to_string()
                };
                seen.lock().expect("bodies").push(body);
                let answer = serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": content}}],
                    "model": "standin-model",
                })
                .to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        StandIn { base_url, bodies }
    })
}

fn stand_in_bodies() -> Vec<String> {
    stand_in().bodies.lock().expect("bodies").clone()
}

/// Show Assist as Ctrl+Shift+A does.
fn show_assist(app: &App) {
    if app.window.get_view() != "assist" {
        for (pressed, text) in [
            (true, SharedString::from(slint::platform::Key::Control)),
            (true, SharedString::from(slint::platform::Key::Shift)),
            (true, SharedString::from("A")),
            (false, SharedString::from("A")),
            (false, SharedString::from(slint::platform::Key::Shift)),
            (false, SharedString::from(slint::platform::Key::Control)),
        ] {
            let event = if pressed {
                WindowEvent::KeyPressed { text }
            } else {
                WindowEvent::KeyReleased { text }
            };
            app.window.window().dispatch_event(event);
        }
    }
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
            app.window.get_scene_error() == "Book, chapter and scene numbers start at 1",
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
            if journaled.is_none() {
                // The debounce has not fired yet (a loaded machine); ask the
                // runner to try this step again on the next tick.
                return Err(format!("{WAIT}journal holds nothing yet"));
            }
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
                app.window
                    .get_canon_error()
                    .contains("`true_from` is not a position"),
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
    (
        "closing with unsaved prose asks; Keep editing closes nothing",
        |app, dir| {
            app.window
                .invoke_open_project(project_dir(dir).to_string_lossy().as_ref().into());
            check(
                app.window.get_project_open(),
                format!(
                    "could not reopen the scratch project: {}",
                    app.window.get_launcher_error()
                ),
            )?;
            let id = scene_id(app, "Harbour")?;
            app.window.invoke_select_scene(id);
            app.window.invoke_focus_editor();
            type_text(app, "!");
            check(
                app.window.get_desk_state() == DeskState::Dirty,
                "typing did not dirty the scene",
            )?;
            app.window.invoke_close_project();
            check(
                app.window.get_pending_close() == "project",
                "closing did not ask",
            )?;
            check(
                app.window.get_project_open(),
                "the project closed without an answer",
            )?;
            check(
                app.window.get_view() == "desk",
                "the question is not in view",
            )?;
            app.window.invoke_resolve_close("keep".into());
            check(
                app.window.get_pending_close() == "" && app.window.get_project_open(),
                "Keep editing closed something",
            )?;
            let draft = app.window.get_draft_text();
            check(
                draft.contains('!') && draft.len() == UNICODE_SCENE.len() + 1,
                "the draft changed",
            )?;
            Ok("asked; kept editing".into())
        },
    ),
    (
        "Discard and close leaves the saved text and offers nothing back",
        |app, dir| {
            app.window.invoke_close_project();
            check(
                app.window.get_pending_close() == "project",
                "closing did not ask",
            )?;
            app.window.invoke_resolve_close("discard".into());
            check(!app.window.get_project_open(), "the project did not close")?;
            app.window
                .invoke_open_project(project_dir(dir).to_string_lossy().as_ref().into());
            let id = scene_id(app, "Harbour")?;
            app.window.invoke_select_scene(id);
            check(
                app.window.get_draft_text() == UNICODE_SCENE,
                format!("saved text is {:?}", app.window.get_draft_text()),
            )?;
            check(
                !app.window.get_recovery_offered(),
                "a discarded draft was offered back",
            )?;
            Ok("closed; saved text intact".into())
        },
    ),
    ("Save and close keeps what was typed", |app, dir| {
        app.window.invoke_focus_editor();
        type_text(app, "?");
        app.window.invoke_close_project();
        check(
            app.window.get_pending_close() == "project",
            "closing did not ask",
        )?;
        app.window.invoke_resolve_close("save".into());
        check(!app.window.get_project_open(), "the project did not close")?;
        app.window
            .invoke_open_project(project_dir(dir).to_string_lossy().as_ref().into());
        let id = scene_id(app, "Harbour")?;
        app.window.invoke_select_scene(id);
        let saved = app.window.get_draft_text();
        check(
            saved.contains('?')
                && saved.len() == UNICODE_SCENE.len() + 1
                && saved.replacen('?', "", 1) == UNICODE_SCENE,
            format!("after Save and close the scene is {saved:?}"),
        )?;
        check(
            app.window.get_desk_state() == DeskState::Clean,
            "the reopened scene is not clean",
        )?;
        Ok("closed; typed text saved".into())
    }),
    (
        "Markdown chapters come in as positioned scenes with their text exact",
        |app, dir| {
            let chapters = dir.join("chapters");
            let _ = std::fs::remove_dir_all(&chapters);
            std::fs::create_dir_all(&chapters).map_err(|e| e.to_string())?;
            std::fs::write(chapters.join("01-arrival.md"), MD_CHAPTER_1)
                .map_err(|e| e.to_string())?;
            std::fs::write(chapters.join("02-harbour.md"), MD_CHAPTER_2)
                .map_err(|e| e.to_string())?;
            std::fs::write(chapters.join("notes.txt"), "not a chapter")
                .map_err(|e| e.to_string())?;
            let project = dir.join("imported.byron");
            let _ = std::fs::remove_dir_all(&project);
            app.window.invoke_create_project(
                project.to_string_lossy().as_ref().into(),
                "Imported".into(),
                "original".into(),
            );
            check(
                app.window.get_project_open() && app.window.get_scenes().row_count() == 0,
                "the new project is not empty",
            )?;
            app.window
                .invoke_import_kit(chapters.to_string_lossy().as_ref().into(), true);
            check(
                app.window.get_kit_error() == "",
                format!("import failed: {}", app.window.get_kit_error()),
            )?;
            let listed: Vec<String> = app
                .window
                .get_scenes()
                .iter()
                .map(|row| format!("{} {}", row.position, row.title))
                .collect();
            check(
                listed == ["1.1.1 Arrival", "1.1.2 The quay", "1.2.1 港"],
                format!("scenes are {listed:?}"),
            )?;
            let texts: Vec<String> = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .map(|s| s.text.clone())
                .collect();
            check(
                texts == MD_SCENE_TEXTS,
                format!("scene texts are {texts:?}"),
            )?;
            Ok(listed.join(", "))
        },
    ),
    (
        "an Author archive carries the whole project to another machine",
        |app, dir| {
            // The project with canon: the fix-it fork from the earlier steps.
            app.window
                .invoke_open_project(dir.join("fix.byron").to_string_lossy().as_ref().into());
            check(
                app.window.get_project_open(),
                format!(
                    "could not open the fix-it project: {}",
                    app.window.get_launcher_error()
                ),
            )?;
            app.window
                .invoke_create_scene("Bridge".into(), "1".into(), "1".into());
            let id = scene_id(app, "Bridge")?;
            app.window.invoke_select_scene(id);
            app.window.set_draft_text(UNICODE_SCENE.into());
            app.window.invoke_draft_edited(UNICODE_SCENE.into());
            app.window.invoke_save();
            let fact_before = app
                .window
                .get_facts()
                .row_data(0)
                .ok_or("the project has no fact")?;
            let archive = dir.join("archive");
            let _ = std::fs::remove_dir_all(&archive);
            app.window.invoke_export_kit(
                "author".into(),
                "scene".into(),
                archive.to_string_lossy().as_ref().into(),
            );
            check(
                app.window.get_kit_error() == "",
                format!("archive export failed: {}", app.window.get_kit_error()),
            )?;
            check(
                !archive.join("kit.json").exists(),
                "an Author archive was written as a kit",
            )?;

            // "The other machine": a fresh, empty project.
            let moved = dir.join("moved.byron");
            let _ = std::fs::remove_dir_all(&moved);
            app.window.invoke_create_project(
                moved.to_string_lossy().as_ref().into(),
                "Moved".into(),
                "original".into(),
            );
            app.window
                .invoke_import_kit(archive.to_string_lossy().as_ref().into(), false);
            check(
                app.window.get_kit_error() == "",
                format!("archive import failed: {}", app.window.get_kit_error()),
            )?;
            let id = scene_id(app, "Bridge")?;
            app.window.invoke_select_scene(id);
            check(
                app.window.get_draft_text() == UNICODE_SCENE,
                format!("prose after the move is {:?}", app.window.get_draft_text()),
            )?;
            let fact_after = app
                .window
                .get_facts()
                .row_data(0)
                .ok_or("the canon did not arrive")?;
            check(
                fact_after.id == fact_before.id
                    && fact_after.statement == fact_before.statement
                    && fact_after.note == fact_before.note,
                format!(
                    "fact after the move: {} / {:?}",
                    fact_after.statement, fact_after.note
                ),
            )?;
            Ok(format!(
                "{} and its prose arrived intact",
                fact_after.statement
            ))
        },
    ),
    (
        "a scoped kit is refused as a way to move a project",
        |app, dir| {
            // kit-1 is the Translator kit exported earlier. It holds clipped
            // prose and gated canon, so merging it into a project is refused.
            let before: Vec<String> = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .map(|s| s.text.clone())
                .collect();
            app.window
                .invoke_import_kit(dir.join("kit-1").to_string_lossy().as_ref().into(), false);
            let error = app.window.get_kit_error();
            check(
                error.contains("Cannot merge a scoped kit into an existing author project"),
                format!("the kit was not refused: {error:?}"),
            )?;
            let after: Vec<String> = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .map(|s| s.text.clone())
                .collect();
            check(before == after, "the refused import changed the project")?;
            Ok("refused; project unchanged".into())
        },
    ),
    (
        "an action with parameters previews and then runs from its form",
        |app, _| {
            // The palette entry for an action opens a form built from the
            // registry. Record a name the reader learns late, which the
            // prose already uses: the continuity check must find it.
            let (entity, aliases_before) = {
                let ws = app.workspace.borrow();
                let snapshot = ws.snapshot().ok_or("no project open")?;
                let entity = snapshot.entities.first().ok_or("no entity in canon")?;
                (entity.canonical.clone(), snapshot.aliases.len())
            };
            app.open_action("canon_record_alias");
            check(
                app.window.get_view() == "action"
                    && app.window.get_action_name() == "canon_record_alias",
                "the form did not open",
            )?;
            let fields = app.window.get_action_fields();
            check(
                fields.row_count() == 5,
                "the form does not show the action's parameters",
            )?;
            for (name, value) in [
                ("entity", entity.as_str()),
                ("name", "harbour"),
                ("known_from", "9.9.1"),
            ] {
                let index = fields
                    .iter()
                    .position(|field| field.name == name)
                    .ok_or_else(|| format!("no field {name}"))?;
                app.window
                    .invoke_action_field_edited(index as i32, value.into());
            }
            app.window.invoke_submit_action(true);
            let preview: serde_json::Value = serde_json::from_str(&app.window.get_action_result())
                .map_err(|e| format!("preview is not JSON: {e}"))?;
            check(
                preview["dry_run"] == true && preview["changed"] == true,
                format!("preview said {preview}"),
            )?;
            let aliases = |app: &App| {
                app.workspace
                    .borrow()
                    .snapshot()
                    .map(|s| s.aliases.len())
                    .unwrap_or_default()
            };
            check(
                aliases(app) == aliases_before,
                "the preview recorded the name",
            )?;
            app.window.invoke_submit_action(false);
            check(
                app.window.get_action_error() == "",
                format!("the action failed: {}", app.window.get_action_error()),
            )?;
            check(
                aliases(app) == aliases_before + 1,
                "the name was not recorded",
            )?;
            app.window.invoke_close_action();
            check(
                app.window.get_view() == "desk",
                "closing the form left it up",
            )?;
            Ok(format!("\"harbour\" recorded for {entity} from 9.9.1"))
        },
    ),
    ("Ctrl+K opens the command palette", |app, _| {
        if !app
            .window
            .global::<crate::ShellCommands>()
            .get_palette_open()
        {
            press(app, slint::platform::Key::Control, Some('k'));
        }
        check(
            app.window
                .global::<crate::ShellCommands>()
                .get_palette_open(),
            format!("{WAIT}the palette is not open"),
        )?;
        Ok("palette open".into())
    }),
    (
        "typing in the palette finds an action by its name",
        |app, _| {
            type_text(app, "continuity");
            let commands = app.window.global::<crate::ShellCommands>();
            let matching: Vec<String> = commands
                .get_actions()
                .iter()
                .filter(|action| action.label.to_lowercase().contains("continuity"))
                .map(|action| action.label.to_string())
                .collect();
            check(
                matching == ["Check continuity"],
                format!("palette actions matching: {matching:?}"),
            )?;
            Ok("Check continuity".into())
        },
    ),
    (
        "Enter in the palette runs the continuity check",
        |app, _| {
            if app
                .window
                .global::<crate::ShellCommands>()
                .get_palette_open()
            {
                press(app, slint::platform::Key::DownArrow, None);
                press(app, slint::platform::Key::Return, None);
            }
            check(
                app.window.get_action_name() == "continuity_check" && app.window.get_action_ran(),
                format!(
                    "{WAIT}the action has not run (view {})",
                    app.window.get_view()
                ),
            )?;
            check(
                !app.window
                    .global::<crate::ShellCommands>()
                    .get_palette_open(),
                "the palette stayed open",
            )?;
            check(app.window.get_view() == "action", "the result is not shown")?;
            let result: serde_json::Value = serde_json::from_str(&app.window.get_action_result())
                .map_err(|e| format!("the result is not JSON: {e}"))?;
            let findings = result["findings"].to_string();
            check(
                result["count"].as_u64().unwrap_or_default() >= 1
                    && findings.contains("early_reveal")
                    && findings.contains("harbour"),
                format!("the check did not find the early name: {result}"),
            )?;
            Ok(format!(
                "{} finding(s), early_reveal of \"harbour\"",
                result["count"]
            ))
        },
    ),
    ("`byron do` returns what the palette returned", |app, _| {
        // The same registry action, run by the command line in another
        // process on the same project.
        let cli = std::env::var("BYRON_CLI")
            .map_err(|_| "set BYRON_CLI to the built `byron` command-line binary".to_string())?;
        let project = app
            .workspace
            .borrow()
            .project_path()
            .ok_or("no project open")?
            .to_string();
        let shown: serde_json::Value = serde_json::from_str(&app.window.get_action_result())
            .map_err(|e| format!("the shown result is not JSON: {e}"))?;
        let output = std::process::Command::new(&cli)
            .args(["do", "continuity_check", "--project", &project])
            .output()
            .map_err(|e| format!("could not run {cli}: {e}"))?;
        check(
            output.status.success(),
            format!(
                "byron do failed: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )?;
        let from_cli: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("byron do did not print JSON: {e}"))?;
        check(
            from_cli == shown,
            format!("the command line said {from_cli}, the window shows {shown}"),
        )?;
        // The form stays open: the next step's shortcut is pressed over it.
        Ok(format!("identical: {} finding(s)", from_cli["count"]))
    }),
    (
        "Ledger: an idea is caught with Ctrl+6 and Catch idea",
        |app, _| {
            // Pressed over the form of the action the palette just ran: the
            // form must hold the focus, or the shell gets no keys at all.
            if app.window.get_view() != "ledger" {
                press(app, slint::platform::Key::Control, Some('6'));
            }
            check(
                app.window.get_view() == "ledger",
                format!("{WAIT}Ctrl+6 did not show the Ledger"),
            )?;
            check(
                app.window.get_ledger_rows().row_count() == 0,
                "the Ledger is not empty at the start",
            )?;
            app.window.set_idea_title("The keeper knows".into());
            app.window.set_idea_notes("ask about the lamp".into());
            app.window
                .invoke_catch_idea(app.window.get_idea_title(), app.window.get_idea_notes());
            check(
                app.window.get_ledger_error() == "",
                format!("refused: {}", app.window.get_ledger_error()),
            )?;
            let row = app
                .window
                .get_ledger_rows()
                .row_data(0)
                .ok_or("the idea is not listed")?;
            check(
                row.state == "Idea" && row.r#where == "No place in the story yet",
                format!("the row says {} / {}", row.state, row.r#where),
            )?;
            check(
                app.window.get_idea_title() == "",
                "the field was not cleared for the next idea",
            )?;
            check(
                app.window.get_announce().starts_with("Idea kept. 1 idea"),
                format!("announced: {}", app.window.get_announce()),
            )?;
            Ok(format!(
                "{}; {}",
                row.title,
                app.window.get_ledger_summary()
            ))
        },
    ),
    (
        "Ledger: the idea is promoted to a thread at a position",
        |app, _| {
            let id = app
                .window
                .get_ledger_rows()
                .row_data(0)
                .ok_or("no idea to promote")?
                .id;
            app.window.invoke_select_thread(id.clone());
            check(
                app.window.get_ledger_selected_status() == "idea",
                "selecting the idea did not offer Promote",
            )?;
            // A position that is not one is refused, with what to type.
            app.window
                .invoke_promote_thread(id.clone(), "chapter one".into(), "".into());
            check(
                app.window.get_ledger_error().contains("not a position")
                    && app.window.get_ledger_next().contains("book.chapter.scene"),
                format!(
                    "a bad position gave {:?} / {:?}",
                    app.window.get_ledger_error(),
                    app.window.get_ledger_next()
                ),
            )?;
            app.window.set_thread_position("1.1.1".into());
            app.window.set_thread_gap("1".into());
            app.window.invoke_promote_thread(
                id,
                app.window.get_thread_position(),
                app.window.get_thread_gap(),
            );
            check(
                app.window.get_ledger_error() == "",
                format!("refused: {}", app.window.get_ledger_error()),
            )?;
            let row = app
                .window
                .get_ledger_rows()
                .row_data(0)
                .ok_or("the thread is not listed")?;
            check(
                row.state == "Open" && row.r#where.starts_with("Opens at 1.1.1"),
                format!("the row says {} / {}", row.state, row.r#where),
            )?;
            check(
                app.window.get_ledger_selected_status() == "open",
                "the selected thread does not offer Mark paid",
            )?;
            Ok(format!(
                "{}; {}",
                row.r#where,
                app.window.get_ledger_summary()
            ))
        },
    ),
    (
        "Ledger: three quiet chapters later the thread is overdue, as the check says",
        |app, _| {
            // The story moves on without touching the thread. The chapters
            // are written with the same actions an agent would use.
            for chapter in 2..=4 {
                let position = format!("1.{chapter}.1");
                let mut ws = app.workspace.borrow_mut();
                ws.run_action(
                    "scene_add",
                    &serde_json::json!({"title": format!("Later {chapter}"), "chapter": chapter, "scene": 1}),
                )
                .map_err(|e| e.to_string())?;
                ws.run_action(
                    "scene_save",
                    &serde_json::json!({"scene": position, "text": format!("Chapter {chapter} of the voyage.")}),
                )
                .map_err(|e| e.to_string())?;
            }
            app.window.invoke_close_action();
            press(app, slint::platform::Key::Control, Some('6'));
            let row = app
                .window
                .get_ledger_rows()
                .row_data(0)
                .ok_or("the thread is not listed")?;
            check(
                app.window.get_view() == "ledger" && row.overdue && row.state == "Overdue",
                format!(
                    "{WAIT}view {}, the row says {}",
                    app.window.get_view(),
                    row.state
                ),
            )?;
            check(
                row.attention.contains("The keeper knows"),
                format!("the row does not say why: {:?}", row.attention),
            )?;
            check(
                app.window
                    .get_ledger_summary()
                    .contains("1 open · 1 overdue"),
                format!("summary: {}", app.window.get_ledger_summary()),
            )?;
            // The continuity check says the same thing about the same thread.
            let checked = app
                .workspace
                .borrow_mut()
                .run_action("continuity_check", &serde_json::json!({}))
                .map_err(|e| e.to_string())?;
            check(
                checked["findings"]
                    .to_string()
                    .contains(row.attention.as_str()),
                "the Ledger's warning is not one of the check's findings",
            )?;
            app.window.invoke_close_action();
            Ok(row.attention.to_string())
        },
    ),
    (
        "Ledger: the thread is paid, dropped and reopened",
        |app, _| {
            let id = app
                .window
                .get_ledger_rows()
                .row_data(0)
                .ok_or("no thread")?
                .id;
            app.window.invoke_select_thread(id.clone());
            app.window.invoke_pay_thread(id.clone(), "1.4.1".into());
            let summary = app.window.get_ledger_summary();
            check(
                app.window.get_ledger_error() == ""
                    && summary.contains("0 open · 0 overdue · 1 paid"),
                format!("after paying: {summary} {}", app.window.get_ledger_error()),
            )?;
            let paid = app.window.get_ledger_rows().row_data(0).ok_or("no row")?;
            check(
                paid.r#where == "Opens at 1.1.1, paid at 1.4.1",
                format!("the paid row says {}", paid.r#where),
            )?;
            // Paying again is refused nowhere and changes nothing; a paid
            // thread offers Reopen, not Mark paid.
            check(
                app.window.get_ledger_selected_status() == "paid",
                "a paid thread still offers Mark paid",
            )?;
            app.window.invoke_reopen_thread(id.clone());
            app.window.invoke_drop_thread(id.clone());
            let summary = app.window.get_ledger_summary();
            check(
                summary.ends_with("0 paid · 1 dropped"),
                format!("after dropping: {summary}"),
            )?;
            app.window.invoke_reopen_thread(id);
            let summary = app.window.get_ledger_summary();
            check(
                summary.contains("1 open") && summary.ends_with("0 dropped"),
                format!("after reopening: {summary}"),
            )?;
            check(
                app.window.get_announce().starts_with("Reopened."),
                format!("announced: {}", app.window.get_announce()),
            )?;
            Ok(summary.to_string())
        },
    ),
    (
        "Ledger: a thread's title, notes, quiet limit, weight and who it concerns are edited",
        |app, _| {
            // Someone for the thread to concern, from the Canon panel.
            press(app, slint::platform::Key::Control, Some('4'));
            if app.window.get_entity_options().row_count() == 0 {
                app.window
                    .invoke_add_entity("The keeper".into(), "character".into());
            }
            press(app, slint::platform::Key::Control, Some('6'));
            check(
                app.window.get_view() == "ledger",
                "Ctrl+6 did not show the Ledger",
            )?;
            let id = app
                .window
                .get_ledger_rows()
                .iter()
                .find(|row| row.title == "The keeper knows")
                .ok_or("no thread The keeper knows")?
                .id;
            app.window.invoke_select_thread(id.clone());
            check(
                app.window.get_thread_edit_title() == "The keeper knows"
                    && app.window.get_thread_edit_opened() == "1.1.1"
                    && app.window.get_thread_edit_gap() == "1",
                format!(
                    "the form shows {:?} at {:?}, gap {:?}",
                    app.window.get_thread_edit_title(),
                    app.window.get_thread_edit_opened(),
                    app.window.get_thread_edit_gap()
                ),
            )?;
            let entity = app
                .window
                .get_thread_edit_entities()
                .row_data(0)
                .ok_or("no entity box in the form")?;
            check(!entity.on, "a new thread already concerns someone")?;
            app.window
                .set_thread_edit_title("The keeper knows her name".into());
            app.window
                .set_thread_edit_notes("SELFTEST-THREAD-NOTE".into());
            app.window.set_thread_edit_gap("3".into());
            app.window.set_thread_edit_load_bearing(true);
            app.window
                .invoke_toggle_thread_entity(entity.id.clone(), true);
            app.window.invoke_save_thread_edit();
            check(
                app.window.get_ledger_error() == "",
                format!(
                    "refused: {} {}",
                    app.window.get_ledger_error(),
                    app.window.get_ledger_next()
                ),
            )?;
            let saved = app
                .workspace
                .borrow()
                .ledger()
                .threads
                .iter()
                .find(|t| t.id == id.as_str())
                .cloned()
                .ok_or("the thread vanished")?;
            check(
                saved.title == "The keeper knows her name"
                    && saved.notes == "SELFTEST-THREAD-NOTE"
                    && saved.max_gap == Some(3)
                    && saved.load_bearing
                    && saved.status == "open"
                    && saved
                        .entities
                        .iter()
                        .map(|e| e.name.as_str())
                        .collect::<Vec<_>>()
                        == [entity.name.as_str()],
                format!("saved as {saved:?}"),
            )?;
            check(
                app.window.get_announce().starts_with("Thread saved."),
                format!("announced: {}", app.window.get_announce()),
            )?;
            // The form shows what was saved: the box stays ticked.
            check(
                app.window
                    .get_thread_edit_entities()
                    .iter()
                    .any(|row| row.id == entity.id && row.on),
                "the form lost who the thread concerns",
            )?;
            // An empty title is not offered; a bad limit is refused and the
            // thread keeps what it had.
            app.window.set_thread_edit_gap("lots".into());
            app.window.invoke_save_thread_edit();
            check(
                app.window.get_ledger_next().contains("whole number"),
                format!("a bad limit: {}", app.window.get_ledger_next()),
            )?;
            // Back to what later steps expect, still concerning the entity.
            app.window.set_thread_edit_title("The keeper knows".into());
            app.window.set_thread_edit_gap("1".into());
            app.window.invoke_save_thread_edit();
            let back = app
                .workspace
                .borrow()
                .ledger()
                .threads
                .iter()
                .find(|t| t.id == id.as_str())
                .cloned()
                .ok_or("the thread vanished")?;
            check(
                back.title == "The keeper knows"
                    && back.max_gap == Some(1)
                    && back.entities.len() == 1,
                format!("after the second edit: {back:?}"),
            )?;
            Ok(format!("{} concerns {}", back.title, back.entities[0].name))
        },
    ),
    (
        "Desk: a selection made with Shift+arrows is marked, with a kind and a note",
        |app, _| {
            let id = scene_id(app, "Later 2")?;
            app.window.invoke_select_scene(id);
            check(
                app.window.get_view() == "desk"
                    && app.window.get_draft_text() == "Chapter 2 of the voyage.",
                format!("the scene did not open: {:?}", app.window.get_draft_text()),
            )?;
            // Early names are underlined too; only markers count here.
            check(marker_marks(app).is_empty(), "the scene already has marks")?;
            // Select "Chapter" from the start of the text with real keys.
            press(
                app,
                slint::platform::Key::Control,
                Some(char::from(slint::platform::Key::Home)),
            );
            for _ in 0..7 {
                press(
                    app,
                    slint::platform::Key::Shift,
                    Some(char::from(slint::platform::Key::RightArrow)),
                );
            }
            check(
                app.window.get_editor_has_selection(),
                "Shift+Right did not select anything",
            )?;
            app.window.set_marker_kind("foreshadow".into());
            app.window.set_marker_note("the voyage ends badly".into());
            // The button's own path: it reads the editor's selection.
            app.window.invoke_mark_editor_selection();
            check(
                app.window.get_marker_error() == "",
                format!("refused: {}", app.window.get_marker_error()),
            )?;
            let mark = marker_marks(app)
                .first()
                .cloned()
                .ok_or("no mark is drawn")?;
            check(
                (mark.start, mark.end) == (0, 7)
                    && mark.label == "Foreshadowing: the voyage ends badly",
                format!("the mark is {}..{} {:?}", mark.start, mark.end, mark.label),
            )?;
            check(
                app.window.get_marker_note() == "" && app.window.get_announce() == "Marked",
                format!(
                    "after marking: note {:?}, announced {:?}",
                    app.window.get_marker_note(),
                    app.window.get_announce()
                ),
            )?;
            Ok(format!("{}..{} {}", mark.start, mark.end, mark.label))
        },
    ),
    (
        "Desk: rewriting the marked words makes the marker wait; it is attached to a new selection",
        |app, _| {
            app.window
                .set_draft_text("Part 2 of the long voyage.".into());
            app.window.invoke_draft_edited(app.window.get_draft_text());
            app.window.invoke_save();
            check(
                app.window.get_desk_state() == DeskState::Clean,
                format!("the rewrite was not saved: {}", app.window.get_save_error()),
            )?;
            check(
                marker_marks(app).is_empty(),
                "the mark is still drawn over words that are gone",
            )?;
            let waiting = app
                .window
                .get_waiting_markers()
                .row_data(0)
                .ok_or("the marker is not waiting")?;
            check(
                waiting.summary == "Foreshadowing, was on “Chapter”: the voyage ends badly",
                format!("it says {:?}", waiting.summary),
            )?;
            // Select "long voyage" (bytes 14..25 of the new text) with the
            // keyboard; the button reads that selection.
            press(
                app,
                slint::platform::Key::Control,
                Some(char::from(slint::platform::Key::Home)),
            );
            for _ in 0..14 {
                press(app, slint::platform::Key::RightArrow, None);
            }
            for _ in 0..11 {
                press(
                    app,
                    slint::platform::Key::Shift,
                    Some(char::from(slint::platform::Key::RightArrow)),
                );
            }
            check(
                app.window.get_editor_has_selection(),
                "Shift+Right did not select anything",
            )?;
            app.window
                .invoke_reattach_to_editor_selection(waiting.proposal);
            check(
                app.window.get_marker_error() == "",
                format!("refused: {}", app.window.get_marker_error()),
            )?;
            let mark = marker_marks(app)
                .first()
                .cloned()
                .ok_or("the marker was not reattached")?;
            check(
                (mark.start, mark.end) == (14, 25)
                    && mark.label == "Foreshadowing: the voyage ends badly"
                    && app.window.get_waiting_markers().row_count() == 0,
                format!(
                    "reattached at {}..{} {:?}",
                    mark.start, mark.end, mark.label
                ),
            )?;
            Ok(format!(
                "now on bytes {}..{}, note kept",
                mark.start, mark.end
            ))
        },
    ),
    (
        "Desk: after another rewrite the waiting marker is let go",
        |app, _| {
            app.window.set_draft_text("Part 2 of the crossing.".into());
            app.window.invoke_draft_edited(app.window.get_draft_text());
            app.window.invoke_save();
            let waiting = app
                .window
                .get_waiting_markers()
                .row_data(0)
                .ok_or("the marker is not waiting")?;
            app.window.invoke_reject_marker(waiting.proposal);
            check(
                app.window.get_waiting_markers().row_count() == 0
                    && marker_marks(app).is_empty()
                    && app.window.get_marker_error() == "",
                format!("after letting go: {}", app.window.get_marker_error()),
            )?;
            check(
                app.window.get_draft_text() == "Part 2 of the crossing.",
                "letting a marker go changed the prose",
            )?;
            Ok("nothing waits; the prose is untouched".into())
        },
    ),
    (
        "Notebook: Ctrl+7 opens it in the middle of a sentence",
        |app, _| {
            if app.window.get_view() != "notebook" {
                // Leave a half-written sentence on the Desk first.
                app.window
                    .set_draft_text("Part 2 of the crossing. And then".into());
                app.window.invoke_draft_edited(app.window.get_draft_text());
                check(
                    app.window.get_desk_state() == DeskState::Dirty,
                    "the edit did not mark the scene unsaved",
                )?;
                press(app, slint::platform::Key::Control, Some('7'));
            }
            check(
                app.window.get_view() == "notebook",
                format!("{WAIT}Ctrl+7 did not show the notebook"),
            )?;
            check(
                app.window.get_notebook_notes().row_count() == 0,
                "the notebook is not empty at the start",
            )?;
            Ok("notebook shown; the scene is still unsaved".into())
        },
    ),
    (
        "Notebook: typing and Enter keeps the note; the draft is untouched and no kit carries it",
        |app, dir| {
            if app.window.get_notebook_notes().row_count() == 0 {
                // The field took the focus when the notebook opened: these
                // are real key events, not a value set on the field.
                type_text(app, "SELFTEST-NOTE what if she never left");
                check(
                    app.window.get_note_draft() == "SELFTEST-NOTE what if she never left",
                    format!(
                        "the keys did not reach the note field: {:?}",
                        app.window.get_note_draft()
                    ),
                )?;
                press(app, slint::platform::Key::Return, None);
            }
            let note = app
                .window
                .get_notebook_notes()
                .row_data(0)
                .ok_or(format!("{WAIT}the note is not listed"))?;
            check(
                note == "SELFTEST-NOTE what if she never left",
                format!("the note reads {note:?}"),
            )?;
            check(
                app.window.get_note_draft() == ""
                    && app.window.get_announce() == "Note kept. 1 note",
                format!(
                    "after Enter: field {:?}, announced {:?}",
                    app.window.get_note_draft(),
                    app.window.get_announce()
                ),
            )?;
            check(
                app.window.get_desk_state() == DeskState::Dirty
                    && app.window.get_draft_text() == "Part 2 of the crossing. And then",
                "jotting a note saved or changed the scene",
            )?;
            // A kit exported now does not contain the note.
            let kit = dir.join("kit-after-note");
            app.workspace
                .borrow_mut()
                .run_action(
                    "kit_export",
                    &serde_json::json!({"through_chapter": 4, "out": kit.to_string_lossy()}),
                )
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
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
            check(kit.join("kit.json").is_file(), "the kit was not written")?;
            if let Some(file) = carries(&kit, "SELFTEST-NOTE") {
                return Err(format!("{} carries the note", file.display()));
            }
            Ok("kept; scene untouched; not in the kit".into())
        },
    ),
    (
        "Canon: a description first, the real name from chapter 3",
        |app, _| {
            if app.window.get_view() != "canon" {
                press(app, slint::platform::Key::Control, Some('4'));
            }
            check(
                app.window.get_view() == "canon",
                format!("{WAIT}Ctrl+4 did not show Canon"),
            )?;
            let mira = app
                .window
                .get_entity_options()
                .iter()
                .find(|o| o.label == "Mira")
                .ok_or("Mira is not offered as an entity")?
                .value;
            let before = app.window.get_alias_lines().row_count();
            for (name, from, register) in [
                ("the stowaway", "1.1.1", "description"),
                ("Mira", "1.3.1", ""),
            ] {
                app.window.set_alias_entity(mira.clone());
                app.window.set_alias_name(name.into());
                app.window.set_alias_from(from.into());
                app.window.set_alias_register(register.into());
                app.window.invoke_record_alias(
                    app.window.get_alias_entity(),
                    app.window.get_alias_name(),
                    app.window.get_alias_from(),
                    app.window.get_alias_register(),
                );
                check(
                    app.window.get_names_error() == "",
                    format!("refused: {}", app.window.get_names_error()),
                )?;
            }
            let lines: Vec<String> = app
                .window
                .get_alias_lines()
                .iter()
                .map(|l| l.to_string())
                .collect();
            check(
                lines.len() == before + 2
                    && lines.contains(&"Mira: “the stowaway” from 1.1.1 (description)".to_string())
                    && lines.contains(&"Mira: “Mira” from 1.3.1".to_string()),
                format!("the names listed are {lines:?}"),
            )?;
            // A position that is not one is refused with what to type.
            app.window.set_alias_name("X".into());
            app.window
                .invoke_record_alias(mira, "X".into(), "chapter three".into(), "".into());
            check(
                app.window.get_names_error().contains("book.chapter.scene")
                    && app.window.get_alias_lines().row_count() == before + 2,
                format!("a bad position gave {:?}", app.window.get_names_error()),
            )?;
            Ok(lines.join("; "))
        },
    ),
    (
        "Canon: a reader at chapter 2 does not know her name; a reader at chapter 4 does",
        |app, _| {
            let shown = |app: &App| {
                let mut all: Vec<String> = app
                    .window
                    .get_preview_entities()
                    .iter()
                    .map(|l| l.to_string())
                    .collect();
                all.extend(app.window.get_preview_facts().iter().map(|l| l.to_string()));
                all.join(" | ")
            };
            app.window.set_preview_position("1.2.1".into());
            app.window
                .invoke_preview_reader(app.window.get_preview_position());
            check(
                app.window.get_names_error() == "" && app.window.get_previewed_at() == "1.2.1",
                format!("the preview failed: {}", app.window.get_names_error()),
            )?;
            let early = shown(app);
            check(
                early.contains("the stowaway") && !early.contains("Mira"),
                format!("a reader at 1.2.1 is shown: {early}"),
            )?;
            check(
                !early.contains("harbour"),
                "a name learned at 9.9.1 is shown at 1.2.1",
            )?;
            app.window.set_preview_position("1.4.1".into());
            app.window
                .invoke_preview_reader(app.window.get_preview_position());
            let late = shown(app);
            check(
                late.contains("Mira (character), also the stowaway (from 1.1.1)"),
                format!("a reader at 1.4.1 is shown: {late}"),
            )?;
            // The same view through the action an agent calls.
            let told = app
                .workspace
                .borrow_mut()
                .run_action("canon_at", &serde_json::json!({"upto": "1.2.1"}))
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
            check(
                !told.to_string().contains("Mira") && told.to_string().contains("the stowaway"),
                format!("canon_at at 1.2.1 says {told}"),
            )?;
            Ok(format!("at 1.2.1: {early} / at 1.4.1: {late}"))
        },
    ),
    (
        "Canon: adding a name that is taken asks first; a namesake is a deliberate choice",
        |app, _| {
            let count = |app: &App, label: &str| {
                app.window
                    .get_entity_options()
                    .iter()
                    .filter(|o| o.label == label || o.label.starts_with(&format!("{label} (")))
                    .count()
            };
            check(count(app, "Mira") == 1, "there is not exactly one Mira")?;
            app.window
                .invoke_add_entity("Mira".into(), "character".into());
            check(
                app.window.get_namesake_name() == "Mira"
                    && app.window.get_namesake_kind() == "character"
                    && app.window.get_canon_error() == "",
                format!(
                    "a taken name did not ask: namesake {:?}, error {:?}",
                    app.window.get_namesake_name(),
                    app.window.get_canon_error()
                ),
            )?;
            check(
                count(app, "Mira") == 1,
                "a second Mira was added without asking",
            )?;
            // Cancel adds nothing.
            app.window.invoke_dismiss_namesake();
            check(
                app.window.get_namesake_name() == "" && count(app, "Mira") == 1,
                "Cancel added an entity or left the question up",
            )?;
            // A ship named after her is a different kind: no question.
            app.window.invoke_add_entity("Mira".into(), "object".into());
            check(
                app.window.get_namesake_name() == "" && count(app, "Mira") == 2,
                "a same-name entity of another kind was questioned or not added",
            )?;
            // Asked again, and this time meant.
            app.window
                .invoke_add_entity("Mira".into(), "character".into());
            check(
                app.window.get_namesake_name() == "Mira",
                "the second attempt did not ask",
            )?;
            app.window
                .invoke_add_namesake("Mira".into(), "character".into());
            check(
                app.window.get_namesake_name() == ""
                    && app.window.get_canon_error() == ""
                    && count(app, "Mira") == 3,
                format!(
                    "the namesake was not added: {} named Mira, error {:?}",
                    count(app, "Mira"),
                    app.window.get_canon_error()
                ),
            )?;
            Ok("asked; Cancel added nothing; Add a namesake added one".into())
        },
    ),
    (
        "Canon: a fact with an entity value, an end, an in-world date, a confidence and who knows it",
        |app, _| {
            if app.window.get_view() != "canon" {
                press(app, slint::platform::Key::Control, Some('4'));
            }
            check(
                app.window.get_view() == "canon",
                format!("{WAIT}Ctrl+4 did not show Canon"),
            )?;
            // Three entities are called Mira by now. Every picker tells
            // them apart; a name alone would not say which one knows.
            let options = |app: &App| app.window.get_entity_options().iter().collect::<Vec<_>>();
            let miras: Vec<_> = options(app)
                .into_iter()
                .filter(|o| o.label.starts_with("Mira ("))
                .collect();
            let mut labels: Vec<_> = miras.iter().map(|o| o.label.to_string()).collect();
            labels.sort();
            labels.dedup();
            check(
                miras.len() == 3 && labels.len() == 3,
                format!("the namesakes are not told apart: {labels:?}"),
            )?;
            let characters: Vec<_> = miras
                .iter()
                .filter(|o| o.label.starts_with("Mira (character, "))
                .collect();
            check(
                characters.len() == 2 && labels.iter().any(|l| l == "Mira (object)"),
                format!("unexpected labels: {labels:?}"),
            )?;
            let (subject, knower) = (characters[0].clone(), characters[1].clone());

            app.window
                .invoke_add_entity("Halcyon".into(), "object".into());
            let ship = options(app)
                .into_iter()
                .find(|o| o.label == "Halcyon")
                .ok_or_else(|| format!("no Halcyon: {}", app.window.get_canon_error()))?;

            let w = &app.window;
            w.set_fact_subject(subject.value.clone());
            w.set_fact_predicate("serves on".into());
            w.set_fact_object_kind("entity".into());
            w.set_fact_object_entity(ship.value.clone());
            w.set_fact_from("1.1.1".into());
            w.set_fact_until("1.6.1".into());
            w.set_fact_revealed("1.2.1".into());
            w.set_fact_when("Year 412, spring".into());
            w.set_fact_confidence("disputed".into());
            w.set_fact_note("Book 1, ch. 2, p. 31".into());
            w.set_fact_source("Book 1".into());
            // Who knows: adding one twice keeps one; one can be taken off.
            w.invoke_add_fact_knower(knower.value.clone());
            w.invoke_add_fact_knower(knower.value.clone());
            w.invoke_add_fact_knower(subject.value.clone());
            check(
                w.get_fact_knowers().row_count() == 2,
                format!(
                    "{} knowers after adding two",
                    w.get_fact_knowers().row_count()
                ),
            )?;
            w.invoke_remove_fact_knower(subject.value.clone());
            check(
                w.get_fact_knowers().row_count() == 1
                    && w.get_fact_knowers().row_data(0).map(|k| k.label)
                        == Some(knower.label.clone()),
                "removing one knower did not leave the other",
            )?;
            // A bad end is refused and the form keeps everything.
            w.set_fact_until("later".into());
            w.invoke_save_fact();
            check(
                w.get_canon_error()
                    .contains("`true_until` is not a position")
                    && w.get_fact_knowers().row_count() == 1
                    && w.get_fact_when() == "Year 412, spring",
                format!("a bad end: error {:?}", w.get_canon_error()),
            )?;
            w.set_fact_until("1.6.1".into());
            w.invoke_save_fact();
            check(
                w.get_canon_error() == "",
                format!("fact refused: {}", w.get_canon_error()),
            )?;
            check(
                w.get_fact_knowers().row_count() == 0
                    && w.get_fact_until() == ""
                    && w.get_fact_object_kind() == "literal"
                    && w.get_fact_confidence() == "asserted",
                "the form was not cleared after the save",
            )?;

            // What was stored, as the action an agent calls reports it.
            let stored = |app: &App| -> Result<serde_json::Value, String> {
                let told = app
                    .workspace
                    .borrow_mut()
                    .run_action("canon_at", &serde_json::json!({}))
                    .map_err(|e| e.to_string())?;
                app.window.invoke_close_action();
                told["facts"]
                    .as_array()
                    .and_then(|facts| facts.iter().find(|f| f["predicate"] == "serves on"))
                    .cloned()
                    .ok_or_else(|| format!("canon_at has no such fact: {told}"))
            };
            let fact = stored(app)?;
            check(
                fact["subject"] == subject.value.as_str()
                    && fact["object"] == serde_json::json!({ "entity": ship.value.as_str() })
                    && fact["true_from"] == "1.1.1"
                    && fact["true_until"] == "1.6.1"
                    && fact["revealed_at"] == "1.2.1"
                    && fact["when"] == "Year 412, spring"
                    && fact["confidence"] == "disputed"
                    && fact["known_by"] == serde_json::json!([knower.value.as_str()])
                    && fact["note"] == "Book 1, ch. 2, p. 31"
                    && fact["provenance"].to_string().contains("Book 1"),
                format!("stored as {fact}"),
            )?;
            let id: SharedString = fact["id"].as_str().unwrap_or_default().into();
            let row = w
                .get_facts()
                .iter()
                .find(|r| r.id == id)
                .ok_or("the fact has no row")?;
            check(
                row.detail.contains("until 1.6.1")
                    && row.detail.contains("revealed at 1.2.1")
                    && row.detail.contains("Year 412, spring")
                    && row.detail.contains("disputed")
                    && row.detail.contains(&format!("known by {}", knower.label)),
                format!("the row says {:?}", row.detail),
            )?;

            // Editing shows the whole fact again; changing one thing keeps
            // the rest, and the value is still the entity.
            w.invoke_edit_fact(id.clone());
            check(
                w.get_fact_id() == id
                    && w.get_fact_object_kind() == "entity"
                    && w.get_fact_object_entity() == ship.value
                    && w.get_fact_until() == "1.6.1"
                    && w.get_fact_when() == "Year 412, spring"
                    && w.get_fact_confidence() == "disputed"
                    && w.get_fact_knowers().row_count() == 1,
                "the form did not load the whole fact",
            )?;
            w.set_fact_confidence("asserted".into());
            w.invoke_save_fact();
            check(
                w.get_canon_error() == "",
                format!("edit refused: {}", w.get_canon_error()),
            )?;
            let edited = stored(app)?;
            check(
                edited["id"] == fact["id"]
                    && edited["confidence"] == "asserted"
                    && edited["object"] == fact["object"]
                    && edited["known_by"] == fact["known_by"]
                    && edited["when"] == fact["when"]
                    && edited["true_until"] == fact["true_until"]
                    && edited["provenance"] == fact["provenance"],
                format!("after the edit: {edited}"),
            )?;
            // An edit can be left without saving.
            w.invoke_edit_fact(id);
            w.invoke_new_fact();
            check(
                w.get_fact_id() == "" && w.get_fact_knowers().row_count() == 0,
                "Stop editing left the fact in the form",
            )?;
            Ok(format!("{} ({})", row.statement, row.detail))
        },
    ),
    (
        "Map: Ctrl+8, then plan an act and a scene under it, with a thread and a fact",
        |app, _| {
            if app.window.get_view() != "map" {
                press(app, slint::platform::Key::Control, Some('8'));
            }
            check(
                app.window.get_view() == "map",
                format!("{WAIT}Ctrl+8 did not show the Map"),
            )?;
            let w = &app.window;
            check(
                w.get_plan_rows().row_count() == 0,
                "the plan is not empty at the start",
            )?;
            // Ctrl+8 lands in the label field: type the act's name.
            type_text(app, "Act one");
            check(
                w.get_plan_label() == "Act one",
                format!(
                    "typing after Ctrl+8 gave the label {:?}",
                    w.get_plan_label()
                ),
            )?;
            w.set_plan_from("1.1.1".into());
            w.set_plan_summary("The heroine arrives and is found out.".into());
            w.set_plan_synopsis("A stranger comes to the harbour.".into());
            let thread = w
                .get_thread_options()
                .iter()
                .next()
                .ok_or("there is no thread to link")?;
            let fact = w
                .get_fact_options()
                .iter()
                .next()
                .ok_or("there is no fact to link")?;
            w.invoke_add_plan_link("thread".into(), thread.value.clone());
            w.invoke_add_plan_link("thread".into(), thread.value.clone());
            w.invoke_add_plan_link("establish".into(), fact.value.clone());
            check(
                w.get_plan_threads().row_count() == 1 && w.get_plan_establish().row_count() == 1,
                "a link added twice is not one link",
            )?;
            w.invoke_save_plan_node();
            check(
                w.get_plan_error() == "",
                format!("the act was refused: {}", w.get_plan_error()),
            )?;
            check(
                w.get_plan_label() == "" && w.get_plan_threads().row_count() == 0,
                "the form was not cleared after the save",
            )?;
            let act = w.get_plan_rows().row_data(0).ok_or("the act has no row")?;
            check(
                act.detail.contains("open-ended")
                    && act.detail.contains(&format!("threads: {}", thread.label))
                    && act.detail.contains("establishes: ")
                    // The predicate and value; the subject's name may carry
                    // a namesake's kind in the picker.
                    && act
                        .detail
                        .contains(fact.label.split_once(" · ").map_or("", |(_, rest)| rest)),
                format!("the act's row says {:?}", act.detail),
            )?;

            // A scene under the act, with an end.
            w.set_plan_label("The arrival".into());
            w.set_plan_parent(act.id.clone());
            w.set_plan_from("1.1.1".into());
            w.set_plan_until("1.2.1".into());
            w.set_plan_status("drafted".into());
            w.set_plan_summary("She lands at the harbour.".into());
            w.invoke_save_plan_node();
            check(
                w.get_plan_error() == "",
                format!("the scene was refused: {}", w.get_plan_error()),
            )?;
            let rows: Vec<_> = w
                .get_plan_rows()
                .iter()
                .map(|r| (r.label.to_string(), r.depth))
                .collect();
            check(
                rows == [("Act one".to_string(), 0), ("The arrival".to_string(), 1)],
                format!("the plan reads {rows:?}"),
            )?;

            // What was stored, as an agent's plan_list reports it.
            let listed = app
                .workspace
                .borrow_mut()
                .run_action("plan_list", &serde_json::json!({}))
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
            let nodes = listed["nodes"].as_array().cloned().unwrap_or_default();
            let stored_act = nodes
                .iter()
                .find(|n| n["label"] == "Act one")
                .ok_or("no act stored")?;
            let stored_scene = nodes
                .iter()
                .find(|n| n["label"] == "The arrival")
                .ok_or("no scene stored")?;
            check(
                stored_act["threads"][0]["id"] == thread.value.as_str()
                    && stored_act["facts_to_establish"][0]["id"] == fact.value.as_str()
                    && stored_act["synopsis"] == "A stranger comes to the harbour."
                    && stored_act["until"].is_null()
                    && stored_scene["parent"] == act.id.as_str()
                    && stored_scene["until"] == "1.2.1"
                    && stored_scene["status"] == "drafted",
                format!("stored as {listed}"),
            )?;
            Ok(format!("{} plan nodes: {}", nodes.len(), act.detail))
        },
    ),
    (
        "Map: an edit loads the whole node, keeps its links, and a bad span is refused",
        |app, _| {
            let w = &app.window;
            let act = w
                .get_plan_rows()
                .iter()
                .find(|r| r.label == "Act one")
                .ok_or("no act row")?;
            w.invoke_edit_plan_node(act.id.clone());
            check(
                w.get_plan_id() == act.id
                    && w.get_plan_label() == "Act one"
                    && w.get_plan_threads().row_count() == 1
                    && w.get_plan_establish().row_count() == 1
                    && w.get_plan_synopsis() == "A stranger comes to the harbour.",
                "the form did not load the whole node",
            )?;
            // A node cannot be its own parent: it is not offered.
            check(
                !w.get_plan_parent_options()
                    .iter()
                    .any(|o| o.value == act.id),
                "the node is offered as its own parent",
            )?;
            w.set_plan_until("1.0.1".into());
            w.invoke_save_plan_node();
            check(
                w.get_plan_error() != ""
                    && w.get_plan_id() == act.id
                    && w.get_plan_label() == "Act one",
                format!(
                    "a span ending before it starts: error {:?}",
                    w.get_plan_error()
                ),
            )?;
            w.set_plan_until("".into());
            w.set_plan_summary("The heroine arrives; the keeper finds her out.".into());
            w.invoke_save_plan_node();
            check(
                w.get_plan_error() == "",
                format!("the edit was refused: {}", w.get_plan_error()),
            )?;
            let edited = w
                .get_plan_rows()
                .iter()
                .find(|r| r.id == act.id)
                .ok_or("the act lost its row")?;
            check(
                edited.summary == "The heroine arrives; the keeper finds her out."
                    && edited.detail.contains("threads:")
                    && w.get_plan_rows().row_count() == 2,
                format!("after the edit: {:?} {:?}", edited.summary, edited.detail),
            )?;
            Ok(edited.summary.to_string())
        },
    ),
    (
        "Desk: the plan nodes covering the open scene show above the editor, innermost first",
        |app, _| {
            let w = &app.window;
            press(app, slint::platform::Key::Control, Some('1'));
            check(
                w.get_view() == "desk",
                format!("{WAIT}Ctrl+1 did not show the Desk"),
            )?;
            if w.get_desk_state() != DeskState::Clean {
                w.invoke_save();
            }
            // The scenes at 1.1.1 and 1.2.1, whatever they are called now.
            let at = |position: &str| {
                w.get_scenes()
                    .iter()
                    .find(|row| row.position == position)
                    .ok_or_else(|| {
                        let all: Vec<String> = w
                            .get_scenes()
                            .iter()
                            .map(|r| format!("{} {}", r.position, r.title))
                            .collect();
                        format!("no scene at {position}: {all:?}")
                    })
            };
            let first = at("1.1.1")?;
            w.invoke_select_scene(first.id.clone());
            check(
                w.get_active_title() == first.title,
                "the scene at 1.1.1 did not open",
            )?;
            let lines: Vec<String> = w.get_plan_context().iter().map(|l| l.to_string()).collect();
            check(
                lines.len() == 2
                    && lines[0].starts_with("The arrival (drafted): She lands at the harbour.")
                    && lines[1].starts_with("Act one (planned): The heroine arrives")
                    && lines[1].contains("threads:"),
                format!("at 1.1.1 the plan context says {lines:?}"),
            )?;
            let second = at("1.2.1")?;
            w.invoke_select_scene(second.id.clone());
            check(
                w.get_active_title() == second.title,
                "the scene at 1.2.1 did not open",
            )?;
            let lines: Vec<String> = w.get_plan_context().iter().map(|l| l.to_string()).collect();
            check(
                lines.len() == 1 && lines[0].starts_with("Act one"),
                format!("at 1.2.1 the plan context says {lines:?}"),
            )?;
            check(
                w.get_desk_state() == DeskState::Clean,
                "showing the plan changed the scene",
            )?;
            Ok(lines[0].clone())
        },
    ),
    (
        "Continuity check: Ctrl+9, run it; findings by severity with their evidence, the same on a second run",
        |app, _| {
            if app.window.get_view() != "check" {
                press(app, slint::platform::Key::Control, Some('9'));
            }
            let w = &app.window;
            check(
                w.get_view() == "check",
                format!("{WAIT}Ctrl+9 did not show the check"),
            )?;
            check(
                !w.get_check_ran() && w.get_findings().row_count() == 0,
                "the check ran by itself",
            )?;
            w.invoke_run_check();
            check(
                w.get_check_error() == "",
                format!("the check was refused: {}", w.get_check_error()),
            )?;
            let first: Vec<FindingView> = w.get_findings().iter().collect();
            check(
                !first.is_empty(),
                "no findings, though a thread is overdue and a name comes early",
            )?;
            let rank = |s: &str| match s {
                "Error" => 0,
                "Warning" => 1,
                _ => 2,
            };
            check(
                first
                    .windows(2)
                    .all(|p| rank(&p[0].severity) <= rank(&p[1].severity)),
                "the findings are not ordered by severity",
            )?;
            let overdue = first
                .iter()
                .find(|f| {
                    f.heading.starts_with("overdue payoff")
                        || f.heading.starts_with("dropped thread")
                })
                .ok_or("the overdue thread has no finding")?;
            check(
                overdue.evidence.contains("thread: The keeper knows"),
                format!(
                    "the thread's finding gives no evidence: {:?}",
                    overdue.evidence
                ),
            )?;
            let early = first
                .iter()
                .find(|f| f.heading.starts_with("early reveal"))
                .ok_or("the early name has no finding")?;
            check(
                early.heading.contains(" at ") && early.evidence.contains("passage in"),
                format!(
                    "the early reveal does not say where: {:?} {:?}",
                    early.heading, early.evidence
                ),
            )?;
            // The same story, the same findings: ids and order.
            w.invoke_run_check();
            let second: Vec<SharedString> = w.get_findings().iter().map(|f| f.id).collect();
            let ids: Vec<SharedString> = first.iter().map(|f| f.id.clone()).collect();
            check(second == ids, "a second run gave different findings")?;
            // What an agent gets from the action is the same set.
            let report = app
                .workspace
                .borrow_mut()
                .run_action("continuity_check", &serde_json::json!({}))
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
            let mut theirs: Vec<String> = report["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f["id"].as_str().map(str::to_string))
                .collect();
            let mut ours: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            theirs.sort();
            ours.sort();
            check(theirs == ours, "the panel and the action disagree")?;
            Ok(format!("{}; {}", w.get_check_summary(), overdue.message))
        },
    ),
    (
        "Voice phases: from the palette, a character gets two phases with spans and cards",
        |app, _| {
            let w = &app.window;
            if w.get_view() != "voices" {
                let palette = w.global::<crate::ShellCommands>();
                if !palette.get_palette_open() {
                    press(app, slint::platform::Key::Control, Some('k'));
                } else {
                    type_text(app, "show voice phases");
                    press(app, slint::platform::Key::Return, None);
                }
                return Err(format!("{WAIT}the palette has not shown voice phases yet"));
            }
            check(
                w.get_voice_rows().row_count() == 0,
                "there are voice phases at the start",
            )?;
            // The palette lands in the label field.
            type_text(app, "the stowaway");
            check(
                w.get_voice_label() == "the stowaway",
                format!("typing gave the label {:?}", w.get_voice_label()),
            )?;
            let mira = w
                .get_entity_options()
                .iter()
                .find(|o| o.label.starts_with("Mira"))
                .ok_or("no Mira to give a voice")?;
            w.set_voice_entity(mira.value.clone());
            w.set_voice_from("1.1.1".into());
            w.set_voice_until("1.3.1".into());
            w.set_voice_description("A girl hiding in the hold.".into());
            w.set_voice_personality("Whispers. Answers with questions.".into());
            w.invoke_save_voice_phase();
            check(
                w.get_voice_error() == "",
                format!("the first phase was refused: {}", w.get_voice_error()),
            )?;
            check(w.get_voice_label() == "", "the form was not cleared")?;
            w.set_voice_entity(mira.value.clone());
            w.set_voice_label("Mira, named".into());
            w.set_voice_from("1.3.1".into());
            w.set_voice_personality("Direct, at last.".into());
            w.set_voice_from_prose(true);
            w.invoke_save_voice_phase();
            check(
                w.get_voice_error() == "",
                format!("the second phase was refused: {}", w.get_voice_error()),
            )?;
            let rows: Vec<VoiceRow> = w.get_voice_rows().iter().collect();
            check(
                rows.len() == 2
                    && rows[0].detail.starts_with("1.1.1 to 1.3.1 · Whispers.")
                    && rows[1].detail.starts_with("from 1.3.1, current")
                    && rows[1].detail.contains("examples from the manuscript"),
                format!(
                    "the phases read {:?}",
                    rows.iter()
                        .map(|r| (r.title.to_string(), r.detail.to_string()))
                        .collect::<Vec<_>>()
                ),
            )?;
            // A span that ends before it starts is refused; the form keeps it.
            w.invoke_edit_voice_phase(rows[0].id.clone());
            check(
                w.get_voice_personality() == "Whispers. Answers with questions."
                    && w.get_voice_until() == "1.3.1",
                "the form did not load the phase",
            )?;
            w.set_voice_until("1.1.1".into());
            w.invoke_save_voice_phase();
            check(
                w.get_voice_error() != "" && w.get_voice_id() == rows[0].id,
                "a span ending at its start was not refused",
            )?;
            w.invoke_new_voice_phase();

            // What an agent and a kit get: the stored card.
            let listed = app
                .workspace
                .borrow_mut()
                .run_action(
                    "voice_phase_list",
                    &serde_json::json!({ "entity": mira.value.as_str() }),
                )
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
            let phases = listed["phases"].as_array().cloned().unwrap_or_default();
            check(
                phases.len() == 2
                    && phases[0]["card"]["description"] == "A girl hiding in the hold."
                    && phases[0]["until"] == "1.3.1"
                    && phases[1]["examples_from_prose"] == true,
                format!("stored as {listed}"),
            )?;
            Ok(format!("{} · {}", rows[0].title, rows[0].detail))
        },
    ),
    (
        "Desk: a name typed before the reader learns it is underlined at once, with the chapter that reveals it",
        |app, _| {
            let w = &app.window;
            if w.get_view() != "desk" {
                press(app, slint::platform::Key::Control, Some('1'));
            }
            check(
                w.get_view() == "desk",
                format!("{WAIT}Ctrl+1 did not show the Desk"),
            )?;
            if w.get_desk_state() != DeskState::Clean {
                w.invoke_save();
            }
            let first = w
                .get_scenes()
                .iter()
                .find(|row| row.position == "1.1.1")
                .ok_or("no scene at 1.1.1")?;
            w.invoke_select_scene(first.id.clone());
            w.invoke_focus_editor();
            let squiggles = |app: &App| {
                app.window
                    .get_scene_marks()
                    .iter()
                    .filter(|m| m.style == MarkStyle::Squiggle)
                    .collect::<Vec<_>>()
            };
            let before = squiggles(app).len();
            press(
                app,
                slint::platform::Key::Control,
                Some(char::from(slint::platform::Key::End)),
            );
            type_text(app, " Mira waits.");
            check(
                w.get_desk_state() == DeskState::Dirty,
                "typing did not reach the draft",
            )?;
            let marks = squiggles(app);
            let draft = app.workspace.borrow().desk().draft.clone();
            let mira = marks
                .iter()
                .find(|m| draft.get(m.start as usize..m.end as usize) == Some("Mira"))
                .ok_or_else(|| format!("no underline on the typed name: {marks:?}"))?;
            check(
                mira.label.contains("until 1.3.1") && marks.len() == before + 1,
                format!("the underline says {:?}", mira.label),
            )?;
            check(
                w.get_early_names()
                    .iter()
                    .any(|l| l.contains("until 1.3.1")),
                "the sidebar does not give the reason",
            )?;
            // Taking the name out takes the underline away.
            for _ in 0.." Mira waits.".chars().count() {
                press(app, slint::platform::Key::Backspace, None);
            }
            check(
                squiggles(app).len() == before,
                "the underline stayed after the name was removed",
            )?;
            w.invoke_save();
            check(
                w.get_desk_state() == DeskState::Clean,
                "the scene did not save",
            )?;
            Ok(mira.label.to_string())
        },
    ),
    (
        "Desk: the sidebar shows who the scene mentions as the reader knows them here, with later facts apart",
        |app, _| {
            let w = &app.window;
            check(
                w.get_here_at() == "1.1.1",
                format!("the sidebar is at {:?}", w.get_here_at()),
            )?;
            w.invoke_focus_editor();
            press(
                app,
                slint::platform::Key::Control,
                Some(char::from(slint::platform::Key::End)),
            );
            type_text(app, " The stowaway hid.");
            w.invoke_save();
            check(
                w.get_desk_state() == DeskState::Clean,
                "the scene did not save",
            )?;
            let rows: Vec<HereRow> = w.get_here_rows().iter().collect();
            let mira = rows
                .iter()
                .find(|r| r.known.contains("the stowaway"))
                .ok_or_else(|| {
                    format!(
                        "no row for the stowaway: {:?}",
                        rows.iter()
                            .map(|r| (r.name.to_string(), r.known.to_string()))
                            .collect::<Vec<_>>()
                    )
                })?;
            check(mira.name == "Mira", format!("the row is {:?}", mira.name))?;
            // Later facts never mix into what is true here.
            check(
                !mira.facts.contains("Later")
                    && mira.later.lines().all(|l| l.starts_with("Later, at ")),
                format!("facts {:?} later {:?}", mira.facts, mira.later),
            )?;
            // What an agent gets for the same place.
            let here = app
                .workspace
                .borrow_mut()
                .run_action("canon_here", &serde_json::json!({ "at": "1.1.1" }))
                .map_err(|e| e.to_string())?;
            app.window.invoke_close_action();
            check(
                here["entities"].as_array().is_some_and(|rows| {
                    rows.iter()
                        .any(|r| r["known_as"].to_string().contains("the stowaway"))
                }),
                format!("canon_here says {here}"),
            )?;
            Ok(format!("{}: {}", mira.name, mira.known))
        },
    ),
    (
        "Settings: from the palette, the theme, a provider, its key and a role, in one screen",
        |app, dir| {
            let w = &app.window;
            if w.get_view() != "settings" {
                let palette = w.global::<crate::ShellCommands>();
                if !palette.get_palette_open() {
                    press(app, slint::platform::Key::Control, Some('k'));
                } else {
                    type_text(app, "show settings");
                    press(app, slint::platform::Key::Return, None);
                }
                return Err(format!("{WAIT}the palette has not shown settings yet"));
            }
            // The theme.
            w.invoke_choose_theme("dark".into());
            check(
                w.global::<crate::Theme>().get_dark(),
                "the dark theme did not apply",
            )?;
            w.invoke_choose_theme("light".into());
            check(
                !w.global::<crate::Theme>().get_dark(),
                "the light theme did not apply",
            )?;

            // A local provider that needs a key.
            check(
                w.get_provider_rows().row_count() == 0,
                "there are providers at the start",
            )?;
            w.set_provider_name("local".into());
            w.set_provider_url("http://127.0.0.1:9/v1".into());
            w.set_provider_model("selftest-model".into());
            w.set_provider_key_name("byron-selftest-key".into());
            w.invoke_save_provider();
            check(
                w.get_settings_error() == "",
                format!("the provider was refused: {}", w.get_settings_error()),
            )?;
            let row = w
                .get_provider_rows()
                .row_data(0)
                .ok_or("the provider is not listed")?;
            check(
                row.detail.contains("key byron-selftest-key not stored yet"),
                format!("the provider says {:?}", row.detail),
            )?;
            // A bad endpoint is refused and names the problem.
            w.set_provider_name("broken".into());
            w.set_provider_url("not a url".into());
            w.set_provider_model("m".into());
            w.invoke_save_provider();
            check(
                w.get_settings_error().contains("endpoint")
                    && w.get_provider_rows().row_count() == 1,
                format!("a bad endpoint: {:?}", w.get_settings_error()),
            )?;

            // The key: stored, the field emptied, never shown or announced.
            let secret = "sk-selftest-0123456789";
            w.set_key_provider("local".into());
            w.set_key_value(secret.into());
            w.invoke_store_key();
            let row = w
                .get_provider_rows()
                .row_data(0)
                .ok_or("the provider went away")?;
            check(
                row.detail.contains("key byron-selftest-key stored")
                    && w.get_key_value() == ""
                    && !w.get_announce().contains(secret)
                    && !row.detail.contains(secret),
                format!(
                    "after storing the key: {:?} / {:?}",
                    row.detail,
                    w.get_announce()
                ),
            )?;
            // Nothing written to disk holds it.
            let settings_dir = dir.join("settings");
            for entry in std::fs::read_dir(&settings_dir)
                .map_err(|e| format!("{}: {e}", settings_dir.display()))?
            {
                let path = entry.map_err(|e| e.to_string())?.path();
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                check(
                    !text.contains(secret),
                    format!("{} holds the key", path.display()),
                )?;
            }

            // A role.
            w.set_bind_role("drafter".into());
            w.set_bind_provider("local".into());
            w.set_bind_budget("2000".into());
            w.invoke_bind_role_to_provider();
            check(
                w.get_settings_error() == "",
                format!("the role was refused: {}", w.get_settings_error()),
            )?;
            let lines: Vec<String> = w
                .get_binding_lines()
                .iter()
                .map(|l| l.to_string())
                .collect();
            check(
                lines == ["drafter: local (selftest-model), up to 2000 tokens"],
                format!("the roles read {lines:?}"),
            )?;
            Ok(format!("{}; {}", row.detail, lines[0]))
        },
    ),
    (
        "Assist: a stand-in model is set up in Settings and bound to ask, critique and extraction",
        |app, _| {
            let w = &app.window;
            w.set_provider_name("standin".into());
            w.set_provider_url(stand_in().base_url.as_str().into());
            w.set_provider_model("standin-model".into());
            w.set_provider_key_name("".into());
            w.invoke_save_provider();
            check(
                w.get_settings_error() == "",
                format!("the stand-in was refused: {}", w.get_settings_error()),
            )?;
            for role in ["ask", "critic", "extractor"] {
                w.set_bind_role(role.into());
                w.set_bind_provider("standin".into());
                w.set_bind_budget("256".into());
                w.invoke_bind_role_to_provider();
                check(
                    w.get_settings_error() == "",
                    format!("{role} was refused: {}", w.get_settings_error()),
                )?;
            }
            let lines: Vec<String> = w
                .get_binding_lines()
                .iter()
                .map(|l| l.to_string())
                .collect();
            check(
                ["ask", "critic", "extractor"].iter().all(|role| {
                    lines
                        .iter()
                        .any(|l| l.starts_with(&format!("{role}: standin")))
                }),
                format!("the roles read {lines:?}"),
            )?;
            Ok(lines.join("; "))
        },
    ),
    (
        "Assist: Ctrl+Shift+A; a question is previewed item by item, and nothing is sent",
        |app, _| {
            show_assist(app);
            let w = &app.window;
            check(
                w.get_view() == "assist",
                format!("{WAIT}Ctrl+Shift+A did not show Assist"),
            )?;
            w.set_assist_operation("ask".into());
            w.set_assist_question("What is Mira's rank?".into());
            // Everything revealed anywhere in the story so far.
            w.set_assist_at("1.99.1".into());
            w.invoke_assist_preview("ask".into(), w.get_assist_question(), w.get_assist_at());
            check(
                w.get_assist_previewed(),
                format!(
                    "no preview: {} {}",
                    w.get_assist_error(),
                    w.get_assist_next()
                ),
            )?;
            check(
                w.get_assist_config()
                    .starts_with("standin at http://127.0.0.1:"),
                format!("it would go to {}", w.get_assist_config()),
            )?;
            let items: Vec<String> = w.get_assist_items().iter().map(|i| i.to_string()).collect();
            check(
                items.iter().any(|i| i.starts_with("Fact 1"))
                    && items.iter().any(|i| i.starts_with("Question")),
                format!("the items are {items:?}"),
            )?;
            check(
                w.get_assist_messages()
                    .contains("Question: What is Mira's rank?"),
                "the messages are not shown",
            )?;
            check(stand_in_bodies().is_empty(), "a preview sent something")?;
            Ok(format!(
                "{} items; {}",
                items.len(),
                w.get_assist_estimate()
            ))
        },
    ),
    (
        "Assist: Send; the answer arrives while the window stays live, and is kept in the notebook",
        |app, _| {
            let w = &app.window;
            if !w.get_assist_sending() && !w.get_assist_answered() {
                w.invoke_assist_send();
                return Err(format!("{WAIT}sent; waiting for the stand-in"));
            }
            check(w.get_assist_answered(), format!("{WAIT}no answer yet"))?;
            check(
                w.get_assist_response() == "SELFTEST-ANSWER She is a cadet [1].",
                format!(
                    "the answer reads {:?} {}",
                    w.get_assist_response(),
                    w.get_assist_error()
                ),
            )?;
            let bodies = stand_in_bodies();
            check(
                bodies.len() == 1,
                format!("{} requests reached the model", bodies.len()),
            )?;
            let sent: serde_json::Value =
                serde_json::from_str(&bodies[0]).map_err(|e| e.to_string())?;
            check(
                sent["messages"][1]["content"]
                    .as_str()
                    .is_some_and(|c| w.get_assist_messages().contains(c)),
                "what was sent is not what was previewed",
            )?;
            if !w.get_assist_kept() {
                w.invoke_assist_keep(w.get_assist_response());
            }
            check(
                w.get_assist_kept(),
                format!("not kept: {}", w.get_assist_error()),
            )?;
            check(
                app.workspace
                    .borrow()
                    .notebook()
                    .notes
                    .iter()
                    .any(|n| n.body == "SELFTEST-ANSWER She is a cadet [1]."),
                "the notebook does not hold the answer",
            )?;
            Ok("answered; kept in the notebook".into())
        },
    ),
    (
        "Assist: the scene on the Desk is critiqued from its saved text, and nothing is written",
        |app, _| {
            let w = &app.window;
            if w.get_assist_operation() != "critique" {
                let id = w.get_scenes().row_data(0).ok_or("no scene")?.id;
                w.invoke_select_scene(id);
                show_assist(app);
                w.set_assist_operation("critique".into());
                w.invoke_assist_preview("critique".into(), "".into(), "".into());
                check(
                    w.get_assist_previewed(),
                    format!(
                        "no preview: {} {}",
                        w.get_assist_error(),
                        w.get_assist_next()
                    ),
                )?;
                check(
                    w.get_assist_messages()
                        .contains(app.workspace.borrow().desk().saved_text.as_str()),
                    "the preview does not hold the saved scene",
                )?;
                w.invoke_assist_send();
                return Err(format!("{WAIT}sent; waiting for the critique"));
            }
            check(
                w.get_assist_response() == "SELFTEST-CRITIQUE Tighten the second paragraph.",
                format!("{WAIT}the critique reads {:?}", w.get_assist_response()),
            )?;
            check(
                app.workspace.borrow().desk().save_state == byron_app::workspace::SaveState::Clean
                    && !app
                        .workspace
                        .borrow()
                        .desk()
                        .saved_text
                        .contains("SELFTEST-CRITIQUE"),
                "the critique reached the scene",
            )?;
            Ok(format!("{} requests sent in all", stand_in_bodies().len()))
        },
    ),
    (
        "Assist: a fact suggested from the scene enters canon only when accepted, as proposed",
        |app, _| {
            let w = &app.window;
            let proposed = |app: &App| {
                app.workspace
                    .borrow()
                    .snapshot()
                    .map(|s| {
                        s.facts
                            .iter()
                            .filter(|f| f.predicate == "keeps_watch_on")
                            .map(|f| format!("{:?}", f.confidence))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            if w.get_assist_operation() != "extract" {
                w.set_assist_operation("extract".into());
                w.invoke_assist_preview("extract".into(), "".into(), "".into());
                check(
                    w.get_assist_previewed(),
                    format!(
                        "no preview: {} {}",
                        w.get_assist_error(),
                        w.get_assist_next()
                    ),
                )?;
                w.invoke_assist_send();
                return Err(format!("{WAIT}sent; waiting for the suggestions"));
            }
            let suggestion = w
                .get_assist_suggestions()
                .row_data(0)
                .ok_or(format!("{WAIT}no suggestion yet"))?;
            check(
                suggestion.acceptable && !suggestion.accepted,
                format!("the suggestion: {:?}", suggestion.text),
            )?;
            check(
                proposed(app).is_empty(),
                "a suggestion entered canon before it was accepted",
            )?;
            w.invoke_assist_accept(suggestion.index);
            check(
                proposed(app) == ["Proposed"],
                format!("canon holds {:?}: {}", proposed(app), w.get_assist_error()),
            )?;
            check(
                w.get_assist_suggestions()
                    .row_data(0)
                    .is_some_and(|s| s.accepted),
                "the suggestion is not marked accepted",
            )?;
            Ok(suggestion.text.to_string())
        },
    ),
    (
        "Story Lines: Ctrl+0 draws every thread across the chapters, with a quiet stretch and a scene two threads share",
        |app, _| {
            let w = &app.window;
            if w.get_view() != "lines" {
                // A second thread, and a scene that touches both: markers
                // linked to each thread in the scene at 1.1.1.
                let first = w
                    .get_scenes()
                    .iter()
                    .find(|row| row.position == "1.1.1")
                    .ok_or("no scene at 1.1.1")?;
                let text = app
                    .workspace
                    .borrow()
                    .scenes()
                    .into_iter()
                    .find(|s| s.id == first.id.as_str())
                    .map(|s| s.text.clone())
                    .unwrap_or_default();
                let words: Vec<&str> = text.split_whitespace().filter(|w| w.len() > 3).collect();
                let (one, two) = match words.as_slice() {
                    [a, .., b] if a != b => (a.to_string(), b.to_string()),
                    _ => return Err(format!("the scene at 1.1.1 has too few words: {text:?}")),
                };
                let mut ws = app.workspace.borrow_mut();
                let run = |ws: &mut byron_app::workspace::Workspace,
                           name: &str,
                           args: serde_json::Value| {
                    ws.run_action(name, &args)
                        .map_err(|e| format!("{name}: {e}"))
                };
                let idea = run(
                    &mut ws,
                    "thread_idea_add",
                    serde_json::json!({"title": "The lighthouse"}),
                )?;
                let second = idea["thread"]["id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                run(
                    &mut ws,
                    "thread_promote",
                    serde_json::json!({"thread": second, "opened_at": "1.1.1"}),
                )?;
                let keeper = run(&mut ws, "thread_list", serde_json::json!({}))?["threads"]
                    .as_array()
                    .and_then(|ts| {
                        ts.iter()
                            .find(|t| t["title"] == "The keeper knows")
                            .cloned()
                    })
                    .ok_or("no thread called The keeper knows")?;
                for (quote, thread) in [
                    (&one, keeper["id"].as_str().unwrap_or_default()),
                    (&two, second.as_str()),
                ] {
                    run(
                        &mut ws,
                        "marker_add",
                        serde_json::json!({"scene": first.id.as_str(), "text": quote, "kind": "foreshadow", "thread": thread}),
                    )?;
                }
                drop(ws);
                app.window.invoke_close_action();
                press(app, slint::platform::Key::Control, Some('0'));
                return Err(format!("{WAIT}Ctrl+0 did not show Story Lines yet"));
            }
            let threads: Vec<MapThread> = w.get_lines_threads().iter().collect();
            let titles: Vec<String> = threads.iter().map(|t| t.label.to_string()).collect();
            check(
                titles.iter().any(|t| t == "The keeper knows")
                    && titles.iter().any(|t| t == "The lighthouse"),
                format!("the threads drawn are {titles:?}"),
            )?;
            check(
                w.get_lines_columns().row_count() >= 3,
                "fewer than three chapters drawn",
            )?;
            let spans: Vec<MapSpan> = w.get_lines_spans().iter().collect();
            check(
                spans
                    .iter()
                    .any(|s| matches!(s.style, MapSpanStyle::Overdue | MapSpanStyle::Offstage)),
                "no thread goes quiet on the map",
            )?;
            let shared: Vec<MapSharedScene> = w.get_lines_shared().iter().collect();
            let both = shared
                .iter()
                .find(|s| s.threads.row_count() == 2)
                .ok_or("no scene is shared by two threads")?;
            check(
                both.label.contains("The keeper knows") && both.label.contains("The lighthouse"),
                format!("the shared scene says {:?}", both.label),
            )?;
            // Keyboard: the map has the focus; an arrow key selects a beat.
            press(app, slint::platform::Key::RightArrow, None);
            check(
                w.get_lines_selected() != "",
                format!("{WAIT}an arrow key selected nothing on the map"),
            )?;
            // The same picture as a table.
            w.set_lines_table(true);
            w.invoke_focus_view();
            check(w.get_lines_table(), "the table did not show")?;
            w.set_lines_table(false);
            Ok(format!("{} · {}", w.get_lines_summary(), both.label))
        },
    ),
    (
        "Two screens: Story Lines moves to a window of its own, away from the Desk, and the two share a selection",
        |app, _| {
            let w = &app.window;
            if app.lines_window.borrow().is_none() {
                w.invoke_move_lines_to_window();
            }
            let guard = app.lines_window.borrow();
            let other = guard.as_ref().ok_or("no Story Lines window opened")?;
            check(
                other.window().is_visible(),
                format!("{WAIT}the window is not shown yet"),
            )?;
            check(
                other.get_threads().row_count() == w.get_lines_threads().row_count()
                    && other.get_threads().row_count() >= 2,
                "the window does not show the same threads",
            )?;
            // Where it went: another screen when there is one, else beside.
            let main = w.window();
            let scale = main.scale_factor();
            let at = main.position().to_logical(scale);
            let there = other
                .window()
                .position()
                .to_logical(other.window().scale_factor());
            let monitors = tools_frontend_slint::windows::monitors(main);
            let place = if monitors.len() > 1 {
                let screen = |x: f32, y: f32| {
                    monitors
                        .iter()
                        .position(|m| m.contains(f64::from(x) + 1.0, f64::from(y) + 1.0))
                };
                check(
                    screen(there.x, there.y) != screen(at.x + 40.0, at.y + 40.0),
                    format!(
                        "{WAIT}the window is on the main window's screen ({}, {})",
                        there.x, there.y
                    ),
                )?;
                "on the other screen"
            } else {
                // One screen (CI): beside the main window. Some window
                // systems place windows themselves; then it is only shown.
                "on the one screen there is"
            };
            // A selection made in the new window, with its keys, is the
            // main window's too.
            other.invoke_focus_map();
            let key: SharedString = slint::platform::Key::RightArrow.into();
            other
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
            other
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: key });
            let picked = other.get_selected();
            check(
                !picked.is_empty(),
                format!("{WAIT}an arrow key selected nothing in the new window"),
            )?;
            check(
                w.get_lines_selected() == picked,
                "a selection in the new window did not reach the main window",
            )?;
            // The layout is kept for the next launch.
            let saved = byron_app::prefs::Prefs::load(&app.prefs_dir)
                .layout
                .story_lines_window
                .ok_or("the layout was not saved")?;
            // Open in Desk: the shared scene, chosen in the map's window,
            // opens on the Desk in the main window.
            let shared = w
                .get_lines_shared()
                .iter()
                .find(|s| s.threads.row_count() == 2)
                .ok_or("no shared scene to open")?;
            let handle = other.clone_strong();
            drop(guard);
            handle.invoke_open_item(shared.id.clone());
            let opened = app
                .workspace
                .borrow()
                .desk()
                .active_scene
                .clone()
                .unwrap_or_default();
            let wanted = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .find(|s| s.position.to_string() == shared.id.as_str())
                .map(|s| s.id.clone())
                .ok_or("no scene at the shared position")?;
            check(
                w.get_view() == "desk" && opened == wanted,
                format!("Open in Desk opened {opened:?}, not {wanted:?}"),
            )?;
            // Closing it gives Story Lines back to the main window only,
            // and the layout forgets the window.
            handle.invoke_return_to_main();
            check(
                app.lines_window.borrow().is_none() && !w.get_lines_window_open(),
                "the window did not close",
            )?;
            check(
                byron_app::prefs::Prefs::load(&app.prefs_dir)
                    .layout
                    .story_lines_window
                    .is_none(),
                "the closed window is still in the saved layout",
            )?;
            // What a launch does with a saved layout: the window comes back.
            app.remember(|prefs| prefs.layout.story_lines_window = Some(saved));
            app.restore_layout();
            check(
                app.lines_window.borrow().is_some(),
                "the saved layout did not open the window again",
            )?;
            let back = app
                .lines_window
                .borrow()
                .as_ref()
                .map(|o| o.clone_strong())
                .ok_or("no window")?;
            back.invoke_return_to_main();
            Ok(format!(
                "opened {place} at ({:.0}, {:.0}), main at ({:.0}, {:.0}); {} screen(s)",
                there.x,
                there.y,
                at.x,
                at.y,
                monitors.len()
            ))
        },
    ),
    (
        "Canon: an entity is renamed and given notes, keeping its id; a name gets an end, edited in place",
        |app, _| {
            let w = &app.window;
            press(app, slint::platform::Key::Control, Some('4'));
            check(
                w.get_view() == "canon",
                format!("{WAIT}Ctrl+4 did not show Canon"),
            )?;
            let first = w
                .get_entity_options()
                .row_data(0)
                .ok_or("no entity to edit")?;
            w.set_entity_edit_id(first.value.clone());
            w.invoke_load_entity(first.value.clone());
            let before = w.get_entity_edit_name();
            check(
                before == first.label.split(" (").next().unwrap_or_default(),
                format!("the form shows {before:?} for {:?}", first.label),
            )?;
            let count = |app: &App| {
                app.workspace
                    .borrow()
                    .snapshot()
                    .map(|s| s.entities.len())
                    .unwrap_or_default()
            };
            let entities = count(app);
            w.set_entity_edit_name(format!("{before} Renamed").into());
            w.set_entity_edit_notes("SELFTEST-ENTITY-NOTE".into());
            w.invoke_save_entity_edit();
            let saved = app
                .workspace
                .borrow()
                .snapshot()
                .and_then(|s| {
                    s.entities
                        .iter()
                        .find(|e| e.id.as_str() == first.value.as_str())
                        .cloned()
                })
                .ok_or("the entity lost its id")?;
            check(
                saved.canonical == format!("{before} Renamed")
                    && saved.notes == "SELFTEST-ENTITY-NOTE"
                    && count(app) == entities,
                format!(
                    "saved as {:?} / {:?}, {} entities: {}",
                    saved.canonical,
                    saved.notes,
                    count(app),
                    w.get_canon_error()
                ),
            )?;
            // Back to its name, for the steps after.
            w.set_entity_edit_name(before.clone());
            w.invoke_save_entity_edit();

            // A recorded name: load it, give it an end, record it again.
            let names = |app: &App| {
                app.workspace
                    .borrow()
                    .snapshot()
                    .map(|s| s.aliases.clone())
                    .unwrap_or_default()
            };
            let aliases = names(app);
            let alias = aliases.first().ok_or("no recorded name")?.clone();
            w.invoke_load_alias(0);
            check(
                w.get_alias_name() == alias.name.as_str()
                    && w.get_alias_from() == alias.known_from.to_string().as_str(),
                format!(
                    "the name form shows {:?} from {:?}",
                    w.get_alias_name(),
                    w.get_alias_from()
                ),
            )?;
            // A chapter after it is first known.
            let until = format!(
                "{}.{}.1",
                alias.known_from.book,
                alias.known_from.chapter + 1
            );
            w.set_alias_until(until.as_str().into());
            w.invoke_record_alias(
                w.get_alias_entity(),
                w.get_alias_name(),
                w.get_alias_from(),
                w.get_alias_register(),
            );
            let after = names(app);
            let edited = after
                .iter()
                .find(|a| a.id == alias.id)
                .ok_or("the name lost its id")?;
            check(
                after.len() == aliases.len()
                    && edited.known_until.map(|p| p.to_string()).as_deref() == Some(until.as_str()),
                format!(
                    "{} names; until {:?}; {} / announced {}",
                    after.len(),
                    edited.known_until,
                    w.get_names_error(),
                    w.get_announce()
                ),
            )?;
            check(
                w.get_alias_lines().iter().any(|l| {
                    l.contains(&format!("“{}”", alias.name))
                        && l.contains(&format!("until {until}"))
                }),
                "the list does not show the end",
            )?;
            Ok(format!(
                "{before} kept its id; {} until {until}",
                alias.name
            ))
        },
    ),
    (
        "Desk: a scene in book 2; the marker bar links a marker to a thread and a fact; Mark paid starts at the Desk",
        |app, _| {
            let w = &app.window;
            press(app, slint::platform::Key::Control, Some('1'));
            w.set_new_scene_book("2".into());
            w.invoke_create_scene("The second book".into(), "1".into(), "1".into());
            w.set_new_scene_book("1".into());
            let row = w
                .get_scenes()
                .iter()
                .find(|r| r.title == "The second book")
                .ok_or(format!("no scene in book 2: {}", w.get_scene_error()))?;
            check(
                row.position == "2.1.1",
                format!("it is at {}", row.position),
            )?;
            w.invoke_select_scene(row.id.clone());
            w.set_draft_text("The second book begins.".into());
            w.invoke_draft_edited("The second book begins.".into());
            w.invoke_save();
            // A thread and a fact from the bar's choices.
            let thread = w
                .get_marker_thread_options()
                .iter()
                .find(|o| !o.value.is_empty())
                .ok_or("no thread to link")?;
            let fact = w
                .get_marker_fact_options()
                .iter()
                .find(|o| !o.value.is_empty())
                .ok_or("no fact to link")?;
            w.set_marker_thread(thread.value.clone());
            w.set_marker_fact(fact.value.clone());
            w.set_marker_kind("foreshadow".into());
            // "The second" in "The second book begins."
            w.invoke_mark_selection(0, 10, "foreshadow".into(), "".into());
            let marker = app
                .workspace
                .borrow()
                .snapshot()
                .and_then(|s| s.markers.iter().find(|m| m.position.book == 2).cloned())
                .ok_or(format!(
                    "no marker in book 2: {} {}",
                    w.get_marker_error(),
                    w.get_marker_next()
                ))?;
            check(
                marker.thread.as_ref().map(|t| t.as_str()) == Some(thread.value.as_str())
                    && marker.fact.as_ref().map(|f| f.as_str()) == Some(fact.value.as_str()),
                format!("the marker links {:?} and {:?}", marker.thread, marker.fact),
            )?;
            w.set_marker_thread("".into());
            w.set_marker_fact("".into());

            // In the Ledger, paying an open thread starts where the Desk is.
            press(app, slint::platform::Key::Control, Some('6'));
            let open = w
                .get_ledger_rows()
                .iter()
                .find(|r| r.status == "open")
                .ok_or("no open thread")?;
            w.invoke_select_thread(open.id.clone());
            check(
                w.get_thread_position() == "2.1.1",
                format!("Mark paid would record {:?}", w.get_thread_position()),
            )?;
            Ok(format!(
                "2.1.1; marker links {} and {}",
                thread.label, fact.label
            ))
        },
    ),
    (
        "Next launch: the open project is the one reopened, and the theme chosen is kept",
        |app, _| {
            let w = &app.window;
            let path = app
                .workspace
                .borrow()
                .project_path()
                .map(str::to_string)
                .ok_or("no project open")?;
            let prefs = byron_app::prefs::Prefs::load(&app.prefs_dir);
            check(
                prefs.project_to_reopen() == Some(path.as_str()),
                format!(
                    "the next launch would reopen {:?}, not {path:?}",
                    prefs.last_project
                ),
            )?;
            w.invoke_choose_theme("dark".into());
            let dark = byron_app::prefs::Prefs::load(&app.prefs_dir).theme;
            w.invoke_choose_theme("light".into());
            let light = byron_app::prefs::Prefs::load(&app.prefs_dir).theme;
            check(
                dark.as_deref() == Some("dark") && light.as_deref() == Some("light"),
                format!("the theme kept was {dark:?}, then {light:?}"),
            )?;
            Ok(format!("reopens {path}; theme kept"))
        },
    ),
    (
        "After a crash: the project opens saying which scene has a draft waiting, and opening it offers the draft back",
        |app, _| {
            let w = &app.window;
            let (path, id, title, text) = {
                let ws = app.workspace.borrow();
                let path = ws.project_path().ok_or("no project open")?.to_string();
                let active = ws.desk().active_scene.clone();
                let other = ws
                    .scenes()
                    .into_iter()
                    .find(|s| Some(&s.id) != active.as_ref())
                    .ok_or("the project has one scene")?;
                (
                    path,
                    other.id.clone(),
                    other.title.clone(),
                    other.text.clone(),
                )
            };
            // What a crash leaves behind: a draft of a scene that is not
            // the one on the Desk.
            recovery::journal_record(
                path.clone(),
                id.clone(),
                format!("{text} Typed before the crash."),
                text.clone(),
                0,
                app.workspace.borrow().journal(),
            )?;
            w.invoke_close_project();
            if w.get_pending_close() == "project" {
                w.invoke_resolve_close("save".into());
            }
            check(!w.get_project_open(), "the project did not close")?;
            w.invoke_open_project(path.as_str().into());
            let waiting: Vec<String> = w
                .get_drafts_waiting()
                .iter()
                .map(|row| row.id.to_string())
                .collect();
            check(
                waiting.contains(&id),
                format!("the Desk says no draft is waiting for {title}: {waiting:?}"),
            )?;
            w.invoke_select_scene(id.as_str().into());
            check(
                w.get_recovery_offered(),
                format!("opening {title} did not offer the draft back"),
            )?;
            // Discarding it leaves the saved scene, and nothing waits.
            w.invoke_discard_recovery();
            check(
                !w.get_recovery_offered() && w.get_drafts_waiting().row_count() == 0,
                "the draft is still offered after it was discarded",
            )?;
            check(
                w.get_draft_text() == text.as_str(),
                "discarding changed the saved scene",
            )?;
            Ok(format!(
                "{title}: the draft was named on opening and offered back"
            ))
        },
    ),
    (
        "Overview: dashboard shows writing position, counts and threads",
        |app, _| {
            let w = &app.window;
            w.set_view("dashboard".into());
            app.sync();
            let dash = w.get_dashboard();
            check(
                dash.scenes > 0 && dash.entities > 0 && dash.facts > 0,
                format!(
                    "dashboard counts empty: {} scenes, {} entities, {} facts",
                    dash.scenes, dash.entities, dash.facts
                ),
            )?;
            check(
                !dash.writing_position.is_empty(),
                "dashboard has no writing position",
            )?;
            Ok(format!(
                "{} · {} scenes, {} entities, {} facts, {} queue",
                dash.writing_position, dash.scenes, dash.entities, dash.facts, dash.queue_total
            ))
        },
    ),
    (
        "New chapter: adds the next chapter scene and opens it on the Desk",
        |app, _| {
            let w = &app.window;
            let before = w.get_scenes().row_count();
            let before_active = w.get_active_scene();
            w.invoke_new_chapter();
            let after = w.get_scenes().row_count();
            check(
                after == before + 1,
                format!("scenes count went {before} -> {after}"),
            )?;
            check(
                w.get_view() == "desk",
                format!("new chapter left view at {}", w.get_view()),
            )?;
            check(
                w.get_active_scene() != before_active && !w.get_active_scene().is_empty(),
                format!(
                    "new chapter did not open its new scene (still {:?})",
                    w.get_active_scene()
                ),
            )?;
            Ok(format!(
                "{} ({}) opened; {} scenes total",
                w.get_active_position(),
                w.get_active_title(),
                after
            ))
        },
    ),
    (
        "Queue: unified triage list populates and checker rules toggle live",
        |app, _| {
            let w = &app.window;
            w.set_view("check".into());
            app.sync();
            let rules = w.get_checker_rules();
            check(rules.row_count() > 0, "no checker rules loaded")?;
            let first = rules.row_data(0).ok_or("missing rule 0")?;
            let orig = first.enabled;
            w.invoke_toggle_checker_rule(first.id.clone(), !orig);
            let toggled = w
                .get_checker_rules()
                .iter()
                .find(|r| r.id == first.id)
                .map(|r| r.enabled);
            check(
                toggled == Some(!orig),
                format!("rule {} did not toggle to {}", first.id, !orig),
            )?;
            // Restore original state.
            w.invoke_toggle_checker_rule(first.id.clone(), orig);
            Ok(format!(
                "{} queue items, {} checker rules ({} toggled cleanly)",
                w.get_queue_total(),
                rules.row_count(),
                first.id
            ))
        },
    ),
    (
        "Kits: Obsidian Vault exports a scoped reader vault without private notes",
        |app, dir| {
            let w = &app.window;
            w.set_view("kits".into());
            w.set_kits_tab("obsidian".into());
            let vault = dir.join("obsidian-reader-vault");
            let _ = std::fs::remove_dir_all(&vault);
            w.invoke_obsidian_export(
                "reader".into(),
                "1.1.1".into(),
                vault.to_string_lossy().as_ref().into(),
                false,
            );
            check(
                w.get_kit_error().is_empty(),
                format!("obsidian export failed: {}", w.get_kit_error()),
            )?;
            check(vault.is_dir(), "obsidian vault folder was not created")?;
            check(
                !vault.join("Notebook").exists() && !vault.join("notebook").exists(),
                "reader obsidian vault exported private notebook",
            )?;
            Ok(format!("vault exported to {}", vault.display()))
        },
    ),
    (
        "Assist: excluding a removable preview item omits it from messages; Rewrite previews with selection",
        |app, _| {
            let w = &app.window;
            // Open a scene with saved prose ("Bridge") for Rewrite + Ask exclusion checks.
            let bridge = scene_id(app, "Bridge")?;
            w.invoke_select_scene(bridge);
            let saved = app.workspace.borrow().desk().saved_text.clone();
            let excerpt: String = saved.chars().take(12).collect();
            check(!excerpt.is_empty(), "Bridge scene has no saved text")?;

            // 1. B-38: Exclude a removable item in Ask preview and verify it disappears from messages.
            w.set_view("assist".into());
            w.set_assist_operation("ask".into());
            w.set_assist_question("What is Mira's rank?".into());
            w.set_assist_at("1.4.1".into());
            w.invoke_assist_preview("ask".into(), "What is Mira's rank?".into(), "1.4.1".into());
            check(
                w.get_assist_previewed(),
                format!("ask preview failed: {}", w.get_assist_error()),
            )?;
            let before_msgs = w.get_assist_messages().to_string();
            let removable = w
                .get_assist_item_rows()
                .iter()
                .find(|r| r.removable && !r.excluded)
                .ok_or("no removable preview item found")?;
            let removed_id = removable.id.clone();
            let removed_preview = removable.preview.to_string();
            w.invoke_assist_toggle_exclude(removed_id.clone());
            let after_msgs = w.get_assist_messages().to_string();
            check(
                after_msgs.len() < before_msgs.len(),
                format!(
                    "excluding {} did not shrink messages ({} -> {})",
                    removed_id,
                    before_msgs.len(),
                    after_msgs.len()
                ),
            )?;
            check(
                !removed_preview.is_empty() && !after_msgs.contains(&removed_preview),
                format!("excluded item {} still present in messages", removed_id),
            )?;
            // Re-include restores it.
            w.invoke_assist_toggle_exclude(removed_id.clone());
            check(
                w.get_assist_messages().len() == before_msgs.len(),
                "re-including excluded item did not restore messages",
            )?;

            // 2. B-39: Rewrite preview sends `selection` + `instruction` and succeeds.
            w.set_assist_operation("rewrite".into());
            w.set_assist_selection(excerpt.as_str().into());
            w.set_assist_question("Tighten the rhythm".into());
            w.invoke_assist_preview("rewrite".into(), "Tighten the rhythm".into(), "".into());
            check(
                w.get_assist_previewed(),
                format!(
                    "rewrite preview failed: {} {}",
                    w.get_assist_error(),
                    w.get_assist_next()
                ),
            )?;
            check(
                w.get_assist_messages().contains(&excerpt),
                "rewrite preview messages missing selected passage",
            )?;
            Ok(format!(
                "excluded {} ({} -> {} chars) & rewrite previewed",
                removed_id,
                before_msgs.len(),
                after_msgs.len()
            ))
        },
    ),
    (
        "Studio Sync: writer A shares canon and a plan, never the notebook; writer B merges it and keeps their own notebook",
        |app, dir| {
            const PRIVATE_A_NOTEBOOK: &str = "PRIVATE-B50-WRITER-A-NOTEBOOK";
            const PRIVATE_A_PLAN: &str = "PRIVATE-B50-WRITER-A-PLAN-SUMMARY";
            let bundle = dir.join("writer-a-studio-bundle.json");
            let writer_b_path = dir.join("writer-b.byron");
            let _ = std::fs::remove_file(&bundle);
            let _ = std::fs::remove_dir_all(&writer_b_path);

            let (fact_id, plan_id) = {
                let mut ws = app.workspace.borrow_mut();
                let entity = ws
                    .run_action("canon_at", &serde_json::json!({}))
                    .map_err(|e| e.to_string())?["entities"][0]["id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                check(!entity.is_empty(), "no entity exists for the shared fact")?;
                let fact = ws
                    .run_action(
                        "canon_record_fact",
                        &serde_json::json!({
                            "subject": entity,
                            "predicate": "studio_shared",
                            "object": "B-50 shared tide",
                            "true_from": "1.1.1",
                            "note": "writer A citation"
                        }),
                    )
                    .map_err(|e| e.to_string())?;
                let plan = ws
                    .run_action(
                        "plan_save",
                        &serde_json::json!({
                            "request_key": "b50-shared-plan",
                            "label": "B-50 shared plan",
                            "from": "1.1.1",
                            "until": "1.2.1",
                            "summary": PRIVATE_A_PLAN,
                            "synopsis": "B-50 shared synopsis"
                        }),
                    )
                    .map_err(|e| e.to_string())?;
                ws.run_action("note_add", &serde_json::json!({"body": PRIVATE_A_NOTEBOOK}))
                    .map_err(|e| e.to_string())?;
                let exported = ws
                    .run_action(
                        "studio_bundle_export",
                        &serde_json::json!({
                            "out": bundle.to_string_lossy(),
                            "writer_id": "writer-a"
                        }),
                    )
                    .map_err(|e| e.to_string())?;
                check(
                    exported["changed"] == serde_json::json!(true),
                    format!("writer A export failed: {exported}"),
                )?;
                (
                    fact["fact"]["id"].as_str().unwrap_or_default().to_string(),
                    plan["node"]["id"]
                        .as_str()
                        .or_else(|| plan["id"].as_str())
                        .unwrap_or_default()
                        .to_string(),
                )
            };
            check(!fact_id.is_empty(), "no shared fact id")?;

            let raw = std::fs::read_to_string(&bundle).map_err(|e| e.to_string())?;
            check(
                !raw.contains(PRIVATE_A_NOTEBOOK),
                "writer A's private notebook note is in the studio bundle",
            )?;
            check(
                !raw.contains(PRIVATE_A_PLAN),
                "writer A's private plan summary is in the studio bundle",
            )?;
            check(
                raw.contains("B-50 shared tide"),
                "the shared fact is missing from the bundle",
            )?;

            let writer_b =
                byron_studio::StudioProject::create(&writer_b_path, "Writer B", "original")
                    .map_err(|e| e.to_string())?;
            writer_b
                .capture_note("PRIVATE-B50-WRITER-B-NOTEBOOK")
                .map_err(|e| e.to_string())?;
            drop(writer_b);

            let session =
                byron_app::actions::AgentSession::open(&writer_b_path, byron_studio::Scope::Author)
                    .map_err(|e| e.to_string())?;
            let imported = byron_app::actions::call(
                &session,
                "studio_bundle_import",
                &serde_json::json!({"path": bundle.to_string_lossy()}),
            )
            .map_err(|e| e.to_string())?;
            check(
                imported["changed"] == serde_json::json!(true),
                format!("writer B import failed: {imported}"),
            )?;
            let canon = byron_app::actions::call(&session, "canon_at", &serde_json::json!({}))
                .map_err(|e| e.to_string())?
                .to_string();
            check(
                canon.contains("B-50 shared tide"),
                "writer B did not receive the shared fact",
            )?;
            let plans = byron_app::actions::call(&session, "plan_list", &serde_json::json!({}))
                .map_err(|e| e.to_string())?
                .to_string();
            check(
                plans.contains("B-50 shared plan") && !plans.contains(PRIVATE_A_PLAN),
                "writer B did not receive the shared plan without the private summary",
            )?;
            let notes = byron_app::actions::call(&session, "note_list", &serde_json::json!({}))
                .map_err(|e| e.to_string())?
                .to_string();
            check(
                notes.contains("PRIVATE-B50-WRITER-B-NOTEBOOK")
                    && !notes.contains(PRIVATE_A_NOTEBOOK),
                "writer B's notebook was not kept separate",
            )?;
            let again = byron_app::actions::call(
                &session,
                "studio_bundle_import",
                &serde_json::json!({"path": bundle.to_string_lossy()}),
            )
            .map_err(|e| e.to_string())?;
            check(
                again["changed"] == serde_json::json!(false)
                    && again["writes"] == serde_json::json!(0),
                format!("re-import was not idempotent: {again}"),
            )?;
            Ok(format!(
                "writer A fact {fact_id} and plan {plan_id} merged; notebooks stayed private"
            ))
        },
    ),
];

pub(crate) fn screenshot(app: &App, dir: &Path, name: &str) -> Result<(), String> {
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
        "byron-studio self-test: {} steps for {} journeys",
        STEPS.len(),
        JOURNEY_NAMES.len()
    )]));
    let next = Rc::new(RefCell::new(0usize));
    let failed = Rc::new(RefCell::new(0usize));
    let failed_steps = Rc::new(RefCell::new(Vec::<usize>::new()));
    let waits = Rc::new(RefCell::new(0usize));
    assert_eq!(
        STEPS.len(),
        JOURNEYS.len(),
        "every self-test step names its journeys"
    );
    let timer = Rc::new(Timer::default());
    let handle = timer.clone();
    // Longer than the journal debounce, so a step sees the previous step's
    // journal write.
    timer.start(TimerMode::Repeated, Duration::from_millis(450), move || {
        let index = *next.borrow();
        if index < STEPS.len() {
            let (name, step) = STEPS[index];
            let journeys = JOURNEYS[index].join(",");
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
                Ok(detail) => format!("ok    {:>2}. [{journeys}] {name}: {detail}", index + 1),
                Err(error) => {
                    *failed.borrow_mut() += 1;
                    failed_steps.borrow_mut().push(index);
                    format!("FAIL  {:>2}. [{journeys}] {name}: {error}", index + 1)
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
        // A journey passes when every step that belongs to it passed.
        let mut journeys_failed = 0;
        lines.borrow_mut().push(String::new());
        for (id, title) in JOURNEY_NAMES {
            let steps: Vec<usize> = (0..STEPS.len())
                .filter(|index| JOURNEYS[*index].contains(id))
                .collect();
            let broken: Vec<String> = steps
                .iter()
                .filter(|index| failed_steps.borrow().contains(index))
                .map(|index| (index + 1).to_string())
                .collect();
            let listed: Vec<String> = steps.iter().map(|index| (index + 1).to_string()).collect();
            let verdict = if steps.is_empty() {
                journeys_failed += 1;
                "FAIL (no step)".to_string()
            } else if broken.is_empty() {
                "pass".to_string()
            } else {
                journeys_failed += 1;
                format!("FAIL (step {})", broken.join(", "))
            };
            let line = format!("{id}  {verdict:<16} {title} (steps {})", listed.join(", "));
            println!("{line}");
            lines.borrow_mut().push(line);
        }
        lines.borrow_mut().push(String::new());
        let summary = format!(
            "{} of {} journeys passed; {} of {} steps passed",
            JOURNEY_NAMES.len() - journeys_failed,
            JOURNEY_NAMES.len(),
            STEPS.len() - failures,
            STEPS.len()
        );
        println!("{summary}");
        lines.borrow_mut().push(summary);
        let _ = std::fs::write(dir.join("report.txt"), lines.borrow().join("\n") + "\n");
        *outcome.borrow_mut() = Some(failures == 0);
        // Nothing is left unsaved by the last step, so the window may close.
        let _ = slint::quit_event_loop();
    });
}

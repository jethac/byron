//! Byron author studio on the jethaForge Slint shell.
//!
//! This binary is bindings. The state lives in
//! `byron_app::workspace::Workspace`; each callback calls one method on it
//! and then [`App::sync`] copies the result into the window's properties.
//!
//! Options:
//! - `--dark`: start in the dark theme.
//! - `--open <project folder>`: open that project at start.
//! - `--scene <title>`: with `--open`, put that scene on the Desk and focus
//!   the editor.
//! - `--journal <dir>`: keep the draft journal in `<dir>` instead of the
//!   author's own. For automated runs against scratch projects.
//! - `--selftest <dir>`: drive the real window through a short author
//!   workflow in a scratch project under `<dir>`, write `report.txt` and
//!   screenshots there, and exit non-zero if a step fails.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod selftest;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use byron_app::recovery::DraftJournalState;
use byron_app::workspace::{KitBound, SaveState, Workspace};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tools_frontend_slint::toasts::ToastManager;
use tools_frontend_slint::{Action, Commands, Menu, MenuItem, ShellWindow, ThemeName};

slint::include_modules!();
tools_frontend_slint::shell_window!(AppWindow);

/// How long typing must pause before the draft is journaled. The same
/// interval the React editor used.
const JOURNAL_DEBOUNCE: Duration = Duration::from_millis(300);

pub struct App {
    pub window: AppWindow,
    pub workspace: RefCell<Workspace>,
    pub toasts: ToastManager,
    journal_timer: Timer,
}

/// `YYYY-MM-DD HH:MM` in UTC for a Unix timestamp, without a date crate.
fn utc_minute(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86_400);
    let seconds = timestamp.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        seconds / 3_600,
        seconds % 3_600 / 60
    )
}

fn words(text: &str) -> i32 {
    text.split_whitespace().count() as i32
}

impl App {
    /// Copy the workspace's state into the window. Called after every
    /// action. The editor's text is only replaced when it differs, because
    /// setting it from code clears the editor's undo history.
    pub fn sync(&self) {
        let ws = self.workspace.borrow();
        let w = &self.window;
        let snapshot = ws.snapshot();
        w.set_project_open(snapshot.is_some());
        if let Some(snapshot) = snapshot {
            w.set_project_title(snapshot.project.title.as_str().into());
            w.set_project_kind(
                match snapshot.project.kind.as_str() {
                    "original" => "Original work",
                    "fix_it" => "Fix-it fiction",
                    "reference" => "Reference canon",
                    other => other,
                }
                .into(),
            );
            w.set_project_path(snapshot.project.path.as_str().into());
        }
        let rows: Vec<SceneRow> = ws
            .scenes()
            .into_iter()
            .map(|scene| SceneRow {
                id: scene.id.as_str().into(),
                title: scene.title.as_str().into(),
                position: scene.position.to_string().into(),
                words: words(&scene.text),
            })
            .collect();
        w.set_scenes(ModelRc::new(VecModel::from(rows)));

        let desk = ws.desk();
        w.set_active_scene(desk.active_scene.as_deref().unwrap_or_default().into());
        w.set_active_title(desk.active_title.as_str().into());
        w.set_desk_state(match desk.save_state {
            SaveState::Clean => DeskState::Clean,
            SaveState::Dirty => DeskState::Dirty,
            SaveState::Error => DeskState::Error,
        });
        w.set_save_error(desk.save_error.as_deref().unwrap_or_default().into());
        w.set_draft_words(words(&desk.draft));
        if w.get_draft_text().as_str() != desk.draft {
            w.set_draft_text(desk.draft.as_str().into());
        }
        let pending_title = desk
            .pending_navigation
            .as_ref()
            .map(|id| {
                ws.scenes()
                    .into_iter()
                    .find(|scene| &scene.id == id)
                    .map(|scene| scene.title.clone())
                    .unwrap_or_else(|| "a scene that no longer exists".to_string())
            })
            .unwrap_or_default();
        w.set_pending_navigation(desk.pending_navigation.is_some());
        w.set_pending_title(pending_title.into());
        w.set_recovery_offered(desk.recovery.is_some());
        w.set_recovery_detail(
            desk.recovery
                .as_ref()
                .map(|record| {
                    let conflict = if record.base_text != desk.saved_text {
                        " The saved scene has changed since this draft was typed; compare before you restore."
                    } else {
                        ""
                    };
                    format!("{} words, {} characters.{conflict}", words(&record.draft), record.draft.chars().count())
                })
                .unwrap_or_default()
                .into(),
        );
        w.set_journal_error(desk.journal_error.as_deref().unwrap_or_default().into());

        let cp = ws.checkpoints();
        let rows: Vec<CheckpointRow> = cp
            .history
            .iter()
            .map(|c| CheckpointRow {
                id: c.id.as_str().into(),
                short_id: c.id.chars().take(8).collect::<String>().into(),
                message: c.message.as_str().into(),
                when: utc_minute(c.timestamp).into(),
            })
            .collect();
        w.set_checkpoints(ModelRc::new(VecModel::from(rows)));
        w.set_checkpoints_empty(!cp.has_history);
        w.set_checkpoint_error(cp.error.as_deref().unwrap_or_default().into());
        w.set_checkpoint_recorded(
            cp.last
                .as_ref()
                .map(|report| {
                    format!(
                        "Recorded checkpoint {}",
                        report.id.chars().take(8).collect::<String>()
                    )
                })
                .unwrap_or_default()
                .into(),
        );
        // Kit bound: the scene choices, and what the export would contain.
        let options: Vec<SelectOption> = ws
            .scenes()
            .into_iter()
            .map(|scene| SelectOption {
                value: scene.id.as_str().into(),
                label: format!("{} {}", scene.position, scene.title).into(),
                enabled: true,
            })
            .collect();
        if w.get_kit_bound_scene().is_empty()
            || !options.iter().any(|o| o.value == w.get_kit_bound_scene())
        {
            w.set_kit_bound_scene(options.last().map(|o| o.value.clone()).unwrap_or_default());
        }
        w.set_kit_scene_options(ModelRc::new(VecModel::from(options)));
        if ws.snapshot().is_some() {
            match ws.preview_kit(&self.kit_bound()) {
                Ok(p) => {
                    let last = p
                        .last_scene
                        .map(|s| format!("; the last scene with prose in the kit is {s}"))
                        .unwrap_or_default();
                    w.set_kit_preview(
                        format!(
                            "The kit goes {} (bound {}): {} of {} scenes, {} of {} chunks of prose{last}.",
                            p.description, p.upto, p.scenes, p.total_scenes, p.chunks, p.total_chunks
                        )
                        .into(),
                    );
                    w.set_kit_preview_problem(p.chunks == 0 && p.total_chunks > 0);
                }
                Err(error) => {
                    w.set_kit_preview(error.into());
                    w.set_kit_preview_problem(true);
                }
            }
        }
        let kits = ws.kits();
        w.set_kit_error(kits.error.as_deref().unwrap_or_default().into());
        w.set_diff_loaded(kits.diff.is_some());
        let entries: Vec<SharedString> = kits
            .diff
            .iter()
            .flatten()
            .map(|e| format!("{} {}  {}", e.change, e.table, e.id).into())
            .collect();
        w.set_diff_entries(ModelRc::new(VecModel::from(entries)));
        w.set_pending_loaded(cp.pending.is_some());
        w.set_pending_changes(cp.pending.as_deref().unwrap_or_default().into());
        if !cp
            .history
            .iter()
            .any(|c| c.id.as_str() == w.get_restore_id().as_str())
        {
            w.set_restore_id(SharedString::default());
        }
    }

    fn act(&self, action: impl FnOnce(&mut Workspace)) {
        action(&mut self.workspace.borrow_mut());
        self.sync();
    }

    pub fn save(&self) {
        let saved = {
            let mut ws = self.workspace.borrow_mut();
            if ws.desk().active_scene.is_none() {
                return;
            }
            ws.save()
        };
        self.sync();
        if saved {
            self.toasts.success("Scene saved");
        }
    }

    pub fn select_scene(&self, id: &str) {
        let opened = self.workspace.borrow_mut().open_scene(id);
        self.sync();
        if opened {
            self.window.invoke_focus_editor();
        }
    }

    fn edited(&self, text: &str) {
        self.workspace.borrow_mut().edit(text);
        self.sync();
        self.journal_timer.stop();
        self.journal_timer
            .start(TimerMode::SingleShot, JOURNAL_DEBOUNCE, flush_callback());
    }

    /// The kit bound as entered in the Kits panel.
    fn kit_bound(&self) -> KitBound {
        let w = &self.window;
        match w.get_kit_bound_mode().as_str() {
            "chapter" => {
                KitBound::ThroughChapter(w.get_kit_bound_chapter().trim().parse().unwrap_or(0))
            }
            "exact" => KitBound::Exact(w.get_kit_upto().to_string()),
            _ => KitBound::ThroughScene(w.get_kit_bound_scene().to_string()),
        }
    }

    /// Show what a Kits action did: the message on success, nothing on
    /// failure (the error is in the model and shown beside it).
    fn kit_done(&self, result: Result<(), String>, message: String) {
        self.window.set_kit_message(if result.is_ok() {
            message.into()
        } else {
            SharedString::default()
        });
        self.sync();
    }

    pub fn flush_journal(&self) {
        self.journal_timer.stop();
        self.act(|ws| ws.flush_journal());
    }

    fn project_action(&self, result: Result<(), String>, error_into_launcher: bool) {
        match result {
            Ok(()) => {
                self.window.set_launcher_error(SharedString::default());
                self.window.set_scene_error(SharedString::default());
            }
            Err(error) if error_into_launcher => self.window.set_launcher_error(error.into()),
            Err(error) => {
                self.toasts.error(error);
            }
        }
        self.sync();
    }
}

thread_local! {
    /// The one app of this thread, for callbacks that outlive a borrow
    /// (timers and shell actions).
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub fn with_app(f: impl FnOnce(&App)) {
    let app = APP.with(|slot| slot.borrow().clone());
    if let Some(app) = app {
        f(&app);
    }
}

fn flush_callback() -> impl FnMut() + 'static {
    || with_app(|app| app.act(|ws| ws.flush_journal()))
}

fn commands() -> Rc<Commands> {
    let action = |id: &str, label: &str, shortcut: Option<&str>, group: &str, run: fn(&App)| {
        let action = Action::new(id, label)
            .group(group)
            .on_invoke(move || with_app(run));
        match shortcut {
            Some(shortcut) => action.shortcut(shortcut),
            None => action,
        }
    };
    let actions = vec![
        action("file.save", "Save scene", Some("Ctrl S"), "File", App::save),
        action("file.close", "Close project", None, "File", |app| {
            let result = app.workspace.borrow_mut().close_project();
            app.project_action(result, false);
        }),
        action(
            "view.theme",
            "Toggle dark theme",
            Some("Ctrl Shift D"),
            "View",
            |app| {
                let dark = !app.window.global::<Theme>().get_dark();
                app.window.set_theme(if dark {
                    ThemeName::Dark
                } else {
                    ThemeName::Light
                });
            },
        ),
        action(
            "go.editor",
            "Focus the scene editor",
            Some("Ctrl E"),
            "Go",
            |app| {
                app.window.set_view("desk".into());
                app.window.invoke_focus_editor();
            },
        ),
        action("go.desk", "Show the Desk", Some("Ctrl 1"), "Go", |app| {
            app.window.set_view("desk".into())
        }),
        action(
            "go.checkpoints",
            "Show Checkpoints",
            Some("Ctrl 2"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_checkpoints());
                app.window.set_view("checkpoints".into());
            },
        ),
        action(
            "go.kits",
            "Show Kits and publishing",
            Some("Ctrl 3"),
            "Go",
            |app| app.window.set_view("kits".into()),
        ),
    ];
    Rc::new(Commands::new(
        actions,
        vec![
            Menu::new(
                "file",
                "File",
                vec![MenuItem::of("file.save"), MenuItem::of("file.close")],
            ),
            Menu::new("view", "View", vec![MenuItem::of("view.theme")]),
            Menu::new(
                "go",
                "Go",
                vec![
                    MenuItem::of("go.desk"),
                    MenuItem::of("go.checkpoints"),
                    MenuItem::of("go.kits"),
                    MenuItem::of("go.editor"),
                ],
            ),
        ],
    ))
}

fn wire(app: &Rc<App>) {
    let w = &app.window;
    w.on_browse_folder(|| {
        with_app(|app| {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Choose a project folder")
                .pick_folder()
            {
                app.window
                    .set_launcher_path(folder.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_create_project(|path, title, kind| {
        with_app(|app| {
            let result =
                app.workspace
                    .borrow_mut()
                    .create_project(path.trim(), title.trim(), &kind);
            app.project_action(result, true);
        })
    });
    w.on_open_project(|path| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().open_project(path.trim());
            app.project_action(result, true);
        })
    });
    w.on_select_scene(|id| with_app(|app| app.select_scene(&id)));
    w.on_create_scene(|title, chapter, number| {
        with_app(|app| {
            let parsed = chapter
                .trim()
                .parse::<u32>()
                .ok()
                .zip(number.trim().parse::<u16>().ok());
            let result = match parsed {
                Some((chapter, number)) => {
                    app.workspace
                        .borrow_mut()
                        .create_scene(title.trim(), chapter, number)
                }
                None => Err("Chapter and scene must be whole numbers".to_string()),
            };
            match result {
                Ok(()) => {
                    app.window.set_scene_error(SharedString::default());
                    app.window.set_new_scene_title(SharedString::default());
                }
                Err(error) => app.window.set_scene_error(error.into()),
            }
            app.sync();
        })
    });
    w.on_draft_edited(|text| with_app(|app| app.edited(&text)));
    w.on_save(|| with_app(App::save));
    w.on_confirm_navigation(|| {
        with_app(|app| {
            let switched = app.workspace.borrow_mut().confirm_navigation();
            app.sync();
            if switched {
                app.window.invoke_focus_editor();
            } else {
                app.toasts
                    .error("That scene no longer exists. Your draft is kept.");
            }
        })
    });
    w.on_cancel_navigation(|| with_app(|app| app.act(|ws| ws.cancel_navigation())));
    w.on_restore_recovery(|| with_app(|app| app.act(|ws| ws.restore_recovery())));
    w.on_discard_recovery(|| with_app(|app| app.act(|ws| ws.discard_recovery())));
    w.on_dismiss_save_error(|| with_app(|app| app.act(|ws| ws.clear_error())));

    w.on_export_kit(|scope, _mode, out| {
        with_app(|app| {
            let bound = app.kit_bound();
            let result = if scope == "author" {
                app.workspace
                    .borrow_mut()
                    .export_kit("author", "", out.trim())
            } else {
                app.workspace
                    .borrow_mut()
                    .export_kit_through(&scope, &bound, out.trim())
            };
            app.kit_done(result, format!("Exported to {}", out.trim()));
        })
    });
    w.on_kit_bound_changed(|| with_app(App::sync));
    w.on_publish(|format, out| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().publish(&format, out.trim());
            app.kit_done(result, format!("Published to {}", out.trim()));
        })
    });
    w.on_import_kit(|path, manuscript| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().import(path.trim(), manuscript);
            let summary = app
                .workspace
                .borrow()
                .kits()
                .imported
                .as_ref()
                .map(|r| {
                    format!(
                        "Imported {} scenes, {} facts, {} entities",
                        r.scenes, r.facts, r.entities
                    )
                })
                .unwrap_or_default();
            app.kit_done(result, summary);
        })
    });
    w.on_diff_kits(|a, b| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().diff_kits(a.trim(), b.trim());
            let count = app
                .workspace
                .borrow()
                .kits()
                .diff
                .as_ref()
                .map(Vec::len)
                .unwrap_or(0);
            app.kit_done(result, format!("{count} differences"));
        })
    });
    w.on_browse_into(|field| {
        with_app(|app| {
            let Some(folder) = rfd::FileDialog::new()
                .set_title("Choose a folder")
                .pick_folder()
            else {
                return;
            };
            let folder: SharedString = folder.to_string_lossy().as_ref().into();
            match field.as_str() {
                "kit-out" => app.window.set_kit_out(folder),
                "publish-out" => app.window.set_publish_out(folder),
                "import-path" => app.window.set_import_path(folder),
                "diff-a" => app.window.set_diff_a(folder),
                "diff-b" => app.window.set_diff_b(folder),
                _ => {}
            }
        })
    });

    w.on_record_checkpoint(|message| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().checkpoint(message.trim());
            match result {
                Ok(()) => app.window.set_checkpoint_message(SharedString::default()),
                Err(error) => {
                    app.toasts.error(error);
                }
            }
            app.sync();
        })
    });
    w.on_show_pending_changes(|| with_app(|app| app.act(|ws| ws.load_pending_changes())));
    w.on_browse_restore_destination(|| {
        with_app(|app| {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Choose an empty folder for the restored copy")
                .pick_folder()
            {
                app.window
                    .set_restore_destination(folder.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_restore_checkpoint(|id, destination| {
        with_app(|app| {
            let result = app
                .workspace
                .borrow_mut()
                .restore_checkpoint(&id, &destination);
            match result {
                Ok(()) => {
                    app.window.set_restore_destination(SharedString::default());
                    app.window.set_view("desk".into());
                    app.toasts
                        .success("Restored. You are now working in the restored copy.");
                }
                Err(error) => {
                    app.toasts.error(error);
                }
            }
            app.sync();
        })
    });

    // Closing the window never drops prose silently: the draft is journaled
    // first, and a dirty Desk keeps the window open and says why.
    w.window().on_close_requested(|| {
        let mut response = slint::CloseRequestResponse::HideWindow;
        with_app(|app| {
            app.flush_journal();
            if app.workspace.borrow().is_dirty() {
                app.toasts.warning("This scene has unsaved changes. Save it, or switch scenes and choose Discard, before closing.");
                response = slint::CloseRequestResponse::KeepWindowShown;
            }
        });
        response
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dark = false;
    let mut selftest_dir = None;
    let mut open_path: Option<String> = None;
    let mut open_scene: Option<String> = None;
    let mut journal_dir: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dark" => dark = true,
            "--selftest" => selftest_dir = args.next(),
            "--open" => open_path = args.next(),
            "--scene" => open_scene = args.next(),
            "--journal" => journal_dir = args.next(),
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }

    // The self-test keeps its journal with its scratch project, so it never
    // touches the author's real draft journal.
    let journal = match (&journal_dir, &selftest_dir) {
        (Some(dir), _) => DraftJournalState::open(dir.into()),
        (None, Some(dir)) => DraftJournalState::open(std::path::Path::new(dir).join("journal")),
        (None, None) => DraftJournalState::open_default(),
    };

    let window = AppWindow::new()?;
    window.install_runtime();
    let toasts = tools_frontend_slint::install_toasts(&window);
    window.set_theme(if dark {
        ThemeName::Dark
    } else {
        ThemeName::Light
    });
    let app = Rc::new(App {
        window,
        workspace: RefCell::new(Workspace::new(journal)),
        toasts,
        journal_timer: Timer::default(),
    });
    APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
    app.window.set_commands(commands());
    wire(&app);
    app.sync();
    if let Some(path) = open_path {
        let result = app.workspace.borrow_mut().open_project(&path);
        app.project_action(result, true);
        if let Some(title) = open_scene {
            let id = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .find(|scene| scene.title == title)
                .map(|scene| scene.id.clone());
            match id {
                Some(id) => app.select_scene(&id),
                None => eprintln!("no scene titled {title:?} in {path}"),
            }
        }
    }
    app.window.show()?;
    if app.workspace.borrow().desk().active_scene.is_some() {
        app.window.invoke_focus_editor();
    }

    let outcome = Rc::new(RefCell::new(None));
    if let Some(dir) = selftest_dir {
        selftest::run(app.clone(), dir, outcome.clone());
    }
    slint::run_event_loop()?;
    APP.with(|slot| slot.borrow_mut().take());
    match outcome.borrow().as_ref() {
        Some(false) => std::process::exit(1),
        _ => Ok(()),
    }
}

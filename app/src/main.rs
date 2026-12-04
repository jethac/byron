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
//! - `--workflow <dir>`: the synthetic author workflow from #92 (canon with
//!   citations, a fix-it fork, divergence review, kits, publishing,
//!   checkpoint restore) as one continuous run, with its evidence in `<dir>`.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod screenshots;
mod selftest;
mod ui_ext;
mod workflow;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use byron_app::prefs::WindowPlace;
use byron_app::recovery::DraftJournalState;
use byron_app::workspace::{
    CloseChoice, CloseTarget, FactInput, KitBound, PhaseInput, PlanInput, PlanLink, PlanNodeRow,
    SaveState, Workspace,
};
use byron_studio::{EntityKind, Fact, FactObject, NoteVisibility, Provenance};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tools_frontend_slint::toasts::ToastManager;
use tools_frontend_slint::{Action, Commands, Menu, MenuItem, ShellWindow, ThemeName};

slint::include_modules!();
tools_frontend_slint::shell_window!(AppWindow);
tools_frontend_slint::thread_map!(AppWindow);
tools_frontend_slint::thread_map!(MapWindow);

/// How long typing must pause before the draft is journaled. The same
/// interval the former React editor used.
const JOURNAL_DEBOUNCE: Duration = Duration::from_millis(300);

pub struct App {
    pub window: AppWindow,
    pub workspace: RefCell<Workspace>,
    pub toasts: ToastManager,
    journal_timer: Timer,
    /// Machine settings (B-47): providers, their keys and role bindings.
    pub settings: RefCell<byron_app::settings::Settings>,
    /// Story Lines in its own window (B-49), when it is open.
    pub lines_window: RefCell<Option<MapWindow>>,
    /// What the app remembers between launches (theme, project, layout),
    /// and the folder it is kept in.
    pub prefs: RefCell<byron_app::prefs::Prefs>,
    pub prefs_dir: std::path::PathBuf,
    commands: Rc<Commands>,
    /// Whether the published commands were computed with a project open.
    commands_for_open: std::cell::Cell<bool>,
    /// Caret byte offset in the Desk editor for B-14 caret-level canon.
    pub caret_offset: std::cell::Cell<usize>,
    /// Item IDs excluded from the Assist context preview (B-38).
    pub assist_excluded: RefCell<Vec<String>>,
    /// Snapshot of all preview items (including excluded ones so they can be re-included).
    pub assist_all_items: RefCell<Vec<AssistItemRow>>,
    /// Story Lines filter toggles.
    pub lines_show_planned: std::cell::Cell<bool>,
    pub lines_show_offstage: std::cell::Cell<bool>,
}

/// `YYYY-MM-DD HH:MM` in UTC for a Unix timestamp, without a date crate.
pub fn utc_minute(timestamp: i64) -> String {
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
                ..SceneRow::default()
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
        w.set_pending_close(
            match desk.pending_close {
                Some(CloseTarget::Project) => "project",
                Some(CloseTarget::Window) => "window",
                None => "",
            }
            .into(),
        );
        w.set_pending_title(pending_title.into());
        w.set_recovery_offered(desk.recovery.is_some());
        let waiting: Vec<SceneRow> = ws
            .drafts_waiting()
            .into_iter()
            .map(|(id, title)| SceneRow {
                id: id.into(),
                title: title.into(),
                ..SceneRow::default()
            })
            .collect();
        w.set_drafts_waiting(ModelRc::new(VecModel::from(waiting)));
        w.set_recovery_detail(
            desk.recovery
                .as_ref()
                .map(|record| {
                    let conflict = if ws.recovery_base_changed() {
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
        self.sync_canon(&ws);
        self.sync_returns(&ws);
        self.sync_action(&ws);
        self.sync_ledger(&ws);
        self.sync_assist(&ws);
        self.sync_markers(&ws);
        self.sync_names(&ws);
        self.sync_plan(&ws);
        self.sync_checks(&ws);
        self.sync_voices(&ws);
        self.sync_settings();
        self.sync_lines(&ws);
        let notes: Vec<SharedString> = ws
            .notebook()
            .notes
            .iter()
            .map(|note| note.body.as_str().into())
            .collect();
        w.set_notebook_notes(ModelRc::new(VecModel::from(notes)));
        w.set_notebook_error(
            ws.notebook()
                .error
                .as_ref()
                .map(|e| format!("{} {}", e.message, e.next))
                .unwrap_or_default()
                .into(),
        );
        // The registry actions are available only with a project open; the
        // shell reads availability when the commands are published.
        let open = snapshot.is_some();
        if self.commands_for_open.replace(open) != open {
            w.set_commands(self.commands.clone());
        }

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
                    let clean_bound = p
                        .upto
                        .trim_end_matches(".4294967295")
                        .trim_end_matches(".65535");
                    w.set_kit_preview(
                        format!(
                            "The kit goes {} (bound {}): {} of {} scenes, {} of {} chunks of prose{last}.",
                            p.description, clean_bound, p.scenes, p.total_scenes, p.chunks, p.total_chunks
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
        ui_ext::sync_extended(self, &ws);
        let visibilities: Vec<SharedString> = w
            .get_scene_markers()
            .iter()
            .map(|row| {
                let visibility = ws
                    .snapshot()
                    .and_then(|snapshot| {
                        snapshot
                            .markers
                            .iter()
                            .find(|marker| marker.id.as_str() == row.id.as_str())
                    })
                    .map(|marker| marker.note_visibility)
                    .unwrap_or(NoteVisibility::Author);
                match visibility {
                    NoteVisibility::Reader => "reader".into(),
                    NoteVisibility::Translator => "translator".into(),
                    NoteVisibility::Author => "author".into(),
                }
            })
            .collect();
        w.set_marker_visibilities(ModelRc::new(VecModel::from(visibilities)));
    }

    /// The open scene's markers, as marks over its text and as rows for
    /// the ones that wait.
    fn sync_markers(&self, ws: &Workspace) {
        let w = &self.window;
        // What a new marker can be linked to: threads with a place in the
        // story, and every fact, in the author's words.
        let option = |value: &str, label: String| SelectOption {
            value: value.into(),
            label: label.into(),
            enabled: true,
        };
        let mut threads = vec![option("", "No thread".to_string())];
        let mut facts = vec![option("", "No fact".to_string())];
        if let Some(snapshot) = ws.snapshot() {
            let name = |id: &str| {
                snapshot
                    .entities
                    .iter()
                    .find(|e| e.id.as_str() == id)
                    .map(|e| e.canonical.clone())
                    .unwrap_or_else(|| id.to_string())
            };
            for thread in &snapshot.threads {
                if thread.opened_at.is_some() {
                    threads.push(option(thread.id.as_str(), thread.title.clone()));
                }
            }
            for fact in &snapshot.facts {
                let object = match &fact.object {
                    byron_studio::FactObject::Entity(id) => name(id.as_str()),
                    byron_studio::FactObject::Literal(text) => text.clone(),
                };
                facts.push(option(
                    fact.id.as_str(),
                    format!(
                        "{} · {} · {object}",
                        name(fact.subject.as_str()),
                        fact.predicate
                    ),
                ));
            }
        }
        w.set_marker_thread_options(ModelRc::new(VecModel::from(threads)));
        w.set_marker_fact_options(ModelRc::new(VecModel::from(facts)));
        let markers = ws.markers();
        let words = |kind: &str| match kind {
            "foreshadow" => "Foreshadowing",
            "payoff" => "Payoff",
            "motif" => "Motif",
            "wordplay" => "Wordplay",
            "meaningful_name" => "Meaningful name",
            "load_bearing" => "Load-bearing",
            _ => "Note",
        };
        // Markers point into the saved text, so they show only while the
        // draft is saved; early names point into the draft itself.
        let clean = ws.desk().save_state == SaveState::Clean;
        let mut marks: Vec<EditorMark> = markers
            .marks
            .iter()
            .filter(|_| clean)
            .map(|mark| EditorMark {
                start: mark.start as i32,
                end: mark.end as i32,
                style: if mark.kind == "load_bearing" {
                    MarkStyle::Warning
                } else {
                    MarkStyle::Glossary
                },
                label: if mark.note.is_empty() {
                    words(&mark.kind).into()
                } else {
                    format!("{}: {}", words(&mark.kind), mark.note).into()
                },
                target: mark.id.as_str().into(),
                interactive: false,
                ..Default::default()
            })
            .collect();
        let here = ws.here();
        marks.extend(here.early.iter().map(|name| EditorMark {
            start: name.byte_start as i32,
            end: name.byte_end as i32,
            style: MarkStyle::Squiggle,
            label: format!("Early name: {}", name.reason).into(),
            target: SharedString::default(),
            interactive: false,
            ..Default::default()
        }));
        w.set_scene_marks(ModelRc::new(VecModel::from(marks)));
        let early: Vec<SharedString> = here
            .early
            .iter()
            .map(|name| name.reason.as_str().into())
            .collect();
        w.set_early_names(ModelRc::new(VecModel::from(early)));
        w.set_here_at(here.at.as_str().into());
        let rows: Vec<HereRow> = here
            .entities
            .iter()
            .map(|e| {
                let mut known = if e.met {
                    format!("Known as {}", e.known_as.join(" · "))
                } else {
                    "Not met by the reader yet".to_string()
                };
                if e.met && e.known_as.is_empty() {
                    known = "Met, by no name yet".to_string();
                }
                if !e.no_longer_known_as.is_empty() {
                    known.push_str(&format!("; no longer {}", e.no_longer_known_as.join(", ")));
                }
                HereRow {
                    id: e.id.as_str().into(),
                    name: e.name.as_str().into(),
                    known: known.into(),
                    facts: e
                        .true_here
                        .iter()
                        .map(|f| format!("True here: {f}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into(),
                    voice: e.voice.as_deref().unwrap_or_default().into(),
                    later: e
                        .later
                        .iter()
                        .map(|f| format!("Later, at {}: {}", f.revealed_at, f.statement))
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into(),
                    ..HereRow::default()
                }
            })
            .collect();
        w.set_here_rows(ModelRc::new(VecModel::from(rows)));
        let waiting: Vec<WaitingMarkerRow> = markers
            .waiting
            .iter()
            .map(|marker| WaitingMarkerRow {
                proposal: marker.proposal.as_str().into(),
                summary: format!(
                    "{}, was on “{}”{}",
                    words(&marker.kind),
                    marker.was_on,
                    if marker.note.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", marker.note)
                    }
                )
                .into(),
                kind: words(&marker.kind).into(),
                was_on: marker.was_on.as_str().into(),
                note: marker.note.as_str().into(),
                ..WaitingMarkerRow::default()
            })
            .collect();
        w.set_waiting_markers(ModelRc::new(VecModel::from(waiting)));
        let (error, next) = markers
            .error
            .as_ref()
            .map(|e| (e.message.clone(), e.next.clone()))
            .unwrap_or_default();
        w.set_marker_error(error.into());
        w.set_marker_next(next.into());
    }

    /// Run one of the marker buttons, then say what happened.
    fn marker_button(
        &self,
        done: &str,
        run: impl FnOnce(&mut Workspace) -> Result<(), byron_app::actions::ActionError>,
    ) -> bool {
        let result = run(&mut self.workspace.borrow_mut());
        self.sync();
        self.window.set_announce(
            match &result {
                Ok(()) => done.to_string(),
                Err(refused) => format!("{} {}", refused.message, refused.next),
            }
            .into(),
        );
        result.is_ok()
    }

    /// Names over time and the reader preview, on the Canon panel.
    fn sync_names(&self, ws: &Workspace) {
        let w = &self.window;
        let lines = |items: Vec<String>| {
            ModelRc::new(VecModel::from(
                items
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            ))
        };
        let recorded = ws
            .snapshot()
            .map(|snapshot| {
                snapshot
                    .aliases
                    .iter()
                    .map(|alias| {
                        let owner = snapshot
                            .entities
                            .iter()
                            .find(|e| e.id == alias.entity)
                            .map(|e| e.canonical.as_str())
                            .unwrap_or("?");
                        format!(
                            "{owner}: “{}” from {}{}{}",
                            alias.name,
                            alias.known_from,
                            alias
                                .known_until
                                .map(|until| format!(" until {until}"))
                                .unwrap_or_default(),
                            alias
                                .register
                                .as_deref()
                                .map(|r| format!(" ({r})"))
                                .unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        w.set_alias_lines(lines(recorded));
        if let Some(first) = ws.snapshot().and_then(|s| s.entities.first())
            && w.get_alias_entity().is_empty()
        {
            w.set_alias_entity(first.id.as_str().into());
        }
        let names = ws.names();
        w.set_previewed_at(names.previewed_at.as_str().into());
        w.set_preview_entities(lines(names.known_entities.clone()));
        w.set_preview_facts(lines(names.known_facts.clone()));
        w.set_names_error(
            names
                .error
                .as_ref()
                .map(|e| format!("{} {}", e.message, e.next))
                .unwrap_or_default()
                .into(),
        );
    }

    /// The Ledger: what `thread_list` returned, in words.
    fn sync_ledger(&self, ws: &Workspace) {
        let w = &self.window;
        let ledger = ws.ledger();
        let rows: Vec<LedgerRow> = ledger
            .threads
            .iter()
            .map(|thread| {
                let state = match (thread.status.as_str(), thread.overdue) {
                    ("open", true) => "Overdue",
                    ("open", false) => "Open",
                    ("idea", _) => "Idea",
                    ("paid", _) => "Paid",
                    _ => "Dropped",
                };
                let mut place = match (&thread.opened_at, &thread.paid_at) {
                    (None, _) => "No place in the story yet".to_string(),
                    (Some(opened), None) => format!("Opens at {opened}"),
                    (Some(opened), Some(paid)) => format!("Opens at {opened}, paid at {paid}"),
                };
                if let (Some(gap), "open") = (thread.max_gap, thread.status.as_str()) {
                    place.push_str(&format!(
                        " · overdue after {gap} quiet chapter{}",
                        if gap == 1 { "" } else { "s" }
                    ));
                }
                LedgerRow {
                    id: thread.id.as_str().into(),
                    title: thread.title.as_str().into(),
                    status: thread.status.as_str().into(),
                    state: state.into(),
                    r#where: place.into(),
                    attention: thread.attention.join(" ").into(),
                    notes: thread.notes.as_str().into(),
                    overdue: thread.overdue,
                    load_bearing: thread.load_bearing,
                    ..LedgerRow::default()
                }
            })
            .collect();
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        w.set_ledger_summary(
            format!(
                "{} · {} open · {} overdue · {} paid · {} dropped",
                plural(ledger.ideas, "idea", "ideas"),
                ledger.open,
                ledger.overdue,
                ledger.paid,
                ledger.dropped
            )
            .into(),
        );
        let selected = w.get_ledger_selected();
        let status = ledger
            .threads
            .iter()
            .find(|thread| thread.id.as_str() == selected.as_str())
            .map(|thread| thread.status.clone());
        if status.is_none() {
            w.set_ledger_selected(SharedString::default());
        }
        w.set_ledger_selected_status(status.unwrap_or_default().into());
        w.set_ledger_rows(ModelRc::new(VecModel::from(rows)));
        let (error, next) = ledger
            .error
            .as_ref()
            .map(|e| (e.message.clone(), e.next.clone()))
            .unwrap_or_default();
        w.set_ledger_error(error.into());
        w.set_ledger_next(next.into());
    }

    /// The Assist panel, from the workspace's one request.
    fn sync_assist(&self, ws: &Workspace) {
        let w = &self.window;
        let assist = ws.assist();
        let scene = ws.desk().active_scene.clone();
        let label = match scene
            .as_deref()
            .and_then(|id| ws.scenes().into_iter().find(|s| s.id == id))
        {
            Some(scene) => format!(
                "Scene {} \u{201c}{}\u{201d}: its saved text is what is sent, never an unsaved draft.",
                scene.position, scene.title
            ),
            None => "Open a scene on the Desk first.".to_string(),
        };
        w.set_assist_scene_label(label.into());
        let preview = assist.preview.as_ref().map(|p| &p["preview"]);
        w.set_assist_previewed(preview.is_some());
        if let Some(preview) = preview {
            w.set_assist_config(
                format!(
                    "{} at {}, model {}, up to {} tokens back",
                    preview["provider"].as_str().unwrap_or_default(),
                    preview["endpoint"].as_str().unwrap_or_default(),
                    preview["model"].as_str().unwrap_or_default(),
                    preview["budget_tokens"]
                )
                .into(),
            );
            let items: Vec<SharedString> = preview["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    format!(
                        "{} ({} characters): {}",
                        item["label"].as_str().unwrap_or_default(),
                        item["characters"],
                        item["text"]
                            .as_str()
                            .unwrap_or_default()
                            .chars()
                            .take(160)
                            .collect::<String>()
                    )
                    .into()
                })
                .collect();
            w.set_assist_items(ModelRc::new(VecModel::from(items)));
            w.set_assist_estimate(
                format!(
                    "{} characters in all, about {} tokens.",
                    preview["characters"], preview["estimated_tokens"]
                )
                .into(),
            );
            let messages: Vec<String> = preview["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    format!(
                        "[{}]\n{}",
                        m["role"].as_str().unwrap_or_default(),
                        m["content"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            w.set_assist_messages(messages.join("\n\n").into());
        }
        w.set_assist_sending(assist.sending.is_some());
        let response = assist.response.as_ref();
        w.set_assist_answered(response.is_some());
        if let Some(response) = response {
            let text = response["text"].as_str().unwrap_or_default();
            // The scratch text is the author's to edit: it is set only when
            // a new answer arrives.
            if w.get_assist_response_for() != response["request_id"].to_string() {
                w.set_assist_response(text.into());
                w.set_assist_response_for(response["request_id"].to_string().into());
            }
            let suggestions: Vec<AssistSuggestion> = response["suggestions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    let index = s["index"].as_u64().unwrap_or_default() as usize;
                    let name = |key: &str, fallback: &serde_json::Value| -> String {
                        s[key]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| fallback.to_string())
                    };
                    AssistSuggestion {
                        index: index as i32,
                        text: format!(
                            "{} · {} · {} (true from {}, revealed at {})",
                            name("subject_name", &s["subject"]),
                            s["predicate"].as_str().unwrap_or_default(),
                            name("object_name", &s["object"]),
                            s["true_from"].as_str().unwrap_or_default(),
                            s["revealed_at"].as_str().unwrap_or_default()
                        )
                        .into(),
                        acceptable: s["acceptable"] == serde_json::Value::Bool(true),
                        accepted: assist.accepted.contains(&index),
                    }
                })
                .collect();
            w.set_assist_suggestions(ModelRc::new(VecModel::from(suggestions)));
        } else {
            w.set_assist_suggestions(ModelRc::default());
        }
        w.set_assist_can_keep(
            response.is_some_and(|r| r["sent"] == serde_json::Value::Bool(true))
                && assist.operation != "extract",
        );
        w.set_assist_kept(assist.kept);
        let (error, next) = assist
            .error
            .as_ref()
            .map(|e| (e.message.clone(), e.next.clone()))
            .unwrap_or_default();
        w.set_assist_error(error.into());
        w.set_assist_next(next.into());
    }

    /// Ask from where the Desk is, unless the author has typed a point.
    /// Also pre-fill the Rewrite selection field if the Desk editor has a selection.
    pub fn prefill_assist(&self) {
        let a = self.window.get_editor_anchor_offset().max(0) as usize;
        let c = self.window.get_editor_cursor_offset().max(0) as usize;
        let (s, e) = (a.min(c), a.max(c));
        if e > s {
            let draft = self.workspace.borrow().desk().draft.clone();
            if e <= draft.len() && draft.is_char_boundary(s) && draft.is_char_boundary(e) {
                self.window.set_assist_selection(draft[s..e].into());
            }
        }
        if self.window.get_assist_at() != "" {
            return;
        }
        let ws = self.workspace.borrow();
        let at = ws
            .desk()
            .active_scene
            .as_deref()
            .and_then(|id| ws.scenes().into_iter().find(|s| s.id == id))
            .map(|scene| scene.position.to_string())
            .unwrap_or_else(|| "1.1.1".to_string());
        self.window.set_assist_at(at.into());
    }

    /// Send the previewed request on a thread of its own, so the window
    /// stays live while the model answers.
    fn assist_send(&self) {
        let job = self.workspace.borrow_mut().assist_send();
        self.sync();
        let job = match job {
            Ok(job) => job,
            Err(refused) => {
                self.workspace.borrow_mut().assist_finished_refusal(refused);
                self.sync();
                return;
            }
        };
        self.window
            .set_announce("Sent. Waiting for the model.".into());
        std::thread::spawn(move || {
            let result = job.run();
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    let announce = match &result {
                        Ok(done) if done["suggestions"].is_array() => format!(
                            "{} suggested fact(s) came back.",
                            done["suggestions"]
                                .as_array()
                                .map(Vec::len)
                                .unwrap_or_default()
                        ),
                        Ok(_) => "The answer came back.".to_string(),
                        Err(refused) => format!("{} {}", refused.message, refused.next),
                    };
                    app.act(|ws| ws.assist_finished(result));
                    app.window.set_announce(announce.into());
                })
            });
        });
    }

    /// Fill the Ledger's edit form from the selected idea or thread, with a
    /// box for every entity, ticked for those it concerns.
    fn fill_thread_edit(&self) {
        let ws = self.workspace.borrow();
        let w = &self.window;
        let selected = w.get_ledger_selected();
        let Some(thread) = ws
            .ledger()
            .threads
            .iter()
            .find(|thread| thread.id.as_str() == selected.as_str())
        else {
            return;
        };
        w.set_thread_edit_title(thread.title.as_str().into());
        w.set_thread_edit_notes(thread.notes.as_str().into());
        w.set_thread_edit_opened(thread.opened_at.clone().unwrap_or_default().into());
        w.set_thread_edit_gap(
            thread
                .max_gap
                .map(|gap| gap.to_string())
                .unwrap_or_default()
                .into(),
        );
        w.set_thread_edit_load_bearing(thread.load_bearing);
        // Where the status buttons act: an idea is placed, and an open
        // thread paid, where the Desk is, unless a payoff is recorded.
        let here = ws
            .desk()
            .active_scene
            .as_deref()
            .and_then(|id| ws.scenes().into_iter().find(|s| s.id == id))
            .map(|scene| scene.position.to_string());
        let place = match thread.status.as_str() {
            "idea" => here,
            _ => thread.paid_at.clone().or(here).or(thread.opened_at.clone()),
        };
        w.set_thread_position(place.unwrap_or_else(|| "1.1.1".to_string()).into());
        let entities: Vec<ThreadEntityRow> = ws
            .snapshot()
            .map(|snapshot| {
                snapshot
                    .entities
                    .iter()
                    .map(|entity| ThreadEntityRow {
                        id: entity.id.as_str().into(),
                        name: entity.canonical.as_str().into(),
                        on: thread.entities.iter().any(|e| e.id == entity.id.as_str()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.set_thread_edit_entities(ModelRc::new(VecModel::from(entities)));
    }

    /// The Map and the Desk's plan context: what `plan_list` and
    /// `plan_context` returned, in words.
    fn sync_plan(&self, ws: &Workspace) {
        let w = &self.window;
        let plan = ws.plan();
        let rows: Vec<PlanRow> = plan
            .nodes
            .iter()
            .map(|node| {
                let span = match &node.until {
                    Some(until) => format!("{} – {until}", node.from),
                    None => format!("{} –", node.from),
                };
                PlanRow {
                    id: node.id.as_str().into(),
                    label: node.label.as_str().into(),
                    detail: plan_detail(node).into(),
                    span: span.into(),
                    status: node.status.as_str().into(),
                    summary: node.summary.as_str().into(),
                    depth: node.depth as i32,
                    is_leaf: true,
                    thread_count: node.threads.len() as i32,
                }
            })
            .collect();
        w.set_plan_rows(ModelRc::new(VecModel::from(rows)));
        let mut parents = vec![SelectOption {
            value: "__root__".into(),
            label: "Top level".into(),
            enabled: true,
        }];
        parents.extend(
            plan.nodes
                .iter()
                .filter(|node| node.id.as_str() != w.get_plan_id().as_str())
                .map(|node| SelectOption {
                    value: node.id.as_str().into(),
                    label: format!("{}{} ({})", "  ".repeat(node.depth), node.label, node.from)
                        .into(),
                    enabled: true,
                }),
        );
        if w.get_plan_parent().is_empty() {
            w.set_plan_parent("__root__".into());
        }
        w.set_plan_parent_options(ModelRc::new(VecModel::from(parents)));
        let threads: Vec<SelectOption> = ws
            .snapshot()
            .map(|snapshot| {
                snapshot
                    .threads
                    .iter()
                    .map(|thread| SelectOption {
                        value: thread.id.as_str().into(),
                        label: thread.title.as_str().into(),
                        enabled: true,
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.set_thread_options(ModelRc::new(VecModel::from(threads)));
        w.set_plan_error(
            plan.error
                .as_ref()
                .map(|e| format!("{} {}", e.message, e.next))
                .unwrap_or_default()
                .into(),
        );
        let context: Vec<SharedString> = plan
            .context
            .iter()
            .map(|node| {
                let mut line = format!("{} ({})", node.label, node.status);
                if !node.summary.is_empty() {
                    line.push_str(&format!(": {}", node.summary));
                }
                let links = plan_links(node);
                if !links.is_empty() {
                    line.push_str(&format!(" · {links}"));
                }
                line.into()
            })
            .collect();
        w.set_plan_context(ModelRc::new(VecModel::from(context)));
    }

    /// The continuity check's findings, in words.
    fn sync_checks(&self, ws: &Workspace) {
        let w = &self.window;
        let checks = ws.checks();
        let rows: Vec<FindingView> = checks
            .findings
            .iter()
            .map(|f| FindingView {
                id: f.id.as_str().into(),
                severity: match f.severity.as_str() {
                    "error" => "Error",
                    "warning" => "Warning",
                    _ => "Note",
                }
                .into(),
                rule: f.rule.as_str().into(),
                position: f.position.as_deref().unwrap_or_default().into(),
                heading: match &f.position {
                    Some(at) => format!("{} at {at}", f.rule.replace('_', " ")),
                    None => f.rule.replace('_', " "),
                }
                .into(),
                message: f.message.as_str().into(),
                evidence: f.evidence.join("; ").into(),
                fix: f.fix.as_deref().unwrap_or_default().into(),
                fixable: f.fix.is_some(),
            })
            .collect();
        let count = |name: &str| {
            checks
                .findings
                .iter()
                .filter(|f| f.severity == name)
                .count()
        };
        let plural = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        w.set_check_summary(
            format!(
                "{} · {} · {}",
                plural(count("error"), "error"),
                plural(count("warning"), "warning"),
                plural(count("info"), "note")
            )
            .into(),
        );
        w.set_check_ran(checks.ran);
        w.set_findings(ModelRc::new(VecModel::from(rows)));
        w.set_check_error(
            checks
                .error
                .as_ref()
                .map(|e| format!("{} {}", e.message, e.next))
                .unwrap_or_default()
                .into(),
        );
    }

    /// Show a panel. The palette, when it ran the command, gives the focus
    /// back to what had it as it closes; the panel takes it just after.
    pub fn show_view(&self, view: &str) {
        if view == "returns" {
            self.window.set_queue_tab("returns".into());
        } else if view == "check" && self.window.get_queue_tab().is_empty() {
            self.window.set_queue_tab("findings".into());
        }
        self.window.set_view(view.into());
        Timer::single_shot(Duration::ZERO, || {
            with_app(|app| app.window.invoke_focus_view());
        });
    }

    /// Story Lines, from what `story_lines` returned.
    fn sync_lines(&self, ws: &Workspace) {
        let w = &self.window;
        let lines = ws.story_lines();
        // Distinct colours for threads, in order; story words only.
        const COLOURS: [u32; 8] = [
            0x4e79a7, 0xf28e2b, 0x59a14f, 0xe15759, 0x76b7b2, 0xedc948, 0xb07aa1, 0x9c755f,
        ];
        let columns: Vec<SharedString> = lines
            .columns
            .iter()
            .map(|c| c.label.as_str().into())
            .collect();
        let threads: Vec<MapThread> = lines
            .threads
            .iter()
            .enumerate()
            .map(|(i, t)| MapThread {
                id: t.id.as_str().into(),
                label: t.title.as_str().into(),
                color: slint::Color::from_argb_encoded(0xff00_0000 | COLOURS[i % COLOURS.len()]),
                summary: format!("{}, {}", t.title, t.status).into(),
            })
            .collect();
        let spans: Vec<MapSpan> = lines
            .spans
            .iter()
            .map(|s| MapSpan {
                thread: s.thread as i32,
                from: s.from,
                to: s.to,
                style: match s.style.as_str() {
                    "overdue" => MapSpanStyle::Overdue,
                    "offstage" => MapSpanStyle::Offstage,
                    "continues" => MapSpanStyle::Continues,
                    "planned" => MapSpanStyle::Planned,
                    _ => MapSpanStyle::Written,
                },
                fixed: false,
                lane: 0.0,
            })
            .collect();
        let beats: Vec<MapBeat> = lines
            .beats
            .iter()
            .map(|b| MapBeat {
                id: b.id.as_str().into(),
                thread: b.thread as i32,
                at: b.at,
                kind: match b.kind.as_str() {
                    "raised" => MapBeatKind::Raised,
                    "paid" => MapBeatKind::Paid,
                    "dropped" => MapBeatKind::Dropped,
                    _ => MapBeatKind::Beat,
                },
                planned: b.planned,
                label: b.label.as_str().into(),
                text: SharedString::default(),
            })
            .collect();
        let shared: Vec<MapSharedScene> = lines
            .shared
            .iter()
            .map(|s| MapSharedScene {
                id: s.id.as_str().into(),
                at: s.at,
                threads: ModelRc::new(VecModel::from(
                    s.threads.iter().map(|t| *t as i32).collect::<Vec<_>>(),
                )),
                label: s.label.as_str().into(),
                text: s.text.as_str().into(),
            })
            .collect();
        let count = |status: &str| lines.threads.iter().filter(|t| t.status == status).count();
        w.set_lines_summary(
            match &lines.error {
                Some(e) => format!("{} {}", e.message, e.next),
                None => format!(
                    "{} threads across {} chapters · {} open · {} overdue · {} shared scenes",
                    lines.threads.len(),
                    lines.columns.len(),
                    count("open"),
                    count("overdue"),
                    lines.shared.len()
                ),
            }
            .into(),
        );
        let columns = ModelRc::new(VecModel::from(columns));
        let threads = ModelRc::new(VecModel::from(threads));
        let spans = ModelRc::new(VecModel::from(spans));
        let beats = ModelRc::new(VecModel::from(beats));
        let shared = ModelRc::new(VecModel::from(shared));
        if let Some(other) = self.lines_window.borrow().as_ref() {
            other.set_columns(columns.clone());
            other.set_threads(threads.clone());
            other.set_spans(spans.clone());
            other.set_beats(beats.clone());
            other.set_shared(shared.clone());
            other.set_summary(w.get_lines_summary());
            other
                .global::<Theme>()
                .set_dark(w.global::<Theme>().get_dark());
            if other.get_selected() != w.get_lines_selected() {
                other.set_selected(w.get_lines_selected());
            }
        }
        w.set_lines_window_open(self.lines_window.borrow().is_some());
        w.set_lines_columns(columns);
        w.set_lines_threads(threads);
        w.set_lines_spans(spans);
        w.set_lines_beats(beats);
        w.set_lines_shared(shared);
    }

    /// B-49: open Story Lines in its own window on another screen (or
    /// beside the main window when there is one screen). The Desk stays
    /// where it is.
    fn move_lines_to_window(&self) -> Result<(), String> {
        self.open_lines_window(None)
    }

    /// Open Story Lines' own window, at `place` when the layout saved one.
    fn open_lines_window(&self, place: Option<WindowPlace>) -> Result<(), String> {
        if self.lines_window.borrow().is_none() {
            let other = MapWindow::new().map_err(|e| e.to_string())?;
            other.install_thread_map();
            other.on_selection_changed(|id| {
                with_app(|app| {
                    if app.window.get_lines_selected() != id {
                        app.window.set_lines_selected(id);
                    }
                })
            });
            other.on_return_to_main(|| with_app(|app| app.close_lines_window()));
            other.on_open_item(|id| with_app(|app| app.open_line_item(&id)));
            other.window().on_close_requested(|| {
                with_app(|app| app.close_lines_window());
                slint::CloseRequestResponse::HideWindow
            });
            *self.lines_window.borrow_mut() = Some(other);
        }
        self.workspace.borrow_mut().refresh_story_lines();
        self.sync();
        let guard = self.lines_window.borrow();
        let other = guard.as_ref().expect("just made");
        other.show().map_err(|e| e.to_string())?;
        let main = self.window.window();
        let scale = main.scale_factor();
        let at = main.position().to_logical(scale);
        let size = main.size().to_logical(scale);
        let monitors = tools_frontend_slint::windows::monitors(main);
        match place {
            Some(place) => {
                other
                    .window()
                    .set_size(slint::LogicalSize::new(place.width, place.height));
                other
                    .window()
                    .set_position(slint::LogicalPosition::new(place.x, place.y));
            }
            None => {
                let (x, y) = tools_frontend_slint::windows::point_on_other_monitor(
                    &monitors,
                    (f64::from(at.x) + 40.0, f64::from(at.y) + 40.0),
                    40.0,
                )
                .unwrap_or((f64::from(at.x + size.width) + 16.0, f64::from(at.y)));
                other
                    .window()
                    .set_position(slint::LogicalPosition::new(x as f32, y as f32));
            }
        }
        other.invoke_focus_map();
        drop(guard);
        // The layout is kept: the next launch opens the window here again.
        let saved = self.lines_place();
        self.remember(|prefs| prefs.layout.story_lines_window = saved);
        let place = if monitors.len() > 1 {
            "on the other screen"
        } else {
            "beside this one"
        };
        self.window
            .set_announce(format!("Story Lines is in its own window, {place}").into());
        Ok(())
    }

    /// Where Story Lines' own window is now, if it is open.
    pub fn lines_place(&self) -> Option<WindowPlace> {
        let guard = self.lines_window.borrow();
        let window = guard.as_ref()?.window();
        let scale = window.scale_factor();
        let at = window.position().to_logical(scale);
        let size = window.size().to_logical(scale);
        Some(WindowPlace {
            x: at.x,
            y: at.y,
            width: size.width,
            height: size.height,
        })
    }

    /// Change what the app remembers and write it. A failed write is said
    /// once and changes nothing else.
    pub fn remember(&self, change: impl FnOnce(&mut byron_app::prefs::Prefs)) {
        let mut prefs = self.prefs.borrow_mut();
        let before = prefs.clone();
        change(&mut prefs);
        if *prefs != before
            && let Err(error) = prefs.save(&self.prefs_dir)
        {
            self.toasts
                .error(format!("Could not remember the layout and theme: {error}"));
        }
    }

    /// Put the saved layout back: Story Lines' own window where it was.
    pub fn restore_layout(&self) {
        let place = self.prefs.borrow().layout.story_lines_window;
        if let Some(place) = place
            && self.workspace.borrow().snapshot().is_some()
            && self.lines_window.borrow().is_none()
            && let Err(error) = self.open_lines_window(Some(place))
        {
            self.toasts
                .error(format!("Could not open the Story Lines window: {error}"));
        }
    }

    /// B-49: open the scene a Story Lines beat or shared scene is in, on
    /// the Desk in the main window.
    pub fn open_line_item(&self, item: &str) {
        let scene = self.workspace.borrow().story_lines_scene(item);
        match scene {
            Some(id) => {
                self.select_scene(&id);
                let title = self.workspace.borrow().desk().active_title.clone();
                self.window
                    .set_announce(format!("Opened {title} on the Desk").into());
            }
            None => {
                self.toasts
                    .error("Nothing is written there yet. Add a scene in that chapter first.");
            }
        }
    }

    /// Close Story Lines' own window; the main window still has it.
    fn close_lines_window(&self) {
        if let Some(other) = self.lines_window.borrow_mut().take() {
            let _ = other.hide();
        }
        self.remember(|prefs| prefs.layout.story_lines_window = None);
        self.window.set_lines_window_open(false);
        self.window
            .set_announce("Story Lines is back in the main window only".into());
    }

    /// The settings screen, from the settings model.
    fn sync_settings(&self) {
        let w = &self.window;
        let settings = self.settings.borrow();
        let rows: Vec<ProviderRow> = settings
            .providers
            .iter()
            .map(|p| ProviderRow {
                name: p.name.as_str().into(),
                detail: format!(
                    "{} at {} · {}",
                    p.model,
                    p.base_url,
                    match (&p.key_ref, p.key_stored) {
                        (None, _) => "needs no key".to_string(),
                        (Some(name), true) => format!("key {name} stored"),
                        (Some(name), false) => format!("key {name} not stored yet"),
                    }
                )
                .into(),
                kind: if p.key_ref.is_some() {
                    "OpenAI-compatible"
                } else {
                    "Local / Ollama"
                }
                .into(),
                model: p.model.as_str().into(),
                base_url: p.base_url.as_str().into(),
                key_name: p.key_ref.as_deref().unwrap_or_default().into(),
                key_stored: p.key_stored,
            })
            .collect();
        w.set_provider_rows(ModelRc::new(VecModel::from(rows)));
        let options: Vec<SelectOption> = settings
            .providers
            .iter()
            .map(|p| SelectOption {
                value: p.name.as_str().into(),
                label: p.name.as_str().into(),
                enabled: true,
            })
            .collect();
        for (get, set) in [
            (
                AppWindow::get_key_provider as fn(&AppWindow) -> SharedString,
                AppWindow::set_key_provider as fn(&AppWindow, SharedString),
            ),
            (AppWindow::get_bind_provider, AppWindow::set_bind_provider),
        ] {
            if !options.iter().any(|o| o.value == get(w)) {
                set(
                    w,
                    options.first().map(|o| o.value.clone()).unwrap_or_default(),
                );
            }
        }
        w.set_provider_options(ModelRc::new(VecModel::from(options)));
        let lines: Vec<SharedString> = settings
            .bindings
            .iter()
            .map(|b| {
                format!(
                    "{}: {} ({}), up to {} tokens",
                    b.role, b.provider, b.model, b.budget_tokens
                )
                .into()
            })
            .collect();
        w.set_binding_lines(ModelRc::new(VecModel::from(lines)));
        w.set_settings_error(settings.error.as_deref().unwrap_or_default().into());
    }

    /// Run a settings change, then say what happened. Never echoes a key.
    fn settings_done(&self, done: &str, result: Result<(), String>) {
        self.sync();
        match result {
            Ok(()) => self.window.set_announce(done.into()),
            Err(error) => self.window.set_announce(error.into()),
        }
    }

    /// Voice phases, in words.
    fn sync_voices(&self, ws: &Workspace) {
        let w = &self.window;
        let voices = ws.voices();
        let names: Vec<SelectOption> = w.get_entity_options().iter().collect();
        let rows: Vec<VoiceRow> = voices
            .phases
            .iter()
            .map(|phase| {
                // The picker's label tells namesakes apart.
                let who = names
                    .iter()
                    .find(|o| o.value == phase.entity.as_str())
                    .map(|o| o.label.to_string())
                    .or_else(|| phase.entity_name.clone())
                    .unwrap_or_else(|| phase.entity.clone());
                let span = match &phase.until {
                    Some(until) => format!("{} to {until}", phase.from),
                    None => format!("from {}, current", phase.from),
                };
                let span_copy = span.clone();
                let mut detail = span;
                let personality = phase.card_text("personality");
                if !personality.is_empty() {
                    detail.push_str(&format!(" · {personality}"));
                }
                if phase.examples_from_prose {
                    detail.push_str(" · examples from the manuscript");
                }
                VoiceRow {
                    id: phase.id.as_str().into(),
                    entity_id: phase.entity.as_str().into(),
                    title: format!("{who} · {}", phase.label).into(),
                    detail: detail.into(),
                    span: span_copy.into(),
                    has_card: !phase.card_text("description").is_empty() || !personality.is_empty(),
                    from_prose: phase.examples_from_prose,
                }
            })
            .collect();
        w.set_voice_rows(ModelRc::new(VecModel::from(rows)));
        w.set_voice_error(
            voices
                .error
                .as_ref()
                .map(|e| format!("{} {}", e.message, e.next))
                .unwrap_or_default()
                .into(),
        );
        if w.get_voice_entity().is_empty()
            && let Some(first) = names.first()
        {
            w.set_voice_entity(first.value.clone());
        }
    }

    /// Run the Map's save, then say what happened.
    fn plan_done(&self, result: Result<String, byron_app::actions::ActionError>) -> bool {
        self.sync();
        match &result {
            Ok(_) => {
                let count = self.workspace.borrow().plan().nodes.len();
                self.window.set_announce(
                    format!(
                        "Plan node saved. {count} plan {}",
                        if count == 1 { "node" } else { "nodes" }
                    )
                    .into(),
                );
            }
            Err(refused) => self
                .window
                .set_announce(format!("{} {}", refused.message, refused.next).into()),
        }
        result.is_ok()
    }

    /// Run one of the Ledger's buttons, then say what happened.
    fn ledger_button(
        &self,
        done: &str,
        run: impl FnOnce(&mut Workspace) -> Result<(), byron_app::actions::ActionError>,
    ) -> bool {
        let result = run(&mut self.workspace.borrow_mut());
        self.sync();
        match &result {
            Ok(()) => {
                self.fill_thread_edit();
                let summary = self.window.get_ledger_summary();
                self.window
                    .set_announce(format!("{done}. {summary}").into());
            }
            Err(refused) => self
                .window
                .set_announce(format!("{} {}", refused.message, refused.next).into()),
        }
        result.is_ok()
    }

    /// The action form: built from the registry's parameter list for the
    /// chosen action, with what it last returned.
    fn sync_action(&self, ws: &Workspace) {
        let w = &self.window;
        let Some(form) = ws.action_form() else {
            w.set_action_name(SharedString::default());
            w.set_action_fields(ModelRc::default());
            if w.get_view() == "action" {
                w.set_view("desk".into());
            }
            return;
        };
        let spec = form.action;
        // Typing must not rebuild the fields under the cursor: the model is
        // replaced only when another action is chosen.
        if w.get_action_name() != spec.name {
            let fields: Vec<ActionField> = spec
                .params
                .iter()
                .zip(&form.values)
                .map(|(param, value)| ActionField {
                    name: param.name.into(),
                    help: param.help.into(),
                    required: param.required,
                    value: value.as_str().into(),
                    kind: match param.kind {
                        byron_app::actions::ParamKind::Boolean => "boolean",
                        byron_app::actions::ParamKind::Integer => "integer",
                        _ => "string",
                    }
                    .into(),
                })
                .collect();
            w.set_action_fields(ModelRc::new(VecModel::from(fields)));
        }
        w.set_action_name(spec.name.into());
        w.set_action_title(spec.title.into());
        w.set_action_description(spec.description.into());
        w.set_action_writes(spec.previews());
        let outcome = ws.last_action().filter(|last| last.name == spec.name);
        w.set_action_ran(outcome.is_some());
        let (result, error, next) = match outcome.map(|last| &last.result) {
            Some(Ok(value)) => (
                serde_json::to_string_pretty(value).unwrap_or_default(),
                String::new(),
                String::new(),
            ),
            Some(Err(error)) => (String::new(), error.message.clone(), error.next.clone()),
            None => Default::default(),
        };
        w.set_action_result(result.into());
        w.set_action_error(error.into());
        w.set_action_next(next.into());
    }

    /// Choose a registry action, as the palette and the Actions menu do.
    pub fn open_action(&self, name: &str) {
        let _ = self.workspace.borrow_mut().open_action(name);
        // Through `show_view`: the palette that chose the action gives the
        // focus back to what had it as it closes, which is no longer shown.
        // Without a focused item the shell gets no keys and every shortcut
        // is dead until a click.
        self.show_view("action");
        self.sync();
        self.announce_action();
    }

    /// Say what the last action returned, in a line: the result is JSON on
    /// screen, which a screen reader should not have to read through to
    /// learn whether anything happened.
    fn announce_action(&self) {
        let ws = self.workspace.borrow();
        let Some(last) = ws.last_action() else {
            return;
        };
        let words = match &last.result {
            Err(refused) => format!("{}: {} {}", last.title, refused.message, refused.next),
            Ok(value) => {
                let preview = value["dry_run"] == true;
                let lists: Vec<String> = value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(key, value)| {
                        value
                            .as_array()
                            .map(|list| format!("{key}: {}", list.len()))
                    })
                    .collect();
                let what = match value["changed"].as_bool() {
                    Some(true) if preview => "would change the project".to_string(),
                    Some(true) => "done".to_string(),
                    Some(false) => "nothing to change".to_string(),
                    None if lists.is_empty() => "done".to_string(),
                    None => lists.join(", "),
                };
                format!(
                    "{}{}: {what}",
                    last.title,
                    if preview { ", preview" } else { "" }
                )
            }
        };
        self.window.set_announce(words.into());
    }

    pub fn act(&self, action: impl FnOnce(&mut Workspace)) {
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
        // A scene is opened to be written (or to answer the unsaved-work
        // question), so show the Desk whatever panel was in front.
        self.window.set_view("desk".into());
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

    /// Canon rows, entity choices and the divergence review.
    fn sync_canon(&self, ws: &Workspace) {
        let w = &self.window;
        let Some(snapshot) = ws.snapshot() else {
            w.set_facts(ModelRc::new(VecModel::from(Vec::<FactRow>::new())));
            w.set_is_fix_it(false);
            return;
        };
        // A name is not an identity: namesakes are told apart wherever an
        // entity is shown or picked, by kind and then by the end of the id.
        let shares = |e: &byron_studio::Entity, same_kind: bool| {
            snapshot
                .entities
                .iter()
                .filter(|o| o.canonical == e.canonical && (!same_kind || o.kind == e.kind))
                .count()
                > 1
        };
        let label = |e: &byron_studio::Entity| {
            if shares(e, true) {
                let id = e.id.as_str();
                format!(
                    "{} ({}, …{})",
                    e.canonical,
                    byron_app_kind_word(e.kind),
                    &id[id.len().saturating_sub(4)..]
                )
            } else if shares(e, false) {
                format!("{} ({})", e.canonical, byron_app_kind_word(e.kind))
            } else {
                e.canonical.clone()
            }
        };
        let name = |id: &str| {
            snapshot
                .entities
                .iter()
                .find(|e| e.id.as_str() == id)
                .map(label)
                .unwrap_or_else(|| id.to_string())
        };
        let statement = |fact: &Fact| {
            let object = match &fact.object {
                FactObject::Literal(text) => text.clone(),
                FactObject::Entity(id) => name(id.as_str()),
            };
            format!(
                "{} · {} · {object}",
                name(fact.subject.as_str()),
                fact.predicate
            )
        };
        let options: Vec<SelectOption> = snapshot
            .entities
            .iter()
            .map(|e| SelectOption {
                value: e.id.as_str().into(),
                label: label(e).into(),
                enabled: true,
            })
            .collect();
        if !options.iter().any(|o| o.value == w.get_fact_subject()) {
            w.set_fact_subject(options.first().map(|o| o.value.clone()).unwrap_or_default());
        }
        w.set_entity_options(ModelRc::new(VecModel::from(options.clone())));
        let rows: Vec<FactRow> = snapshot
            .facts
            .iter()
            .map(|fact| {
                let provenance = match &fact.provenance {
                    Provenance::Author => "authored".to_string(),
                    Provenance::Imported { source } => format!("imported from {source}"),
                    Provenance::Extracted { model, .. } => format!("extracted by {model}"),
                };
                let until = fact
                    .true_until
                    .map(|p| format!(" until {p}"))
                    .unwrap_or_default();
                let mut extra = String::new();
                if let Some(when) = &fact.when {
                    extra.push_str(&format!(" · in-world: {}", when.0));
                }
                match fact.confidence {
                    byron_studio::Confidence::Asserted => {}
                    byron_studio::Confidence::Proposed => extra.push_str(" · proposed"),
                    byron_studio::Confidence::Disputed => extra.push_str(" · disputed"),
                }
                if !fact.known_by.is_empty() {
                    let knowers: Vec<String> = fact
                        .known_by
                        .iter()
                        .map(|id| {
                            options
                                .iter()
                                .find(|o| o.value == id.as_str())
                                .map(|o| o.label.to_string())
                                .unwrap_or_else(|| id.as_str().to_string())
                        })
                        .collect();
                    extra.push_str(&format!(" · known by {}", knowers.join(", ")));
                }
                FactRow {
                    id: fact.id.as_str().into(),
                    statement: statement(fact).into(),
                    detail: format!(
                        "true from {}{until} · revealed at {} · {provenance}{extra}",
                        fact.true_from, fact.revealed_at
                    )
                    .into(),
                    note: fact.note.as_str().into(),
                    ..FactRow::default()
                }
            })
            .collect();
        w.set_facts(ModelRc::new(VecModel::from(rows)));
        let fact_options: Vec<SelectOption> = snapshot
            .facts
            .iter()
            .map(|fact| SelectOption {
                value: fact.id.as_str().into(),
                label: statement(fact).into(),
                enabled: true,
            })
            .collect();
        w.set_fact_options(ModelRc::new(VecModel::from(fact_options)));

        w.set_is_fix_it(ws.is_fix_it());
        let review = ws.divergences();
        w.set_divergence_error(review.error.as_deref().unwrap_or_default().into());
        w.set_divergence_loaded(review.report.is_some());
        w.set_reference_title(
            review
                .report
                .as_ref()
                .map(|r| r.reference.clone())
                .or_else(|| snapshot.project.source_path.clone())
                .unwrap_or_default()
                .into(),
        );
        let rows: Vec<DivergenceRowView> = review
            .report
            .iter()
            .flat_map(|report| report.rows.iter())
            .map(|row| DivergenceRowView {
                fact_id: row.fact.as_str().into(),
                kind: match row.kind.as_str() {
                    "added" => "Added",
                    "removed" => "Removed",
                    "changed" => "Changed",
                    _ => "Unchanged",
                }
                .into(),
                source: row.reference_text.as_str().into(),
                working: row.fix_it_text.as_str().into(),
                source_note: row.reference_note.as_str().into(),
                decision: row
                    .decision
                    .as_ref()
                    .map(|d| {
                        let verdict = if d.intentional {
                            "Intentional"
                        } else {
                            "Not intentional"
                        };
                        let stale = if d.stale {
                            " (out of date: the fact changed since)"
                        } else {
                            ""
                        };
                        format!("{verdict}: {}{stale}", d.reason)
                    })
                    .unwrap_or_default()
                    .into(),
                stale: row.decision.as_ref().is_some_and(|d| d.stale),
            })
            .collect();
        if !rows.iter().any(|r| r.fact_id == w.get_divergence_fact()) {
            w.set_divergence_fact(SharedString::default());
        }
        w.set_divergences(ModelRc::new(VecModel::from(rows)));
    }

    /// Translator notes, each with the current state of its target.
    fn sync_returns(&self, ws: &Workspace) {
        use byron_studio::translator_returns::TranslatorTargetStatus as Status;
        let w = &self.window;
        let returns = ws.translator_returns();
        let snapshot = ws.snapshot();
        let rows: Vec<ReturnNoteRow> = returns
            .notes
            .iter()
            .map(|note| {
                let target = if note.target.kind == "fact" {
                    let fact = snapshot
                        .and_then(|s| s.facts.iter().find(|f| f.id.as_str() == note.target.id));
                    match (fact, snapshot) {
                        (Some(fact), Some(s)) => {
                            let subject = s
                                .entities
                                .iter()
                                .find(|e| e.id == fact.subject)
                                .map(|e| e.canonical.as_str())
                                .unwrap_or("?");
                            format!("Fact: {subject} · {}", fact.predicate)
                        }
                        _ => format!("Fact {}", note.target.id),
                    }
                } else {
                    let position = note
                        .source
                        .as_ref()
                        .and_then(|s| s.get("position"))
                        .and_then(|p| p.as_str());
                    match position {
                        Some(position) => format!("Passage at {position}"),
                        None => format!("Passage {}", note.target.id),
                    }
                };
                let (status, problem) = match note.target_status {
                    Status::Verified => ("Matches what the translator saw", false),
                    Status::Unverified => (
                        "Exists, but the note carries no proof of what the translator saw",
                        true,
                    ),
                    Status::Edited => ("Changed since the translator saw it", true),
                    Status::Missing => ("No longer exists in this project", true),
                };
                ReturnNoteRow {
                    id: note.id.as_str().into(),
                    target: target.into(),
                    status: status.into(),
                    note: note.note.as_str().into(),
                    decision: match note.decision.as_deref() {
                        None => "",
                        Some("resolved") => "Resolved",
                        Some(_) => "Rejected",
                    }
                    .into(),
                    problem,
                    ..ReturnNoteRow::default()
                }
            })
            .collect();
        w.set_return_pending(rows.iter().filter(|r| r.decision.is_empty()).count() as i32);
        if !rows
            .iter()
            .any(|r| r.id == w.get_return_selected() && r.decision.is_empty())
        {
            w.set_return_selected(SharedString::default());
        }
        w.set_return_notes(ModelRc::new(VecModel::from(rows)));
        w.set_returns_error(returns.error.as_deref().unwrap_or_default().into());
        w.set_returns_message(
            match (&returns.error, returns.imported) {
                (None, Some(report)) => format!(
                    "Imported {} of {} notes; {} were already here.",
                    report.imported, report.total, report.duplicates
                ),
                _ => String::new(),
            }
            .into(),
        );
    }

    /// Add an entity from the Canon panel. A name that is taken is not an
    /// error to show in red: it is a question, asked with a notice.
    fn add_entity(&self, kind: EntityKind, name: &str, allow_same_name: bool) {
        let result =
            self.workspace
                .borrow_mut()
                .record_entity(None, kind, name, "", allow_same_name);
        let w = &self.window;
        w.set_namesake_name(SharedString::default());
        match result {
            Ok(id) => {
                w.set_entity_name(SharedString::default());
                w.set_fact_subject(id.as_str().into());
                w.set_announce(format!("Added {name}").into());
                self.canon_done(Ok(()));
            }
            Err(taken) if taken.next.contains("allow_same_name") => {
                w.set_namesake_name(name.into());
                w.set_namesake_kind(byron_app_kind_word(kind).into());
                w.set_announce(format!("{} Add a namesake, or cancel.", taken.message).into());
                self.canon_done(Ok(()));
            }
            Err(refused) => self.canon_done(Err(refused.to_string())),
        }
    }

    fn canon_done(&self, result: Result<(), String>) {
        self.window
            .set_canon_error(result.err().unwrap_or_default().into());
        self.sync();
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

    /// Close the project, asking first when a scene has unsaved changes.
    pub fn close_project(&self) {
        let result = self
            .workspace
            .borrow_mut()
            .request_close(CloseTarget::Project);
        match result {
            Ok(true) => self.project_action(Ok(()), false),
            Ok(false) => {
                // The question is on the Desk.
                self.window.set_view("desk".into());
                self.sync();
            }
            Err(error) => self.project_action(Err(error), false),
        }
    }

    /// The author answered the close question.
    fn resolve_close(&self, choice: &str) {
        let choice = match choice {
            "save" => CloseChoice::Save,
            "discard" => CloseChoice::Discard,
            _ => CloseChoice::Keep,
        };
        let result = self.workspace.borrow_mut().resolve_close(choice);
        match result {
            Ok(Some(CloseTarget::Window)) => {
                self.sync();
                // Nothing is unsaved now, so the window may go.
                let _ = self.window.hide();
                let _ = slint::quit_event_loop();
            }
            Ok(Some(CloseTarget::Project)) => self.project_action(Ok(()), false),
            Ok(None) => self.sync(),
            Err(error) => {
                self.toasts.error(format!(
                    "The scene was not saved, so nothing was closed: {error}"
                ));
                self.sync();
            }
        }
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
                // B-02: the project open now is the one to reopen next time.
                let open = self.workspace.borrow().project_path().map(str::to_string);
                self.remember(|prefs| prefs.last_project = open);
                self.sync();
                // The control that was focused (a launcher field or button)
                // is gone now. Without a focused item the window receives no
                // keys, so the shell's shortcuts would be dead until a click.
                self.window.invoke_focus_workspace();
                return;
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
        action(
            "file.close",
            "Close project",
            None,
            "File",
            App::close_project,
        ),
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
                let theme = if dark { "dark" } else { "light" };
                app.window.set_theme_choice(theme.into());
                app.remember(|prefs| prefs.theme = Some(theme.to_string()));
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
            app.window.set_view("desk".into());
            // Back at the Desk the keys go to the scene, if one is open.
            if app.window.get_active_scene() != "" {
                app.window.invoke_focus_editor();
            } else {
                app.window.invoke_focus_workspace();
            }
        }),
        action(
            "go.checkpoints",
            "Show Checkpoints",
            Some("Ctrl 2"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_checkpoints());
                app.show_view("checkpoints");
            },
        ),
        action(
            "go.kits",
            "Show Kits and publishing",
            Some("Ctrl 3"),
            "Go",
            |app| app.show_view("kits"),
        ),
        action(
            "go.canon",
            "Show Canon and the divergence review",
            Some("Ctrl 4"),
            "Go",
            |app| app.show_view("canon"),
        ),
        action(
            "go.returns",
            "Show translator returns",
            Some("Ctrl 5"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_translator_notes());
                app.show_view("returns");
            },
        ),
        action(
            "go.notebook",
            "Jot a note in the notebook",
            Some("Ctrl 7"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_notebook());
                app.show_view("notebook");
            },
        ),
        action(
            "go.lines",
            "Show Story Lines: every thread across the chapters",
            Some("Ctrl 0"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_story_lines());
                app.show_view("lines");
            },
        ),
        action(
            "desk.recovered",
            "Open the next scene with a recovered draft",
            None,
            "Go",
            |app| {
                let next = app.workspace.borrow().drafts_waiting().into_iter().next();
                match next {
                    Some((id, _)) => app.select_scene(&id),
                    None => {
                        app.toasts.info("No other scene has a recovered draft.");
                    }
                }
            },
        ),
        action(
            "lines.open",
            "Open the scene selected in Story Lines on the Desk",
            None,
            "Go",
            |app| {
                let item = app.window.get_lines_selected();
                app.open_line_item(&item);
            },
        ),
        action(
            "window.lines",
            "Move Story Lines to the other screen",
            None,
            "Go",
            |app| {
                if let Err(error) = app.move_lines_to_window() {
                    app.toasts
                        .error(format!("Could not open the window: {error}"));
                }
            },
        ),
        action(
            "go.settings",
            "Show settings: theme, providers and keys",
            None,
            "Go",
            |app| {
                app.settings.borrow_mut().refresh();
                app.sync();
                app.show_view("settings");
            },
        ),
        action("go.voices", "Show voice phases", None, "Go", |app| {
            app.act(|ws| ws.refresh_voices());
            app.show_view("voices");
        }),
        action(
            "go.check",
            "Show the check's findings",
            Some("Ctrl 9"),
            "Go",
            |app| app.show_view("check"),
        ),
        action(
            "go.map",
            "Show the Map: the plan",
            Some("Ctrl 8"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_plan());
                app.show_view("map");
            },
        ),
        action(
            "go.assist",
            "Show Assist: ask, critique, suggest facts",
            Some("Ctrl Shift A"),
            "Go",
            |app| {
                app.prefill_assist();
                app.show_view("assist");
            },
        ),
        action(
            "go.ledger",
            "Show the Ledger: ideas and threads",
            Some("Ctrl 6"),
            "Go",
            |app| {
                app.act(|ws| ws.refresh_ledger());
                app.show_view("ledger");
            },
        ),
        action("go.dashboard", "Show Series Overview", None, "Go", |app| {
            app.show_view("dashboard")
        }),
        action(
            "desk.mark",
            "Mark the current selection",
            Some("Ctrl M"),
            "Go",
            |app| {
                app.window.set_view("desk".into());
                app.window.invoke_open_marker_bar();
            },
        ),
        action(
            "desk.quick_note",
            "Quick notebook note",
            Some("Ctrl Shift N"),
            "Go",
            |app| {
                app.window.set_view("desk".into());
                app.window.invoke_open_quick_note();
            },
        ),
    ];
    // Every action in the registry is in the palette and the Actions menu,
    // under the registry's own title and names. Nothing here is written per
    // action: a new registry entry appears without a change to this file.
    let mut actions = actions;
    let mut registry_items = Vec::new();
    for spec in byron_app::actions::registry() {
        let id = format!("do.{}", spec.name);
        let name = spec.name;
        let mut terms = vec![spec.name.to_string(), spec.journey.to_string()];
        terms.extend(spec.aliases.iter().map(|alias| alias.to_string()));
        actions.push(
            Action::new(id.clone(), spec.title)
                .group("Actions")
                .aliases(terms)
                .availability(|| {
                    let mut open = false;
                    with_app(|app| open = app.window.get_project_open());
                    if open {
                        None
                    } else {
                        Some("Open a project first".to_string())
                    }
                })
                .on_invoke(move || with_app(|app| app.open_action(name))),
        );
        registry_items.push(MenuItem::of(id));
    }
    Rc::new(Commands::new(
        actions,
        vec![
            Menu::new("actions", "Actions", registry_items),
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
                    MenuItem::of("go.canon"),
                    MenuItem::of("go.returns"),
                    MenuItem::of("go.ledger"),
                    MenuItem::of("go.notebook"),
                    MenuItem::of("go.map"),
                    MenuItem::of("go.check"),
                    MenuItem::of("go.voices"),
                    MenuItem::of("go.settings"),
                    MenuItem::of("go.lines"),
                    MenuItem::of("window.lines"),
                    MenuItem::of("lines.open"),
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
            let book = app.window.get_new_scene_book();
            let parsed = chapter
                .trim()
                .parse::<u32>()
                .ok()
                .zip(number.trim().parse::<u16>().ok())
                .zip(book.trim().parse::<u16>().ok());
            let result =
                match parsed {
                    Some(((chapter, number), book)) => app
                        .workspace
                        .borrow_mut()
                        .create_scene_in_book(title.trim(), book, chapter, number),
                    None => Err("Book, chapter and scene must be whole numbers".to_string()),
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
    w.on_restore_recovery(|| {
        with_app(|app| {
            app.workspace.borrow_mut().restore_recovery();
            // Put the recovered text into the editor as one undoable edit,
            // so Ctrl+Z returns to the saved text the author was looking at.
            let draft = app.workspace.borrow().desk().draft.clone();
            let shown = app.window.get_draft_text();
            if shown.as_str() != draft {
                app.window
                    .invoke_replace_draft(shown.len() as i32, draft.into());
            }
            app.sync();
        })
    });
    w.on_discard_recovery(|| with_app(|app| app.act(|ws| ws.discard_recovery())));
    w.on_dismiss_save_error(|| with_app(|app| app.act(|ws| ws.clear_error())));

    w.on_mark_selection(|anchor, cursor, kind, note| {
        with_app(|app| {
            let thread = app.window.get_marker_thread();
            let fact = app.window.get_marker_fact();
            let marked = app.marker_button("Marked", |ws| {
                ws.mark_selection_linked(
                    anchor.max(0) as usize,
                    cursor.max(0) as usize,
                    &kind,
                    note.trim(),
                    Some(thread.as_str()),
                    Some(fact.as_str()),
                )
            });
            if marked {
                app.window.set_marker_note(SharedString::default());
            }
        })
    });
    w.on_set_marker_visibility(|id, visibility| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().run_action(
                "marker_edit",
                &serde_json::json!({ "id": id.as_str(), "note_visibility": visibility.as_str() }),
            );
            app.sync();
            match result {
                Ok(_) => {
                    app.toasts.info(if visibility == "author" {
                        "Marker note is Author only."
                    } else {
                        "Marker note promoted to translator visibility."
                    });
                }
                Err(error) => {
                    app.toasts
                        .error(format!("{} {}", error.message, error.next));
                }
            }
        })
    });
    w.on_reattach_marker(|proposal, anchor, cursor| {
        with_app(|app| {
            app.marker_button("Marker reattached", |ws| {
                ws.reattach_marker(&proposal, anchor.max(0) as usize, cursor.max(0) as usize)
            });
        })
    });
    w.on_reject_marker(|proposal| {
        with_app(|app| {
            app.marker_button("Marker let go", |ws| ws.reject_marker(&proposal));
        })
    });

    w.on_record_alias(|entity, name, known_from, register| {
        with_app(|app| {
            let until = app.window.get_alias_until();
            let result = app.workspace.borrow_mut().record_alias_until(
                &entity,
                name.trim(),
                known_from.trim(),
                until.trim(),
                &register,
            );
            app.sync();
            match result {
                Ok(()) => {
                    app.window
                        .set_announce(format!("Name recorded: {}", name.trim()).into());
                    app.window.set_alias_name(SharedString::default());
                    app.window.set_alias_register(SharedString::default());
                    app.window.set_alias_until(SharedString::default());
                }
                Err(refused) => app
                    .window
                    .set_announce(format!("{} {}", refused.message, refused.next).into()),
            }
        })
    });
    w.on_preview_reader(|position| {
        with_app(|app| {
            let result = app
                .workspace
                .borrow_mut()
                .preview_reader_at(position.trim());
            app.sync();
            let words = match result {
                Ok(()) => {
                    let ws = app.workspace.borrow();
                    let names = ws.names();
                    format!(
                        "A reader at {} knows {} entities and {} facts",
                        names.previewed_at,
                        names.known_entities.len(),
                        names.known_facts.len()
                    )
                }
                Err(refused) => format!("{} {}", refused.message, refused.next),
            };
            app.window.set_announce(SharedString::default());
            app.window.set_announce(words.into());
        })
    });

    w.on_jot_note(|body| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().jot_note(body.trim());
            app.sync();
            match result {
                Ok(()) => {
                    app.window.set_note_draft(SharedString::default());
                    let count = app.workspace.borrow().notebook().notes.len();
                    app.window.set_announce(
                        format!(
                            "Note kept. {count} {}",
                            if count == 1 { "note" } else { "notes" }
                        )
                        .into(),
                    );
                }
                Err(refused) => app
                    .window
                    .set_announce(format!("{} {}", refused.message, refused.next).into()),
            }
        })
    });

    w.on_lines_selection_changed(|id| {
        with_app(|app| {
            if let Some(other) = app.lines_window.borrow().as_ref() {
                other.set_selected(id);
            }
            let ws = app.workspace.borrow();
            if let Some(snap) = ws.snapshot() {
                let dark = app.window.global::<Theme>().get_dark();
                ui_ext::sync_lines_inspector(app, &ws, snap, dark);
            }
        })
    });
    w.on_open_line_item(|id| with_app(|app| app.open_line_item(&id)));
    w.on_move_lines_to_window(|| {
        with_app(|app| {
            if let Err(error) = app.move_lines_to_window() {
                app.toasts
                    .error(format!("Could not open the window: {error}"));
            }
        })
    });
    w.on_detach_story_lines(|| {
        with_app(|app| {
            if let Err(error) = app.move_lines_to_window() {
                app.toasts
                    .error(format!("Could not open the window: {error}"));
            }
        })
    });
    w.on_choose_theme(|name| {
        with_app(|app| {
            let theme = if name == "dark" { "dark" } else { "light" };
            app.remember(|prefs| prefs.theme = Some(theme.to_string()));
            app.window.set_theme(if name == "dark" {
                ThemeName::Dark
            } else {
                ThemeName::Light
            });
            app.sync();
            app.window.set_announce(format!("{name} theme").into());
        })
    });
    w.on_save_provider(|| {
        with_app(|app| {
            let w = &app.window;
            let result = app.settings.borrow_mut().save_provider(
                &w.get_provider_name(),
                &w.get_provider_url(),
                &w.get_provider_model(),
                &w.get_provider_key_name(),
            );
            if result.is_ok() {
                w.set_key_provider(w.get_provider_name());
                w.set_provider_name(SharedString::default());
                w.set_provider_model(SharedString::default());
                w.set_provider_key_name(SharedString::default());
            }
            app.settings_done("Provider saved", result);
        })
    });
    w.on_remove_provider(|name| {
        with_app(|app| {
            let result = app.settings.borrow_mut().remove_provider(&name);
            app.settings_done("Provider removed", result);
        })
    });
    w.on_store_key(|| {
        with_app(|app| {
            let w = &app.window;
            let value = w.get_key_value();
            // The field is emptied whatever happens: a key is not left on
            // the screen.
            w.set_key_value(SharedString::default());
            let result = app
                .settings
                .borrow_mut()
                .set_key(&w.get_key_provider(), &value);
            app.settings_done("Key stored in the keychain", result);
        })
    });
    w.on_bind_role_to_provider(|| {
        with_app(|app| {
            let w = &app.window;
            let result = app.settings.borrow_mut().bind_role(
                &w.get_bind_role(),
                &w.get_bind_provider(),
                &w.get_bind_budget(),
            );
            app.settings_done("Role bound", result);
        })
    });
    w.on_unbind_role(|role| {
        with_app(|app| {
            let result = app.settings.borrow_mut().unbind_role(&role);
            app.settings_done("Role unbound", result);
        })
    });
    w.on_save_voice_phase(|| {
        with_app(|app| {
            let w = &app.window;
            let id = w.get_voice_id();
            let input = PhaseInput {
                id: (!id.is_empty()).then(|| id.to_string()),
                entity: w.get_voice_entity().to_string(),
                label: w.get_voice_label().to_string(),
                from: w.get_voice_from().to_string(),
                until: w.get_voice_until().to_string(),
                description: w.get_voice_description().to_string(),
                personality: w.get_voice_personality().to_string(),
                scenario: w.get_voice_scenario().to_string(),
                mes_example: w.get_voice_example().to_string(),
                examples_from_prose: w.get_voice_from_prose(),
            };
            let result = app.workspace.borrow_mut().save_voice_phase(&input);
            app.sync();
            match result {
                Ok(_) => {
                    clear_voice_form(&app.window);
                    let count = app.workspace.borrow().voices().phases.len();
                    app.window
                        .set_announce(format!("Voice phase saved. {count} in all").into());
                }
                Err(refused) => app
                    .window
                    .set_announce(format!("{} {}", refused.message, refused.next).into()),
            }
        })
    });
    w.on_new_voice_phase(|| with_app(|app| clear_voice_form(&app.window)));
    w.on_edit_voice_phase(|id| {
        with_app(|app| {
            let ws = app.workspace.borrow();
            let Some(phase) = ws
                .voices()
                .phases
                .iter()
                .find(|p| p.id.as_str() == id.as_str())
            else {
                return;
            };
            let w = &app.window;
            w.set_voice_id(id.clone());
            w.set_voice_entity(phase.entity.as_str().into());
            w.set_voice_label(phase.label.as_str().into());
            w.set_voice_from(phase.from.as_str().into());
            w.set_voice_until(phase.until.as_deref().unwrap_or_default().into());
            w.set_voice_description(phase.card_text("description").into());
            w.set_voice_personality(phase.card_text("personality").into());
            w.set_voice_scenario(phase.card_text("scenario").into());
            w.set_voice_example(phase.card_text("mes_example").into());
            w.set_voice_from_prose(phase.examples_from_prose);
            w.set_announce(format!("Editing {}", phase.label).into());
        })
    });
    w.on_run_check(|| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().run_check();
            app.sync();
            let words = match result {
                Ok(()) => format!("Checked. {}", app.window.get_check_summary()),
                Err(refused) => format!("{} {}", refused.message, refused.next),
            };
            app.window.set_announce(SharedString::default());
            app.window.set_announce(words.into());
        })
    });
    w.on_save_plan_node(|| {
        with_app(|app| {
            let w = &app.window;
            let ids = |links: ModelRc<SelectOption>| -> Vec<String> {
                links.iter().map(|l| l.value.to_string()).collect()
            };
            let id = w.get_plan_id();
            let parent_raw = w.get_plan_parent();
            let input = PlanInput {
                id: (!id.is_empty()).then(|| id.to_string()),
                label: w.get_plan_label().to_string(),
                parent: if parent_raw == "__root__" {
                    String::new()
                } else {
                    parent_raw.to_string()
                },
                from: w.get_plan_from().to_string(),
                until: w.get_plan_until().to_string(),
                summary: w.get_plan_summary().to_string(),
                synopsis: w.get_plan_synopsis().to_string(),
                status: w.get_plan_status().to_string(),
                threads: ids(w.get_plan_threads()),
                facts_to_establish: ids(w.get_plan_establish()),
                facts_to_plant: ids(w.get_plan_plant()),
            };
            let result = app.workspace.borrow_mut().save_plan_node(&input);
            if app.plan_done(result) {
                // Back to a new-node form; a refusal keeps what was typed.
                clear_plan_form(&app.window);
                app.sync();
            }
        })
    });
    w.on_new_plan_node(|| {
        with_app(|app| {
            clear_plan_form(&app.window);
            app.sync();
        })
    });
    w.on_edit_plan_node(|id| {
        with_app(|app| {
            let ws = app.workspace.borrow();
            let Some(node) = ws
                .plan()
                .nodes
                .iter()
                .find(|n| n.id.as_str() == id.as_str())
            else {
                return;
            };
            let w = &app.window;
            let options = |links: &[PlanLink]| -> ModelRc<SelectOption> {
                let links: Vec<SelectOption> = links
                    .iter()
                    .map(|l| SelectOption {
                        value: l.id.as_str().into(),
                        label: l.label.as_str().into(),
                        enabled: true,
                    })
                    .collect();
                ModelRc::new(VecModel::from(links))
            };
            w.set_plan_id(id.clone());
            w.set_plan_label(node.label.as_str().into());
            w.set_plan_parent(node.parent.as_deref().unwrap_or("__root__").into());
            w.set_plan_from(node.from.as_str().into());
            w.set_plan_until(node.until.as_deref().unwrap_or_default().into());
            w.set_plan_status(node.status.as_str().into());
            w.set_plan_summary(node.summary.as_str().into());
            w.set_plan_synopsis(node.synopsis.as_deref().unwrap_or_default().into());
            w.set_plan_threads(options(&node.threads));
            w.set_plan_establish(options(&node.facts_to_establish));
            w.set_plan_plant(options(&node.facts_to_plant));
            w.set_announce(format!("Editing {}", node.label).into());
            drop(ws);
            app.sync();
        })
    });
    w.on_add_plan_link(|kind, id| {
        with_app(|app| {
            let w = &app.window;
            let (current, choices) = match kind.as_str() {
                "thread" => (w.get_plan_threads(), w.get_thread_options()),
                "establish" => (w.get_plan_establish(), w.get_fact_options()),
                _ => (w.get_plan_plant(), w.get_fact_options()),
            };
            let mut links: Vec<SelectOption> = current.iter().collect();
            if links.iter().any(|l| l.value == id) {
                return;
            }
            let Some(option) = choices.iter().find(|o| o.value == id) else {
                return;
            };
            w.set_announce(format!("Added {}", option.label).into());
            links.push(option);
            set_plan_links(w, &kind, links);
        })
    });
    w.on_remove_plan_link(|kind, id| {
        with_app(|app| {
            let w = &app.window;
            let current = match kind.as_str() {
                "thread" => w.get_plan_threads(),
                "establish" => w.get_plan_establish(),
                _ => w.get_plan_plant(),
            };
            let links: Vec<SelectOption> = current.iter().filter(|l| l.value != id).collect();
            set_plan_links(w, &kind, links);
        })
    });

    w.on_assist_preview(|operation, question, at| {
        with_app(|app| {
            app.assist_excluded.borrow_mut().clear();
            app.assist_all_items.borrow_mut().clear();
            let args = ui_ext::build_assist_args(app, &operation, &question, &at, &[]);
            let result = app.workspace.borrow_mut().assist_preview(&operation, args);
            app.sync();
            let announce = match result {
                Ok(()) => "Preview ready: check what would be sent, then Send.".to_string(),
                Err(refused) => format!("{} {}", refused.message, refused.next),
            };
            app.window.set_announce(announce.into());
        })
    });
    w.on_assist_send(|| with_app(|app| app.assist_send()));
    w.on_assist_cancel(|| {
        with_app(|app| {
            app.act(|ws| {
                ws.assist_cancel();
            });
            app.window.set_announce("Cancelled.".into());
        })
    });
    w.on_assist_keep(|text| {
        with_app(|app| {
            let result = app.workspace.borrow_mut().assist_keep(text.as_str());
            app.sync();
            if result.is_ok() {
                app.window.set_announce("Kept in the notebook.".into());
            }
        })
    });
    w.on_assist_accept(|index| {
        with_app(|app| {
            let result = app
                .workspace
                .borrow_mut()
                .assist_accept(index.max(0) as usize);
            app.sync();
            if result.is_ok() {
                app.window
                    .set_announce("Recorded as a proposed fact.".into());
            }
        })
    });

    w.on_select_thread(|id| {
        with_app(|app| {
            app.window.set_ledger_selected(id);
            app.sync();
            app.fill_thread_edit();
        })
    });
    w.on_toggle_thread_entity(|id, on| {
        with_app(|app| {
            let rows = app.window.get_thread_edit_entities();
            for index in 0..rows.row_count() {
                if let Some(mut row) = rows.row_data(index)
                    && row.id == id
                {
                    row.on = on;
                    rows.set_row_data(index, row);
                }
            }
        })
    });
    w.on_save_thread_edit(|| {
        with_app(|app| {
            let w = &app.window;
            let edit = byron_app::workspace::ThreadEdit {
                title: w.get_thread_edit_title().to_string(),
                notes: w.get_thread_edit_notes().to_string(),
                opened_at: w.get_thread_edit_opened().to_string(),
                max_gap: w.get_thread_edit_gap().to_string(),
                load_bearing: w.get_thread_edit_load_bearing(),
                entities: w
                    .get_thread_edit_entities()
                    .iter()
                    .filter(|row| row.on)
                    .map(|row| row.id.to_string())
                    .collect(),
            };
            let id = w.get_ledger_selected();
            if app.ledger_button("Thread saved", |ws| ws.edit_thread(&id, &edit)) {
                app.fill_thread_edit();
            }
        })
    });
    w.on_catch_idea(|title, notes| {
        with_app(|app| {
            if app.ledger_button("Idea kept", |ws| ws.catch_idea(title.trim(), notes.trim())) {
                app.window.set_idea_title(SharedString::default());
                app.window.set_idea_notes(SharedString::default());
            }
        })
    });
    w.on_promote_thread(|id, opened_at, max_gap| {
        with_app(|app| {
            app.ledger_button("Promoted to a thread", |ws| {
                ws.promote_thread(&id, opened_at.trim(), &max_gap)
            });
        })
    });
    w.on_pay_thread(|id, paid_at| {
        with_app(|app| {
            app.ledger_button("Marked paid", |ws| ws.pay_thread(&id, paid_at.trim()));
        })
    });
    w.on_drop_thread(|id| {
        with_app(|app| {
            app.ledger_button("Dropped", |ws| ws.drop_thread(&id));
        })
    });
    w.on_reopen_thread(|id| {
        with_app(|app| {
            app.ledger_button("Reopened", |ws| ws.reopen_thread(&id));
        })
    });

    w.on_action_field_edited(|index, value| {
        with_app(|app| {
            app.workspace
                .borrow_mut()
                .set_action_value(index.max(0) as usize, &value)
        })
    });
    w.on_submit_action(|preview| {
        with_app(|app| {
            let _ = app.workspace.borrow_mut().submit_action(preview);
            app.sync();
            app.announce_action();
        })
    });
    w.on_close_action(|| with_app(|app| app.act(|ws| ws.close_action())));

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

    // B-50: Studio Sync (one .byron database per writer).
    w.on_studio_export(|writer, path| {
        with_app(|app| {
            let args = serde_json::json!({
                "out": path.trim(),
                "writer_id": writer.trim(),
            });
            let result = app
                .workspace
                .borrow_mut()
                .run_action("studio_bundle_export", &args);
            app.sync();
            match result {
                Ok(value) => {
                    app.window.set_kit_error(SharedString::default());
                    app.window.set_kit_message(
                        format!(
                            "Exported studio bundle for {} ({} facts, {} plan nodes).",
                            value["writer_id"].as_str().unwrap_or("writer"),
                            value["counts"]["facts"].as_u64().unwrap_or(0),
                            value["counts"]["plan_nodes"].as_u64().unwrap_or(0)
                        )
                        .into(),
                    );
                }
                Err(error) => {
                    app.window.set_kit_message(SharedString::default());
                    app.window
                        .set_kit_error(format!("{} {}", error.message, error.next).into());
                }
            }
        })
    });
    w.on_studio_inspect(|path| {
        with_app(|app| {
            let args = serde_json::json!({ "path": path.trim() });
            let result = app
                .workspace
                .borrow_mut()
                .run_action("studio_bundle_inspect", &args);
            app.sync();
            match result {
                Ok(value) => {
                    app.window.set_kit_error(SharedString::default());
                    app.window.set_kit_message(
                        format!(
                            "Bundle from {}: {} entities, {} facts, {} plan nodes, {} threads.",
                            value["writer_id"].as_str().unwrap_or("unknown"),
                            value["counts"]["entities"].as_u64().unwrap_or(0),
                            value["counts"]["facts"].as_u64().unwrap_or(0),
                            value["counts"]["plan_nodes"].as_u64().unwrap_or(0),
                            value["counts"]["threads"].as_u64().unwrap_or(0)
                        )
                        .into(),
                    );
                }
                Err(error) => {
                    app.window.set_kit_message(SharedString::default());
                    app.window
                        .set_kit_error(format!("{} {}", error.message, error.next).into());
                }
            }
        })
    });
    w.on_studio_merge(|path, policy| {
        with_app(|app| {
            let args = serde_json::json!({
                "path": path.trim(),
                "conflict_policy": policy.as_str(),
            });
            let result = app
                .workspace
                .borrow_mut()
                .run_action("studio_bundle_import", &args);
            app.sync();
            match result {
                Ok(value) => {
                    app.window.set_kit_error(SharedString::default());
                    app.window.set_kit_message(
                        format!(
                            "Merged studio bundle: {} write(s), {} conflict(s), changed={}.",
                            value["writes"].as_u64().unwrap_or(0),
                            value["conflict_count"].as_u64().unwrap_or(0),
                            value["changed"].as_bool().unwrap_or(false)
                        )
                        .into(),
                    );
                }
                Err(error) => {
                    app.window.set_kit_message(SharedString::default());
                    app.window
                        .set_kit_error(format!("{} {}", error.message, error.next).into());
                }
            }
        })
    });
    w.on_browse_studio_export(|| {
        with_app(|app| {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Export studio bundle")
                .add_filter("Studio bundle", &["json"])
                .save_file()
            {
                app.window
                    .set_studio_export_path(file.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_browse_studio_import(|| {
        with_app(|app| {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Choose a studio bundle")
                .add_filter("Studio bundle", &["json"])
                .pick_file()
            {
                app.window
                    .set_studio_import_path(file.to_string_lossy().as_ref().into());
            }
        })
    });

    w.on_import_returns(|path| {
        with_app(|app| {
            // A failure keeps the typed path, so the author can fix and retry.
            let _ = app.workspace.borrow_mut().import_translator_notes(&path);
            app.sync();
        })
    });
    w.on_browse_returns(|| {
        with_app(|app| {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Choose a translator returns file")
                .add_filter("Translator returns", &["jsonl"])
                .pick_file()
            {
                app.window
                    .set_returns_path(file.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_decide_return(|id, resolve| {
        with_app(|app| {
            let _ = app
                .workspace
                .borrow_mut()
                .decide_translator_note(&id, resolve);
            app.sync();
        })
    });

    w.on_add_entity(|name, kind| {
        with_app(|app| {
            let kind = match kind.as_str() {
                "place" => EntityKind::Place,
                "object" => EntityKind::Object,
                "faction" => EntityKind::Faction,
                "concept" => EntityKind::Concept,
                "rule" => EntityKind::Rule,
                _ => EntityKind::Character,
            };
            app.add_entity(kind, &name, false);
        })
    });
    w.on_load_entity(|id| {
        with_app(|app| {
            let ws = app.workspace.borrow();
            let Some(entity) = ws.snapshot().and_then(|s| {
                s.entities
                    .iter()
                    .find(|e| e.id.as_str() == id.as_str())
                    .cloned()
            }) else {
                return;
            };
            drop(ws);
            let w = &app.window;
            w.set_entity_edit_name(entity.canonical.as_str().into());
            let kind = match entity.kind {
                EntityKind::Character => "character",
                EntityKind::Place => "place",
                EntityKind::Object => "object",
                EntityKind::Faction => "faction",
                EntityKind::Concept => "concept",
                EntityKind::Rule => "rule",
            };
            w.set_entity_edit_kind(kind.into());
            w.set_entity_edit_notes(entity.notes.as_str().into());
        })
    });
    w.on_save_entity_edit(|| {
        with_app(|app| {
            let w = &app.window;
            let id = w.get_entity_edit_id();
            let kind = byron_core_kind(&w.get_entity_edit_kind());
            let result = app.workspace.borrow_mut().save_entity(
                Some(id.as_str()),
                kind,
                w.get_entity_edit_name().trim(),
                w.get_entity_edit_notes().as_str(),
            );
            app.sync();
            match result {
                Ok(_) => {
                    app.window.set_canon_error(SharedString::default());
                    app.window.set_announce(
                        format!("Entity saved: {}", app.window.get_entity_edit_name()).into(),
                    );
                }
                Err(error) => app.window.set_canon_error(error.into()),
            }
        })
    });
    w.on_load_alias(|index| {
        with_app(|app| {
            let alias = app
                .workspace
                .borrow()
                .snapshot()
                .and_then(|s| s.aliases.get(index.max(0) as usize).cloned());
            let Some(alias) = alias else { return };
            let w = &app.window;
            w.set_alias_entity(alias.entity.as_str().into());
            w.set_alias_name(alias.name.as_str().into());
            w.set_alias_from(alias.known_from.to_string().into());
            w.set_alias_until(
                alias
                    .known_until
                    .map(|p| p.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            w.set_alias_register(alias.register.clone().unwrap_or_default().into());
            w.set_announce(format!("Editing the name {}", alias.name).into());
        })
    });
    w.on_add_namesake(|name, kind| {
        with_app(|app| {
            let kind = byron_core_kind(&kind);
            app.add_entity(kind, &name, true);
        })
    });
    w.on_dismiss_namesake(|| {
        with_app(|app| {
            app.window.set_namesake_name(SharedString::default());
            app.window.set_announce("No entity was added".into());
        })
    });
    w.on_save_fact(|| {
        with_app(|app| {
            let w = &app.window;
            let source = w.get_fact_source().trim().to_string();
            let object_is_entity = w.get_fact_object_kind() == "entity";
            let input = FactInput {
                id: (!w.get_fact_id().is_empty()).then(|| w.get_fact_id().to_string()),
                subject: w.get_fact_subject().to_string(),
                predicate: w.get_fact_predicate().to_string(),
                object: if object_is_entity {
                    w.get_fact_object_entity().to_string()
                } else {
                    w.get_fact_object().to_string()
                },
                object_is_entity,
                true_from: w.get_fact_from().to_string(),
                true_until: w.get_fact_until().to_string(),
                revealed_at: w.get_fact_revealed().to_string(),
                note: w.get_fact_note().to_string(),
                imported_from: (!source.is_empty()).then_some(source),
                confidence: w.get_fact_confidence().to_string(),
                known_by: Some(
                    w.get_fact_knowers()
                        .iter()
                        .map(|k| k.value.to_string())
                        .collect(),
                ),
                when: Some(w.get_fact_when().to_string()),
            };
            let result = app.workspace.borrow_mut().save_fact(&input);
            if result.is_ok() {
                // Back to a new-fact form; a failure keeps what was typed.
                clear_fact_form(w);
            }
            app.canon_done(result.map(|_| ()));
        })
    });
    w.on_new_fact(|| with_app(|app| clear_fact_form(&app.window)));
    w.on_add_fact_knower(|id| {
        with_app(|app| {
            let w = &app.window;
            let mut knowers: Vec<SelectOption> = w.get_fact_knowers().iter().collect();
            if knowers.iter().any(|k| k.value == id) {
                return;
            }
            // The label the pickers show, which tells namesakes apart.
            let Some(option) = w.get_entity_options().iter().find(|o| o.value == id) else {
                return;
            };
            w.set_announce(format!("{} knows it", option.label).into());
            knowers.push(option);
            w.set_fact_knowers(ModelRc::new(VecModel::from(knowers)));
        })
    });
    w.on_remove_fact_knower(|id| {
        with_app(|app| {
            let w = &app.window;
            let knowers: Vec<SelectOption> = w
                .get_fact_knowers()
                .iter()
                .filter(|k| k.value != id)
                .collect();
            w.set_fact_knowers(ModelRc::new(VecModel::from(knowers)));
        })
    });
    w.on_edit_fact(|id| {
        with_app(|app| {
            let ws = app.workspace.borrow();
            let Some(fact) = ws
                .snapshot()
                .and_then(|s| s.facts.iter().find(|f| f.id.as_str() == id.as_str()))
            else {
                return;
            };
            let w = &app.window;
            w.set_fact_id(id.clone());
            w.set_fact_subject(fact.subject.as_str().into());
            w.set_fact_predicate(fact.predicate.as_str().into());
            match &fact.object {
                FactObject::Literal(text) => {
                    w.set_fact_object_kind("literal".into());
                    w.set_fact_object(text.as_str().into());
                    w.set_fact_object_entity(SharedString::default());
                }
                FactObject::Entity(entity) => {
                    w.set_fact_object_kind("entity".into());
                    w.set_fact_object(SharedString::default());
                    w.set_fact_object_entity(entity.as_str().into());
                }
            }
            w.set_fact_from(fact.true_from.to_string().into());
            w.set_fact_until(
                fact.true_until
                    .map(|until| until.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            w.set_fact_revealed(fact.revealed_at.to_string().into());
            w.set_fact_when(
                fact.when
                    .as_ref()
                    .map(|when| when.0.as_str())
                    .unwrap_or_default()
                    .into(),
            );
            w.set_fact_confidence(
                match fact.confidence {
                    byron_studio::Confidence::Asserted => "asserted",
                    byron_studio::Confidence::Proposed => "proposed",
                    byron_studio::Confidence::Disputed => "disputed",
                }
                .into(),
            );
            let options = w.get_entity_options();
            let knowers: Vec<SelectOption> = fact
                .known_by
                .iter()
                .filter_map(|id| options.iter().find(|o| o.value == id.as_str()))
                .collect();
            w.set_fact_knowers(ModelRc::new(VecModel::from(knowers)));
            w.set_fact_note(fact.note.as_str().into());
            w.set_fact_source(SharedString::default());
        })
    });
    w.on_fork_project(|path, title| {
        with_app(|app| {
            let result = app
                .workspace
                .borrow_mut()
                .fork_project(path.trim(), title.trim());
            if result.is_ok() {
                app.window.set_fork_path(SharedString::default());
                app.window.set_fork_title(SharedString::default());
                app.toasts.success(
                    "Forked. You are now in the fix-it project; its source was not changed.",
                );
            }
            app.canon_done(result);
        })
    });
    w.on_compare_divergences(|| {
        with_app(|app| {
            let _ = app.workspace.borrow_mut().compare_divergences();
            app.sync();
        })
    });
    w.on_decide_divergence(|fact, intentional, reason| {
        with_app(|app| {
            let result = app
                .workspace
                .borrow_mut()
                .decide_divergence(&fact, intentional, &reason);
            match result {
                // A refusal keeps the reason so the author can retry.
                Ok(()) => app.window.set_divergence_reason(SharedString::default()),
                Err(error) => {
                    app.toasts.error(error);
                }
            }
            app.sync();
        })
    });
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
                "fork-path" => app.window.set_fork_path(folder),
                "obsidian-out" => app.window.set_obsidian_export_out(folder),
                "obsidian-in" => app.window.set_obsidian_import_path(folder),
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

    w.on_close_project(|| with_app(App::close_project));
    w.on_resolve_close(|choice| with_app(|app| app.resolve_close(&choice)));
    ui_ext::wire_extended(app);

    // Closing the window never drops prose silently. With unsaved changes
    // the window stays and the Desk asks: save, discard, or keep editing.
    w.window().on_close_requested(|| {
        let mut response = slint::CloseRequestResponse::HideWindow;
        with_app(|app| {
            let may_close = app
                .workspace
                .borrow_mut()
                .request_close(CloseTarget::Window)
                .unwrap_or(false);
            if !may_close {
                app.window.set_view("desk".into());
                app.sync();
                response = slint::CloseRequestResponse::KeepWindowShown;
            } else {
                // The layout is kept as it is, and the other window goes too.
                let place = app.lines_place();
                if place.is_some() {
                    app.remember(|prefs| prefs.layout.story_lines_window = place);
                }
                if let Some(other) = app.lines_window.borrow_mut().take() {
                    let _ = other.hide();
                }
                let _ = slint::quit_event_loop();
            }
        });
        response
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dark = false;
    let mut selftest_dir = None;
    let mut workflow = false;
    let mut screenshots_dir: Option<String> = None;
    let mut open_path: Option<String> = None;
    let mut open_scene: Option<String> = None;
    let mut journal_dir: Option<String> = None;
    let mut open_panel: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dark" => dark = true,
            "--selftest" => selftest_dir = args.next(),
            "--screenshots" => screenshots_dir = args.next(),
            // The #92 author workflow, kept in its folder as the self-test is.
            "--workflow" => {
                selftest_dir = args.next();
                workflow = true;
            }
            "--open" => open_path = args.next(),
            "--scene" => open_scene = args.next(),
            "--journal" => journal_dir = args.next(),
            // Start on a panel, as its Go command would: for the input
            // checks, which look for one text field in a fresh window.
            "--panel" => open_panel = args.next(),
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }

    // The self-test and screenshot harness keep their journal in scratch space,
    // so they never touch the author's real draft journal.
    let journal = match (&journal_dir, &selftest_dir, &screenshots_dir) {
        (Some(dir), _, _) => DraftJournalState::open(dir.into()),
        (None, Some(dir), _) => DraftJournalState::open(std::path::Path::new(dir).join("journal")),
        (None, None, Some(dir)) => {
            DraftJournalState::open(std::path::Path::new(dir).join("_scratch").join("journal"))
        }
        (None, None, None) => DraftJournalState::open_default(),
    };

    // Settings live with the machine. The self-test, screenshots and checks
    // keep theirs in a scratch folder with keys in memory, so they never
    // read or write the author's providers or the system keychain.
    let scratch_settings = selftest_dir
        .as_ref()
        .map(|dir| std::path::Path::new(dir).join("settings"))
        .or_else(|| {
            screenshots_dir
                .as_ref()
                .map(|dir| std::path::Path::new(dir).join("_scratch").join("settings"))
        })
        .or_else(|| {
            journal_dir
                .as_ref()
                .map(|dir| std::path::Path::new(dir).join("settings"))
        });
    // Preferences sit with the settings, in the scratch folder for checks.
    let prefs_dir = scratch_settings.clone().unwrap_or_else(settings_dir);
    let prefs = byron_app::prefs::Prefs::load(&prefs_dir);
    if !dark {
        dark = prefs.theme.as_deref() == Some("dark");
    }
    // B-02: with nothing named on the command line, reopen the project
    // that was open last time. Never for the self-test, screenshots or checks.
    if open_path.is_none()
        && selftest_dir.is_none()
        && screenshots_dir.is_none()
        && journal_dir.is_none()
    {
        open_path = prefs.project_to_reopen().map(str::to_string);
    }
    let provider = match scratch_settings {
        Some(dir) => byron_app::provider::ProviderState::with_key_store(
            dir,
            byron_app::settings::MemoryKeys::shared(),
        ),
        None => byron_app::provider::ProviderState::new(settings_dir()),
    };
    let mut workspace = Workspace::new(journal);
    workspace.set_provider(&provider);
    let settings = byron_app::settings::Settings::new(provider);

    let window = AppWindow::new()?;
    window.install_runtime();
    window.install_thread_map();
    let toasts = tools_frontend_slint::install_toasts(&window);
    window.set_theme(if dark {
        ThemeName::Dark
    } else {
        ThemeName::Light
    });
    window.set_theme_choice(if dark { "dark" } else { "light" }.into());
    let app = Rc::new(App {
        window,
        workspace: RefCell::new(workspace),
        toasts,
        journal_timer: Timer::default(),
        settings: RefCell::new(settings),
        lines_window: RefCell::new(None),
        prefs: RefCell::new(prefs),
        prefs_dir,
        commands: commands(),
        commands_for_open: std::cell::Cell::new(false),
        caret_offset: std::cell::Cell::new(0),
        assist_excluded: RefCell::new(Vec::new()),
        assist_all_items: RefCell::new(Vec::new()),
        lines_show_planned: std::cell::Cell::new(true),
        lines_show_offstage: std::cell::Cell::new(true),
    });
    APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
    app.window.set_commands(app.commands.clone());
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
    // The saved layout: Story Lines on the other screen, if it was there.
    app.restore_layout();
    if let Some(panel) = open_panel
        && !app.commands.invoke(&format!("go.{panel}"))
    {
        eprintln!("no panel called {panel:?}");
    }

    let outcome = Rc::new(RefCell::new(None));
    if let Some(dir) = screenshots_dir {
        screenshots::run(app.clone(), dir, outcome.clone());
    } else if let Some(dir) = selftest_dir {
        if workflow {
            workflow::run(app.clone(), dir, outcome.clone());
        } else {
            selftest::run(app.clone(), dir, outcome.clone());
        }
    }
    slint::run_event_loop()?;
    APP.with(|slot| slot.borrow_mut().take());
    match outcome.borrow().as_ref() {
        Some(false) => std::process::exit(1),
        _ => Ok(()),
    }
}

/// An empty new-fact form. The subject and the two positions stay, so a
/// run of facts about one entity at one place is quick to enter.
/// A plan node's span, status and what it carries, in words.
fn plan_detail(node: &PlanNodeRow) -> String {
    let span = match &node.until {
        Some(until) => format!("{} to {until}", node.from),
        None => format!("from {}, open-ended", node.from),
    };
    let mut detail = format!("{span} · {}", node.status);
    let links = plan_links(node);
    if !links.is_empty() {
        detail.push_str(&format!(" · {links}"));
    }
    detail
}

/// "threads: …; establishes: …; plants: …", leaving out what is empty.
fn plan_links(node: &PlanNodeRow) -> String {
    let names = |links: &[PlanLink]| -> String {
        links
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !node.threads.is_empty() {
        parts.push(format!("threads: {}", names(&node.threads)));
    }
    if !node.facts_to_establish.is_empty() {
        parts.push(format!("establishes: {}", names(&node.facts_to_establish)));
    }
    if !node.facts_to_plant.is_empty() {
        parts.push(format!("plants: {}", names(&node.facts_to_plant)));
    }
    parts.join("; ")
}

fn set_plan_links(w: &AppWindow, kind: &str, links: Vec<SelectOption>) {
    let model = ModelRc::new(VecModel::from(links));
    match kind {
        "thread" => w.set_plan_threads(model),
        "establish" => w.set_plan_establish(model),
        _ => w.set_plan_plant(model),
    }
}

fn settings_dir() -> std::path::PathBuf {
    byron_app::settings::default_dir()
}

fn clear_voice_form(w: &AppWindow) {
    w.set_voice_id(SharedString::default());
    w.set_voice_label(SharedString::default());
    w.set_voice_until(SharedString::default());
    w.set_voice_description(SharedString::default());
    w.set_voice_personality(SharedString::default());
    w.set_voice_scenario(SharedString::default());
    w.set_voice_example(SharedString::default());
    w.set_voice_from_prose(false);
}

fn clear_plan_form(w: &AppWindow) {
    let empty = || ModelRc::new(VecModel::from(Vec::<SelectOption>::new()));
    w.set_plan_id(SharedString::default());
    w.set_plan_label(SharedString::default());
    w.set_plan_until(SharedString::default());
    w.set_plan_status("planned".into());
    w.set_plan_summary(SharedString::default());
    w.set_plan_synopsis(SharedString::default());
    w.set_plan_threads(empty());
    w.set_plan_establish(empty());
    w.set_plan_plant(empty());
}

fn clear_fact_form(w: &AppWindow) {
    w.set_fact_id(SharedString::default());
    w.set_fact_predicate(SharedString::default());
    w.set_fact_object(SharedString::default());
    w.set_fact_object_kind("literal".into());
    w.set_fact_object_entity(SharedString::default());
    w.set_fact_until(SharedString::default());
    w.set_fact_when(SharedString::default());
    w.set_fact_confidence("asserted".into());
    w.set_fact_knowers(ModelRc::new(VecModel::from(Vec::<SelectOption>::new())));
    w.set_fact_note(SharedString::default());
    w.set_fact_source(SharedString::default());
}

/// The entity kind a panel's select names.
fn byron_core_kind(name: &str) -> EntityKind {
    match name {
        "place" => EntityKind::Place,
        "object" => EntityKind::Object,
        "faction" => EntityKind::Faction,
        "concept" => EntityKind::Concept,
        "rule" => EntityKind::Rule,
        _ => EntityKind::Character,
    }
}

pub fn byron_app_kind_word(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Character => "character",
        EntityKind::Place => "place",
        EntityKind::Object => "object",
        EntityKind::Faction => "faction",
        EntityKind::Concept => "concept",
        EntityKind::Rule => "rule",
    }
}

//! The action registry: every thing Byron can be asked to do, described
//! once.
//!
//! An action has a name (after the user journey it serves), a title, a
//! parameter list, and the function that runs it. The command palette, the
//! `byron` command line and the `byron mcp` server all read this one table,
//! so they cannot disagree about what exists or what an action takes.
//!
//! Rules every action follows, because agents use them unattended:
//!
//! * **A session has a scope.** [`AgentSession`] is opened as Author,
//!   Reader(N) or Translator(N). Read actions go through the same scope
//!   predicate that kit export uses, so nothing past the session's bound is
//!   returned: no later fact, no later name, no later prose, and no
//!   author-only note. Write actions need an Author session.
//! * **Every write has a dry run.** With `dry_run` the action reports what
//!   it would do and changes nothing.
//! * **Writes are idempotent.** Running the same write twice leaves the
//!   project as running it once, and says so (`"changed": false`).
//! * **Errors say what to do next.** [`ActionError::next`] is an instruction
//!   the caller can follow.

use std::path::Path;

use crate::actions_assist as assist;
use crate::actions_checks as c;
use crate::actions_here as h;
use crate::actions_interchange as ic;
use crate::actions_lines as sl;
use crate::actions_markers as m;
use crate::actions_notebook as n;
use crate::actions_phases as vp;
use crate::actions_plan as pl;
use crate::actions_project as p;
use crate::actions_studio as st;
use crate::actions_threads as t;
use crate::actions_workflow as wf;

use byron_formats::wire::WireFact;
use byron_studio::{
    Confidence, EntityId, Fact, FactId, FactObject, Position, Provenance, Scope, StudioProject,
};
use serde_json::{json, Map, Value};

/// A failed action: what went wrong, and what the caller should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionError {
    pub message: String,
    pub next: String,
}

impl ActionError {
    pub fn new(message: impl Into<String>, next: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            next: next.into(),
        }
    }
}

impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} Next: {}", self.message, self.next)
    }
}

type ActionResult = Result<Value, ActionError>;

/// The type of one parameter, as JSON Schema names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    String,
    Integer,
    Boolean,
}

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
    pub required: bool,
    pub help: &'static str,
}

/// One action. `run` receives the validated arguments and whether this is a
/// dry run (always `false` for a read).
pub struct ActionSpec {
    /// Snake-case name, after the journey: `canon_at`, `kit_export`.
    pub name: &'static str,
    pub title: &'static str,
    /// The user journey this serves, from the journey list (`B-22`).
    pub journey: &'static str,
    pub description: &'static str,
    pub params: &'static [ParamSpec],
    /// Changes the project or writes files. Needs an Author session and
    /// accepts `dry_run`.
    pub writes: bool,
    /// Older command-line names that still run this action.
    pub aliases: &'static [&'static str],
    run: fn(&AgentSession, &Map<String, Value>, bool) -> ActionResult,
}

impl ActionSpec {
    /// Whether a caller can preview it: every write, and every action that
    /// sends something out only after an approved preview.
    pub fn previews(&self) -> bool {
        self.writes
            || self
                .params
                .iter()
                .any(|p| p.name == "approval" || p.name == "dry_run")
    }
}

/// One caller's view of one project: the project, and the scope everything
/// it reads is filtered through.
pub struct AgentSession {
    pub(crate) project: StudioProject,
    scope: Scope,
    /// The machine's model settings, for the assistance actions. A session
    /// without them refuses those actions and runs every other one.
    provider: std::sync::OnceLock<Option<crate::provider::ProviderState>>,
    /// Where to read them from on first use, for a session that was not
    /// given them: nothing reads the settings until an assistance action
    /// needs them.
    provider_loader: Option<fn() -> crate::provider::ProviderState>,
    /// Durable draft journal for `draft_list` and `draft_discard`. Lazily
    /// opened from the OS app-private dir unless injected by tests or the UI.
    journal:
        std::sync::OnceLock<Result<std::sync::Arc<byron_studio::journal::DraftJournal>, String>>,
}

impl AgentSession {
    /// Open `path` under `scope`. The scope is fixed for the session.
    pub fn open(path: &Path, scope: Scope) -> Result<Self, ActionError> {
        let project = StudioProject::open(path).map_err(|e| {
            ActionError::new(
                format!("Could not open the project at {}: {e:#}", path.display()),
                "Pass the folder that contains byron.json, or create a project first with `byron init`.",
            )
        })?;
        Ok(Self {
            project,
            scope,
            provider: std::sync::OnceLock::new(),
            provider_loader: None,
            journal: std::sync::OnceLock::new(),
        })
    }

    /// Give the session an explicit draft journal (tests, portable setups,
    /// and the desktop workspace).
    pub fn with_journal(
        self,
        journal: std::sync::Arc<byron_studio::journal::DraftJournal>,
    ) -> Self {
        let _ = self.journal.set(Ok(journal));
        self
    }

    pub(crate) fn journal(&self) -> Result<&byron_studio::journal::DraftJournal, ActionError> {
        let res = self.journal.get_or_init(|| {
            byron_studio::journal::default_root()
                .map(|root| std::sync::Arc::new(byron_studio::journal::DraftJournal::open(root)))
                .map_err(|e| e.to_string())
        });
        match res {
            Ok(j) => Ok(j.as_ref()),
            Err(e) => Err(ActionError::new(
                format!("Draft journal unavailable: {e}"),
                "Ensure the OS application data directory is accessible and try again.",
            )),
        }
    }

    /// Give the session the machine's model settings, so the assistance
    /// actions can preview and send requests. The scope is unchanged: what
    /// a request carries is still only what this session can see.
    pub fn with_provider(self, provider: &crate::provider::ProviderState) -> Self {
        let _ = self
            .provider
            .set(Some(crate::provider::ProviderState(std::sync::Arc::clone(
                &provider.0,
            ))));
        self
    }

    /// Read the machine's model settings with `load`, but only when an
    /// assistance action first needs them.
    pub fn with_provider_loader(mut self, load: fn() -> crate::provider::ProviderState) -> Self {
        self.provider_loader = Some(load);
        self
    }

    /// The model settings, loading them on first use.
    pub(crate) fn provider(&self) -> Option<&crate::provider::ProviderState> {
        self.provider
            .get_or_init(|| self.provider_loader.map(|load| load()))
            .as_ref()
    }

    /// An Author session over a project that is already open. The desktop
    /// app runs its actions through this, so an action started from the
    /// palette is the same code an agent reaches over MCP.
    pub(crate) fn author(project: StudioProject) -> Self {
        Self {
            project,
            scope: Scope::Author,
            provider: std::sync::OnceLock::new(),
            provider_loader: None,
            journal: std::sync::OnceLock::new(),
        }
    }

    pub(crate) fn into_project(self) -> StudioProject {
        self.project
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// The session's bound, or `None` for Author (no bound).
    fn bound(&self) -> Option<Position> {
        match &self.scope {
            Scope::Author => None,
            Scope::Reader { upto }
            | Scope::Translator { upto, .. }
            | Scope::Drafter { upto, .. } => Some(*upto),
        }
    }

    fn scope_label(&self) -> String {
        match &self.scope {
            Scope::Author => "author".to_string(),
            Scope::Reader { upto } => format!("reader, up to {upto}"),
            Scope::Translator { upto, .. } => format!("translator, up to {upto}"),
            Scope::Drafter { upto, .. } => format!("drafter, up to {upto}"),
        }
    }

    /// The session scope, narrowed to `upto` when that is given. A bound
    /// past the session's own is refused: a session cannot widen itself.
    fn narrowed(&self, upto: Option<&str>) -> Result<Scope, ActionError> {
        let Some(text) = upto else {
            return Ok(self.scope.clone());
        };
        let requested = Position::parse(text).map_err(|e| {
            ActionError::new(
                format!("`upto` is not a position: {e}"),
                "Give `upto` as book.chapter.scene, for example 1.12.3, or leave it out.",
            )
        })?;
        match &self.scope {
            Scope::Author => Ok(Scope::Reader { upto: requested }),
            Scope::Reader { upto } => {
                self.within_bound(requested, *upto)?;
                Ok(Scope::Reader { upto: requested })
            }
            Scope::Translator { upto, redact } => {
                self.within_bound(requested, *upto)?;
                Ok(Scope::Translator {
                    upto: requested,
                    redact: redact.clone(),
                })
            }
            Scope::Drafter { upto, plant } => {
                self.within_bound(requested, *upto)?;
                Ok(Scope::Drafter {
                    upto: requested,
                    plant: plant.clone(),
                })
            }
        }
    }

    /// Refuse a position past the session's bound; an Author has none.
    pub(crate) fn require_within_bound(
        &self,
        requested: Position,
        name: &str,
    ) -> Result<(), ActionError> {
        match self.bound() {
            None => Ok(()),
            Some(bound) => self.within_bound(requested, bound).map_err(|e| {
                ActionError::new(
                    e.message.replacen("`upto`", &format!("`{name}`"), 1),
                    e.next,
                )
            }),
        }
    }

    fn within_bound(&self, requested: Position, bound: Position) -> Result<(), ActionError> {
        if requested.within(&bound) {
            return Ok(());
        }
        Err(ActionError::new(
            format!(
                "`upto` {requested} is past this session's bound ({}).",
                self.scope_label()
            ),
            format!("Ask for a position at or before {bound}. A session cannot see past the scope it was opened with."),
        ))
    }

    pub(crate) fn require_author(&self, what: &str) -> Result<(), ActionError> {
        if self.scope.is_author() {
            return Ok(());
        }
        Err(ActionError::new(
            format!("{what} needs an Author session; this one is {}.", self.scope_label()),
            "Only the author changes the project. Start the session with scope `author` to do this, or report what you would change instead.",
        ))
    }
}

pub(crate) fn store_error(e: impl std::fmt::Display) -> ActionError {
    ActionError::new(
        format!("The project could not be read: {e}"),
        "Check that the project folder is intact and not open for repair elsewhere, then try again.",
    )
}

pub(crate) fn text<'a>(args: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A path argument, byte for byte. Leading and trailing spaces are legal in
/// a file name, so a path is never trimmed (issue #98); a value of only
/// whitespace counts as absent.
pub(crate) fn path_text<'a>(args: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

// ------------------------------------------------------------------ reads

fn project_status(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    let store = session.project.store();
    let scope = &session.scope;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let count = |n: Result<usize, byron_core::Error>| n.map_err(store_error);
    Ok(json!({
        "title": snapshot.project.title,
        "kind": snapshot.project.kind,
        "scope": session.scope_label(),
        "visible": {
            "entities": count(store.entities(scope, None).map(|v| v.len()))?,
            "aliases": count(store.aliases(scope, None).map(|v| v.len()))?,
            "facts": count(store.facts(scope, None, None).map(|v| v.len()))?,
            "scenes": count(store.scenes(scope).map(|v| v.len()))?,
            "chunks": count(store.chunks(scope, None).map(|v| v.len()))?,
        },
    }))
}

/// Entities by the name a reader at `scope` knows them by. An entity whose
/// own name has not been revealed is shown by its generic name, exactly as
/// kit export does it.
fn visible_names(
    session: &AgentSession,
    scope: &Scope,
) -> Result<Vec<(byron_studio::Entity, String)>, ActionError> {
    let store = session.project.store();
    let entities = store.entities(scope, None).map_err(store_error)?;
    let aliases = store.aliases(scope, None).map_err(store_error)?;
    let mut out = Vec::with_capacity(entities.len());
    for entity in entities {
        let revealed = scope.is_author()
            || aliases
                .iter()
                .any(|a| a.entity == entity.id && a.name == entity.canonical);
        let name = if revealed {
            entity.canonical.clone()
        } else {
            store
                .generic_for(&entity.id)
                .map_err(store_error)?
                .unwrap_or_else(|| {
                    format!("[unrevealed {}]", byron_core::scope::kind_str(entity.kind))
                })
        };
        out.push((entity, name));
    }
    Ok(out)
}

fn canon_at(session: &AgentSession, args: &Map<String, Value>, _: bool) -> ActionResult {
    let scope = session.narrowed(text(args, "upto"))?;
    let store = session.project.store();
    let about = text(args, "about").map(|id| EntityId::from_string(id.to_string()));
    let names = visible_names(session, &scope)?;
    if let Some(id) = &about {
        if !names.iter().any(|(e, _)| &e.id == id) {
            return Err(ActionError::new(
                format!("No entity `{}` is visible in this scope.", id.as_str()),
                "Call canon_at without `about` to list the entities this scope can see, and use one of their ids.",
            ));
        }
    }
    let author = scope.is_author();
    let aliases = store.aliases(&scope, about.as_ref()).map_err(store_error)?;
    let facts = store
        .facts(&scope, about.as_ref(), None)
        .map_err(store_error)?;
    let entities: Vec<Value> = names
        .iter()
        .filter(|(e, _)| about.as_ref().is_none_or(|id| &e.id == id))
        .map(|(e, name)| {
            json!({
                "id": e.id.as_str(),
                "kind": byron_core::scope::kind_str(e.kind),
                "name": name,
            })
        })
        .collect();
    let aliases: Vec<Value> = aliases
        .iter()
        .map(|a| {
            json!({
                "entity": a.entity.as_str(),
                "name": a.name,
                "known_from": a.known_from.to_string(),
                "register": a.register,
            })
        })
        .collect();
    let facts: Vec<Value> = facts
        .iter()
        .map(|f| {
            let mut wire = WireFact::from_model(f);
            if !author {
                // The author's source citation never leaves an Author scope.
                wire.note = String::new();
            }
            serde_json::to_value(wire).unwrap_or(Value::Null)
        })
        .collect();
    Ok(json!({
        "scope": session.scope_label(),
        "as_of": match &scope {
            Scope::Author => Value::Null,
            Scope::Reader { upto } | Scope::Translator { upto, .. } | Scope::Drafter { upto, .. } => json!(upto.to_string()),
        },
        "entities": entities,
        "aliases": aliases,
        "facts": facts,
    }))
}

fn prose_read(session: &AgentSession, args: &Map<String, Value>, _: bool) -> ActionResult {
    let scope = session.narrowed(text(args, "upto"))?;
    let store = session.project.store();
    let from = text(args, "from")
        .map(|t| {
            Position::parse(t).map_err(|e| {
                ActionError::new(
                    format!("`from` is not a position: {e}"),
                    "Give `from` as book.chapter.scene, for example 1.3.1, or leave it out.",
                )
            })
        })
        .transpose()?;
    let mut chunks = store.chunks(&scope, None).map_err(store_error)?;
    chunks.sort_by_key(|c| c.position);
    let chunks: Vec<Value> = chunks
        .iter()
        .filter(|c| from.is_none_or(|f| f.within(&c.position)))
        .map(|c| {
            json!({
                "id": c.id.as_str(),
                "position": c.position.to_string(),
                "text": c.text,
            })
        })
        .collect();
    Ok(json!({ "scope": session.scope_label(), "chunks": chunks }))
}

// ----------------------------------------------------------------- writes

/// A stable id for a fact the caller did not name: the same statement at the
/// same position always gets the same id, so recording it twice is one fact.
fn derived_fact_id(subject: &str, predicate: &str, object: &str, true_from: &str) -> String {
    let scene =
        byron_studio::SceneId::from_string(format!("{subject}\u{1f}{predicate}\u{1f}{true_from}"));
    let hash = byron_core::chunker::chunk_id_for(&scene, 0, object);
    format!("fact_{}", hash.as_str().trim_start_matches("ch_"))
}

fn canon_record_fact(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Recording a fact")?;
    let need = |name: &str, example: &str| {
        text(args, name).ok_or_else(|| {
            ActionError::new(
                format!("`{name}` is required."),
                format!("Call again with `{name}`, for example {example}."),
            )
        })
    };
    let subject = need("subject", "the id of an entity from canon_at")?;
    let predicate = need("predicate", "\"rank\"")?;
    let object = match (text(args, "object"), text(args, "object_entity")) {
        (Some(literal), None) => FactObject::Literal(literal.to_string()),
        (None, Some(entity)) => {
            FactObject::Entity(c::resolve_entity(session, &Scope::Author, entity)?)
        }
        (Some(_), Some(_)) => {
            return Err(ActionError::new(
                "`object` and `object_entity` were both given.",
                "Give `object` for a plain value such as cadet, or `object_entity` when the value is another entity, not both.",
            ))
        }
        (None, None) => {
            return Err(ActionError::new(
                "`object` is required.",
                "Call again with `object`, for example \"cadet\", or with `object_entity` when the value is another entity.",
            ))
        }
    };
    let object_key = match &object {
        FactObject::Literal(literal) => literal.clone(),
        FactObject::Entity(id) => id.as_str().to_string(),
    };
    let confidence = match text(args, "confidence") {
        None => None,
        Some("asserted") => Some(Confidence::Asserted),
        Some("proposed") => Some(Confidence::Proposed),
        Some("disputed") => Some(Confidence::Disputed),
        Some(other) => {
            return Err(ActionError::new(
                format!("`confidence` is `{other}`."),
                "Use asserted, proposed or disputed.",
            ))
        }
    };
    let true_from = need("true_from", "\"1.1.1\"")?;
    let revealed_at = text(args, "revealed_at").unwrap_or(true_from);
    let position = |name: &str, value: &str| {
        Position::parse(value).map_err(|e| {
            ActionError::new(
                format!("`{name}` is not a position: {e}"),
                format!("Give `{name}` as book.chapter.scene, for example 1.1.1."),
            )
        })
    };
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let subject_id = c::resolve_entity(session, &Scope::Author, subject).map_err(|_| {
        ActionError::new(
            format!("There is no entity `{subject}`."),
            "Call canon_at to list entities and use an id or a name from it as `subject`, or add one with canon_record_entity.",
        )
    })?;
    let subject = subject_id.as_str();
    let id = text(args, "id")
        .map(str::to_string)
        .unwrap_or_else(|| derived_fact_id(subject, predicate, &object_key, true_from));
    let existing = snapshot.facts.iter().find(|f| f.id.as_str() == id);
    if existing.is_none() && text(args, "id").is_some() {
        return Err(ActionError::new(
            format!("There is no fact `{id}` to correct."),
            "Call canon_at for the ids of the facts there are, or leave `id` out to record a new fact.",
        ));
    }
    // An empty string for `note`, `true_until`, `when` or `known_by` clears
    // it; leaving the argument out keeps what the fact has.
    let given = |name: &str| args.get(name).and_then(Value::as_str).map(str::trim);
    // Who in the story knows: ids, or names that are one entity's alone.
    let known_by = match given("known_by") {
        None => existing.map(|f| f.known_by.clone()).unwrap_or_default(),
        Some(list) => {
            let mut knowers: Vec<EntityId> = Vec::new();
            for wanted in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
                let id = c::resolve_entity(session, &Scope::Author, wanted)
                    .map_err(|e| ActionError::new(format!("`known_by`: {}", e.message), e.next))?;
                if !knowers.contains(&id) {
                    knowers.push(id);
                }
            }
            knowers
        }
    };
    let fact = Fact {
        id: FactId::from_string(id.clone()),
        subject: EntityId::from_string(subject.to_string()),
        predicate: predicate.to_string(),
        object,
        true_from: position("true_from", true_from)?,
        true_until: match given("true_until") {
            Some("") => None,
            Some(until) => Some(position("true_until", until)?),
            None => existing.and_then(|f| f.true_until),
        },
        revealed_at: position("revealed_at", revealed_at)?,
        known_by,
        provenance: match text(args, "source") {
            Some(source) => Provenance::Imported {
                source: source.to_string(),
            },
            None => existing
                .map(|f| f.provenance.clone())
                .unwrap_or(Provenance::Author),
        },
        confidence: confidence
            .or_else(|| existing.map(|f| f.confidence))
            .unwrap_or(Confidence::Asserted),
        note: given("note")
            .map(str::to_string)
            .or_else(|| existing.map(|f| f.note.clone()))
            .unwrap_or_default(),
        when: match given("when") {
            Some("") => None,
            Some(when) => Some(byron_core::position::StoryTime(when.to_string())),
            None => existing.and_then(|f| f.when.clone()),
        },
    };
    let same =
        existing.is_some_and(|f| serde_json::to_value(f).ok() == serde_json::to_value(&fact).ok());
    let changed = !same;
    let wire = serde_json::to_value(WireFact::from_model(&fact)).unwrap_or(Value::Null);
    let mut stale_report = byron_core::stale::StaleReport::default();
    if !dry_run && changed {
        let is_retcon = existing.is_some();
        let edited = fact.clone();
        session.project.upsert_fact(fact).map_err(|e| {
            ActionError::new(
                format!("The fact was not saved: {e:#}"),
                "Nothing was changed. Fix what the message names and call again.",
            )
        })?;
        if is_retcon {
            if let Ok(rep) = byron_core::stale::flag_stale_for_fact_edit(
                session.project.store(),
                &edited,
                "Retcon edit",
            ) {
                stale_report = rep;
            }
        }
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "created": existing.is_none(),
        "fact": wire,
        "flagged_stale": {
            "facts": stale_report.flagged_facts.iter().map(|f| f.as_str()).collect::<Vec<_>>(),
            "chunks": stale_report.flagged_chunks.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        },
    }))
}

fn kit_export(session: &AgentSession, args: &Map<String, Value>, dry_run: bool) -> ActionResult {
    session.require_author("Exporting a kit")?;
    let scope_name = text(args, "scope").unwrap_or("translator");
    let chapter = args.get("through_chapter").and_then(Value::as_u64);
    let upto =
        match (chapter, text(args, "upto")) {
            (Some(0), _) => return Err(ActionError::new(
                "Chapter numbers start at 1.",
                "Call again with `through_chapter` set to the last chapter the kit should include.",
            )),
            (Some(chapter), None) => Position::end_of_chapter(1, chapter as u32),
            (None, Some(text)) => Position::parse(text).map_err(|e| {
                ActionError::new(
                    format!("`upto` is not a position: {e}"),
                    "Give `upto` as book.chapter.scene.paragraph, or use `through_chapter`.",
                )
            })?,
            (Some(_), Some(_)) => {
                return Err(ActionError::new(
                    "Give `through_chapter` or `upto`, not both.",
                    "Call again with only `through_chapter` (the usual choice).",
                ))
            }
            (None, None) => return Err(ActionError::new(
                "A kit needs a bound: how far the translator or reader may see.",
                "Call again with `through_chapter` set to the last chapter the kit should include.",
            )),
        };
    let scope = match scope_name {
        "translator" => Scope::Translator {
            upto,
            redact: Default::default(),
        },
        "reader" => Scope::Reader { upto },
        other => {
            return Err(ActionError::new(
                format!("`scope` is `{other}`; a kit is for a translator or a reader."),
                "Call again with `scope` set to `translator` or `reader`.",
            ))
        }
    };
    let store = session.project.store();
    let visible = store.chunks(&scope, None).map_err(store_error)?.len();
    let total = store
        .chunks(&Scope::Author, None)
        .map_err(store_error)?
        .len();
    let preview = json!({
        "scope": scope_name,
        "upto": upto.to_string(),
        "chunks": visible,
        "total_chunks": total,
        "facts": store.facts(&scope, None, None).map_err(store_error)?.len(),
    });
    if dry_run {
        return Ok(json!({ "dry_run": true, "changed": false, "would_export": preview }));
    }
    let out = path_text(args, "out").ok_or_else(|| {
        ActionError::new(
            "`out` is required to export.",
            "Call again with `out` set to a folder that does not exist yet, or with `dry_run` to see what the kit would hold.",
        )
    })?;
    let out = Path::new(out);
    let export = |to: &Path| {
        byron_formats::export_series(store, &scope, to).map_err(|e| {
            ActionError::new(
                format!("The kit was not exported: {e:#}"),
                "Nothing was written to the destination. Fix what the message names and call again.",
            )
        })
    };
    if out.exists() {
        // Exporting the same kit to the same place again is not an error:
        // build it beside the destination and compare.
        let fresh = out.with_extension("byron-export-check");
        let _ = std::fs::remove_dir_all(&fresh);
        export(&fresh)?;
        let diff = byron_formats::diff_kits(out, &fresh);
        let _ = std::fs::remove_dir_all(&fresh);
        return match diff {
            Ok(entries) if entries.is_empty() => Ok(json!({
                "dry_run": false,
                "changed": false,
                "exported": preview,
                "path": out.display().to_string(),
            })),
            _ => Err(ActionError::new(
                format!("{} already holds something else.", out.display()),
                "Choose a folder that does not exist yet. Byron never overwrites an exported kit.",
            )),
        };
    }
    export(out)?;
    Ok(json!({
        "dry_run": false,
        "changed": true,
        "exported": preview,
        "path": out.display().to_string(),
    }))
}

// --------------------------------------------------------------- registry

const UPTO: ParamSpec = ParamSpec {
    name: "upto",
    kind: ParamKind::String,
    required: false,
    help: "Look no further than this position (book.chapter.scene). It can only narrow the session's scope.",
};

const THREAD: ParamSpec = ParamSpec {
    name: "thread",
    kind: ParamKind::String,
    required: true,
    help: "The thread: its id or exact title, from thread_list.",
};

static REGISTRY: &[ActionSpec] = &[
    ActionSpec {
        name: "project_status",
        title: "Project status",
        journey: "B-02",
        description: "The project's title and kind, this session's scope, and how much canon and prose that scope can see.",
        params: &[],
        writes: false,
        aliases: &[],
        run: project_status,
    },
    ActionSpec {
        name: "canon_at",
        title: "What is known at this point",
        journey: "B-22",
        description: "Entities, the names the reader knows them by, and the facts revealed, as of the session's scope or an earlier position. Nothing later is returned.",
        params: &[
            UPTO,
            ParamSpec {
                name: "about",
                kind: ParamKind::String,
                required: false,
                help: "Only this entity (an id from an earlier canon_at).",
            },
        ],
        writes: false,
        aliases: &[],
        run: canon_at,
    },
    ActionSpec {
        name: "prose_read",
        title: "Read the prose",
        journey: "B-10",
        description: "The manuscript in reading order, as chunks with their ids and positions, within the session's scope.",
        params: &[
            ParamSpec {
                name: "from",
                kind: ParamKind::String,
                required: false,
                help: "Start at this position (book.chapter.scene).",
            },
            UPTO,
        ],
        writes: false,
        aliases: &[],
        run: prose_read,
    },
    ActionSpec {
        name: "canon_record_fact",
        title: "Record a fact",
        journey: "B-20",
        description: "Record or correct a fact about an entity, with when it becomes true, when the reader learns it, and its source. Author sessions only.",
        params: &[
            ParamSpec { name: "subject", kind: ParamKind::String, required: true, help: "The entity the fact is about: its id or a name." },
            ParamSpec { name: "predicate", kind: ParamKind::String, required: true, help: "What is being stated, for example rank." },
            ParamSpec { name: "object", kind: ParamKind::String, required: false, help: "The value, for example cadet. Give this or object_entity." },
            ParamSpec { name: "object_entity", kind: ParamKind::String, required: false, help: "The value when it is another entity: its id or a name." },
            ParamSpec { name: "true_from", kind: ParamKind::String, required: true, help: "Position where it becomes true in the story (book.chapter.scene)." },
            ParamSpec { name: "true_until", kind: ParamKind::String, required: false, help: "Position where it stops being true, if it does. An empty string clears it." },
            ParamSpec { name: "revealed_at", kind: ParamKind::String, required: false, help: "Position where the reader learns it. Defaults to true_from." },
            ParamSpec { name: "confidence", kind: ParamKind::String, required: false, help: "asserted (default), proposed or disputed." },
            ParamSpec { name: "note", kind: ParamKind::String, required: false, help: "Source citation or note. Never leaves an Author scope. An empty string clears it." },
            ParamSpec { name: "source", kind: ParamKind::String, required: false, help: "Name of the work it was imported from, if any." },
            ParamSpec { name: "known_by", kind: ParamKind::String, required: false, help: "Who in the story knows it: entity ids (or names that only one entity has), separated by commas. An empty string means nobody is recorded." },
            ParamSpec { name: "when", kind: ParamKind::String, required: false, help: "The in-world date or time, in the author's own words. Never used to decide what a reader sees. An empty string clears it." },
            ParamSpec { name: "id", kind: ParamKind::String, required: false, help: "Id of an existing fact to correct. Without it the same statement always maps to the same fact." },
        ],
        writes: true,
        aliases: &[],
        run: canon_record_fact,
    },
    ActionSpec {
        name: "kit_export",
        title: "Export a kit for a translator",
        journey: "B-42",
        description: "Write a kit that holds only what a reader knows through a chapter. A dry run reports what the kit would contain. Author sessions only.",
        params: &[
            ParamSpec { name: "through_chapter", kind: ParamKind::Integer, required: false, help: "The last chapter the kit includes." },
            ParamSpec { name: "upto", kind: ParamKind::String, required: false, help: "An exact bound instead of through_chapter (book.chapter.scene.paragraph)." },
            ParamSpec { name: "scope", kind: ParamKind::String, required: false, help: "translator (default) or reader." },
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination folder; must not exist yet. Not needed for a dry run." },
        ],
        writes: true,
        aliases: &[],
        run: kit_export,
    },
    ActionSpec {
        name: "project_create",
        title: "Start a new project",
        journey: "B-01",
        description: "Create a project folder for a story: your own work, a reference canon, or a fix-it.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Folder to create; must not exist yet." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "The series title." },
            ParamSpec { name: "kind", kind: ParamKind::String, required: false, help: "original (default), reference or fix_it." },
        ],
        writes: true,
        aliases: &["init"],
        run: p::project_create,
    },
    ActionSpec {
        name: "scene_add",
        title: "Add a scene",
        journey: "B-10",
        description: "Add an empty scene at a chapter and scene number.",
        params: &[
            ParamSpec { name: "title", kind: ParamKind::String, required: true, help: "The scene's title." },
            ParamSpec { name: "chapter", kind: ParamKind::Integer, required: true, help: "Chapter number, from 1." },
            ParamSpec { name: "scene", kind: ParamKind::Integer, required: true, help: "Scene number within the chapter, from 1." },
            ParamSpec { name: "book", kind: ParamKind::Integer, required: false, help: "Book number in a series, from 1. Book 1 when left out." },
        ],
        writes: true,
        aliases: &[],
        run: p::scene_add,
    },
    ActionSpec {
        name: "scene_save",
        title: "Save a scene's text",
        journey: "B-10",
        description: "Replace the whole text of a scene. The text is stored exactly as given.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "Scene id, or its position such as 1.3.1." },
            ParamSpec { name: "text", kind: ParamKind::String, required: true, help: "The whole text of the scene." },
        ],
        writes: true,
        aliases: &[],
        run: p::scene_save,
    },
    ActionSpec {
        name: "manuscript_import",
        title: "Bring in Markdown chapters",
        journey: "B-04",
        description: "Import a folder of Markdown files: each file is a chapter, each # heading starts a scene.",
        params: &[ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Folder of .md chapter files." }],
        writes: true,
        aliases: &["import"],
        run: p::manuscript_import,
    },
    ActionSpec {
        name: "archive_import",
        title: "Bring in an Author archive",
        journey: "B-46",
        description: "Import a whole project exported as an Author archive, for example from another machine. A scoped kit is refused.",
        params: &[ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Folder of the archive." }],
        writes: true,
        aliases: &[],
        run: p::archive_import,
    },
    ActionSpec {
        name: "note_list",
        title: "Notebook",
        journey: "B-18",
        description: "The author's notebook, oldest first. Only an Author session has one: any other session gets an empty list.",
        params: &[],
        writes: false,
        aliases: &[],
        run: n::note_list,
    },
    ActionSpec {
        name: "note_add",
        title: "Jot a note",
        journey: "B-18",
        description: "Keep a line in the notebook. It is the author's alone: no kit, reader or translator scope carries it.",
        params: &[ParamSpec { name: "body", kind: ParamKind::String, required: true, help: "The note." }],
        writes: true,
        aliases: &[],
        run: n::note_add,
    },
    ActionSpec {
        name: "marker_list",
        title: "Markers",
        journey: "B-16",
        description: "The marked stretches of prose this scope can read, each with its kind, its words and its note. An Author session also sees the markers whose words were rewritten and that wait to be reattached.",
        params: &[ParamSpec { name: "scene", kind: ParamKind::String, required: false, help: "Only this scene: its id or position." }],
        writes: false,
        aliases: &[],
        run: m::marker_list,
    },
    ActionSpec {
        name: "marker_add",
        title: "Mark a selection",
        journey: "B-16",
        description: "Mark a stretch of a scene as a foreshadowing, payoff, motif, wordplay, meaningful name, load-bearing detail or note, with a note and a link to a thread or a fact.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "The scene: its id or position such as 1.3.1." },
            ParamSpec { name: "kind", kind: ParamKind::String, required: true, help: "foreshadow, payoff, motif, wordplay, meaningful_name, load_bearing or note." },
            ParamSpec { name: "text", kind: ParamKind::String, required: false, help: "The words to mark, exactly as they stand in the scene." },
            ParamSpec { name: "occurrence", kind: ParamKind::Integer, required: false, help: "Which one, from 1, when the words occur more than once." },
            ParamSpec { name: "start", kind: ParamKind::Integer, required: false, help: "Instead of text: where the selection starts, in UTF-16 units from the start of the scene." },
            ParamSpec { name: "end", kind: ParamKind::Integer, required: false, help: "Instead of text: where the selection ends." },
            ParamSpec { name: "note", kind: ParamKind::String, required: false, help: "Why it is marked. The author's alone unless a kit is told otherwise." },
            ParamSpec { name: "note_visibility", kind: ParamKind::String, required: false, help: "author (default), translator or reader. Default notes stay out of translator kits." },
            ParamSpec { name: "thread", kind: ParamKind::String, required: false, help: "Id of the thread it belongs to, from thread_list." },
            ParamSpec { name: "fact", kind: ParamKind::String, required: false, help: "Id of the fact it rests on, from canon_at." },
        ],
        writes: true,
        aliases: &[],
        run: m::marker_add,
    },
    ActionSpec {
        name: "marker_reattach",
        title: "Reattach a marker to new words",
        journey: "B-31",
        description: "Attach a marker whose words were rewritten to a new selection. Its note and links come with it.",
        params: &[
            ParamSpec { name: "proposal", kind: ParamKind::String, required: true, help: "The waiting marker: its `proposal` id from marker_list." },
            ParamSpec { name: "text", kind: ParamKind::String, required: false, help: "The words to mark, exactly as they stand in the scene." },
            ParamSpec { name: "occurrence", kind: ParamKind::Integer, required: false, help: "Which one, from 1, when the words occur more than once." },
            ParamSpec { name: "start", kind: ParamKind::Integer, required: false, help: "Instead of text: where the selection starts, in UTF-16 units from the start of the scene." },
            ParamSpec { name: "end", kind: ParamKind::Integer, required: false, help: "Instead of text: where the selection ends." },
            ParamSpec { name: "scene", kind: ParamKind::String, required: false, help: "Another scene, if the words moved there. Defaults to the scene it was in." },
            ParamSpec { name: "kind", kind: ParamKind::String, required: false, help: "A different kind, if it changed." },
        ],
        writes: true,
        aliases: &[],
        run: m::marker_reattach,
    },
    ActionSpec {
        name: "marker_reject",
        title: "Let a waiting marker go",
        journey: "B-31",
        description: "Decide that a marker whose words were rewritten is no longer wanted. It leaves the queue; nothing else changes.",
        params: &[ParamSpec { name: "proposal", kind: ParamKind::String, required: true, help: "The waiting marker: its `proposal` id from marker_list." }],
        writes: true,
        aliases: &[],
        run: m::marker_reject,
    },
    ActionSpec {
        name: "thread_list",
        title: "Threads and ideas",
        journey: "B-30",
        description: "Every promise the story has made: open, overdue, paid and dropped threads, with counts. An Author session also sees ideas not yet placed, notes, and what the continuity check says is overdue.",
        params: &[],
        writes: false,
        aliases: &[],
        run: t::thread_list,
    },
    ActionSpec {
        name: "thread_idea_add",
        title: "Catch an idea",
        journey: "B-29",
        description: "Keep an idea before it has a place in the story. It is the author's alone: no kit, reader or translator scope can see it.",
        params: &[
            ParamSpec { name: "title", kind: ParamKind::String, required: true, help: "The idea, in a line." },
            ParamSpec { name: "notes", kind: ParamKind::String, required: false, help: "Anything else about it. Never leaves an Author scope." },
        ],
        writes: true,
        aliases: &[],
        run: t::thread_idea_add,
    },
    ActionSpec {
        name: "thread_promote",
        title: "Promote an idea to a thread",
        journey: "B-29",
        description: "Give an idea the position where the story first raises it. From then on it is an open thread: a promise to the reader.",
        params: &[
            THREAD,
            ParamSpec { name: "opened_at", kind: ParamKind::String, required: true, help: "Position where the story raises it (book.chapter.scene)." },
            ParamSpec { name: "max_gap", kind: ParamKind::Integer, required: false, help: "Chapters it may go untouched before the check calls it overdue." },
            ParamSpec { name: "load_bearing", kind: ParamKind::Boolean, required: false, help: "Whether the plot depends on it being paid." },
        ],
        writes: true,
        aliases: &[],
        run: t::thread_promote,
    },
    ActionSpec {
        name: "thread_pay",
        title: "Mark a thread paid",
        journey: "B-30",
        description: "Record where the story keeps a promise.",
        params: &[
            THREAD,
            ParamSpec { name: "paid_at", kind: ParamKind::String, required: true, help: "Position where it is paid (book.chapter.scene)." },
        ],
        writes: true,
        aliases: &[],
        run: t::thread_pay,
    },
    ActionSpec {
        name: "thread_drop",
        title: "Drop a thread",
        journey: "B-30",
        description: "Record that the story will not pay this promise. The thread is kept, as dropped.",
        params: &[THREAD],
        writes: true,
        aliases: &[],
        run: t::thread_drop,
    },
    ActionSpec {
        name: "assist_ask",
        title: "Ask a model about the canon",
        journey: "B-23",
        description: "Ask a question of the canon as it stands at a point in the story. Only facts this session can see, revealed by then, are sent, and the answer cites them. With no fact established there, it says so without calling a model. A dry run shows every item that would be sent, the provider and the model; sending needs that preview's approval.",
        params: &[
            ParamSpec { name: "question", kind: ParamKind::String, required: true, help: "The question, in a line." },
            ParamSpec { name: "at", kind: ParamKind::String, required: true, help: "The point it is asked from (book.chapter.scene). Nothing revealed later is sent." },
            ParamSpec { name: "exclude_items", kind: ParamKind::String, required: false, help: "Comma-separated preview item ids to leave out of the request (B-38)." },
            ParamSpec { name: "approval", kind: ParamKind::String, required: false, help: "The approval a dry run returned. Required to send." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Makes a retried send safe: the same key is never sent twice." },
        ],
        writes: false,
        aliases: &[],
        run: assist::assist_ask,
    },
    ActionSpec {
        name: "assist_critique",
        title: "Have a model critique a scene",
        journey: "B-39",
        description: "Send one scene's saved text (never an unsaved draft) for critique, with the author's continuity findings for it in an Author session. The critique is returned, not written anywhere. A dry run shows what would be sent; sending needs its approval.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "The scene: its id or its position (book.chapter.scene)." },
            ParamSpec { name: "exclude_items", kind: ParamKind::String, required: false, help: "Comma-separated preview item ids to leave out of the request (B-38)." },
            ParamSpec { name: "approval", kind: ParamKind::String, required: false, help: "The approval a dry run returned. Required to send." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Makes a retried send safe: the same key is never sent twice." },
        ],
        writes: false,
        aliases: &[],
        run: assist::assist_critique,
    },
    ActionSpec {
        name: "assist_continue",
        title: "Continue a scene into scratch with a model",
        journey: "B-39",
        description: "Draft a continuation of a scene into scratch text using only canon, plan, and voice context visible to this session. Never modifies the manuscript. Preview-gated with approval token and per-item exclusion.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "The scene: its id or its position (book.chapter.scene)." },
            ParamSpec { name: "instruction", kind: ParamKind::String, required: false, help: "Optional direction for how the scene should continue." },
            ParamSpec { name: "exclude_items", kind: ParamKind::String, required: false, help: "Comma-separated preview item ids to leave out of the request (B-38)." },
            ParamSpec { name: "approval", kind: ParamKind::String, required: false, help: "The approval a dry run returned. Required to send." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Makes a retried send safe: the same key is never sent twice." },
        ],
        writes: false,
        aliases: &[],
        run: assist::assist_continue,
    },
    ActionSpec {
        name: "assist_rewrite",
        title: "Rewrite a selection into scratch with a model",
        journey: "B-39",
        description: "Rewrite an exact passage from a scene's saved text into scratch text using only canon and voice context visible to this session. Returns both original and rewritten text; never modifies the manuscript. Preview-gated.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "The scene: its id or its position (book.chapter.scene)." },
            ParamSpec { name: "selection", kind: ParamKind::String, required: true, help: "The exact passage from the scene's saved text to rewrite." },
            ParamSpec { name: "instruction", kind: ParamKind::String, required: true, help: "How to rewrite the passage." },
            ParamSpec { name: "exclude_items", kind: ParamKind::String, required: false, help: "Comma-separated preview item ids to leave out of the request (B-38)." },
            ParamSpec { name: "approval", kind: ParamKind::String, required: false, help: "The approval a dry run returned. Required to send." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Makes a retried send safe: the same key is never sent twice." },
        ],
        writes: false,
        aliases: &[],
        run: assist::assist_rewrite,
    },
    ActionSpec {
        name: "assist_extract",
        title: "Extract facts from a scene with a model",
        journey: "B-24",
        description: "Send one scene's saved text and the project's entities, and get back suggested facts. Nothing enters canon until each is accepted with assist_accept. A dry run shows what would be sent; sending needs its approval. Author sessions only.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "The scene: its id or its position (book.chapter.scene)." },
            ParamSpec { name: "exclude_items", kind: ParamKind::String, required: false, help: "Comma-separated preview item ids to leave out of the request (B-38)." },
            ParamSpec { name: "approval", kind: ParamKind::String, required: false, help: "The approval a dry run returned. Required to send." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Makes a retried send safe: the same key is never sent twice." },
        ],
        writes: true,
        aliases: &[],
        run: assist::assist_extract,
    },
    ActionSpec {
        name: "assist_accept",
        title: "Accept an extracted fact",
        journey: "B-24",
        description: "Record one suggestion from an extraction as a proposed fact, with the model as its provenance. The scene must still be the text that was sent. Accepting the same suggestion again changes nothing. Author sessions only.",
        params: &[
            ParamSpec { name: "request_id", kind: ParamKind::String, required: true, help: "The request_id assist_extract returned." },
            ParamSpec { name: "index", kind: ParamKind::Integer, required: true, help: "The suggestion's index." },
        ],
        writes: true,
        aliases: &[],
        run: assist::assist_accept,
    },
    ActionSpec {
        name: "assist_keep",
        title: "Keep a model's response in the notebook",
        journey: "B-39",
        description: "Keep an answer or critique, as edited, in the author's notebook, which no kit carries. Keeping the same text again changes nothing. Author sessions only.",
        params: &[
            ParamSpec { name: "request_id", kind: ParamKind::String, required: true, help: "The request_id the send returned." },
            ParamSpec { name: "text", kind: ParamKind::String, required: true, help: "What to keep." },
        ],
        writes: true,
        aliases: &[],
        run: assist::assist_keep,
    },
    ActionSpec {
        name: "thread_reopen",
        title: "Reopen a thread",
        journey: "B-30",
        description: "Make a paid or dropped thread open again.",
        params: &[THREAD],
        writes: true,
        aliases: &[],
        run: t::thread_reopen,
    },
    ActionSpec {
        name: "thread_edit",
        title: "Edit a thread",
        journey: "B-30",
        description: "Change a thread's title, notes, where it opens, how many chapters it may go quiet, whether the plot rests on it, and who it concerns. Only what is given changes; its status and payoff stay. Author sessions only.",
        params: &[
            THREAD,
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "A new title. No other thread may have it." },
            ParamSpec { name: "notes", kind: ParamKind::String, required: false, help: "The author's notes; an empty value clears them. Never leaves an Author scope." },
            ParamSpec { name: "opened_at", kind: ParamKind::String, required: false, help: "Where the story raises it (book.chapter.scene). Not for an idea." },
            ParamSpec { name: "max_gap", kind: ParamKind::String, required: false, help: "Chapters it may go untouched before it is overdue, as a whole number; empty for no limit." },
            ParamSpec { name: "load_bearing", kind: ParamKind::Boolean, required: false, help: "Whether the plot depends on it being paid." },
            ParamSpec { name: "entities", kind: ParamKind::String, required: false, help: "Who it concerns, separated by commas: ids, or names only one entity has. Empty clears; the list replaces the old one." },
        ],
        writes: true,
        aliases: &[],
        run: t::thread_edit,
    },
    ActionSpec {
        name: "canon_true_at",
        title: "What is true of someone at a point in the story",
        journey: "B-22",
        description: "The facts true of one entity at a story position, as far as the session's scope knows them. canon_at answers what the reader knows; this answers what holds in the story at that moment.",
        params: &[
            ParamSpec { name: "entity", kind: ParamKind::String, required: true, help: "The entity: its id or a name this scope knows." },
            ParamSpec { name: "at", kind: ParamKind::String, required: true, help: "Story position (book.chapter.scene)." },
        ],
        writes: false,
        aliases: &["facts-at"],
        run: c::canon_true_at,
    },
    ActionSpec {
        name: "continuity_check",
        title: "Check continuity",
        journey: "B-35",
        description: "Run the continuity check over the whole story or a range: names used before the reader learns them, facts that contradict, threads left open. Honours disabled rules from checker_set_rule plus optional `skip`. Author sessions only. Changes nothing.",
        params: &[
            ParamSpec { name: "from", kind: ParamKind::String, required: false, help: "Start of the range: a chapter number or book.chapter.scene. Give with until." },
            ParamSpec { name: "until", kind: ParamKind::String, required: false, help: "End of the range: a chapter number or book.chapter.scene." },
            ParamSpec { name: "skip", kind: ParamKind::String, required: false, help: "Comma-separated rule ids to skip for this run." },
        ],
        writes: false,
        aliases: &["check"],
        run: c::continuity_check,
    },
    ActionSpec {
        name: "checker_rules",
        title: "List checker rules",
        journey: "B-35",
        description: "List every continuity checker rule with its enabled/disabled state. Author sessions only.",
        params: &[],
        writes: false,
        aliases: &[],
        run: c::checker_rules,
    },
    ActionSpec {
        name: "checker_set_rule",
        title: "Enable or disable a checker rule",
        journey: "B-35",
        description: "Toggle a continuity checker rule on or off for this project. Author sessions only.",
        params: &[
            ParamSpec { name: "rule", kind: ParamKind::String, required: true, help: "Rule id from checker_rules." },
            ParamSpec { name: "enabled", kind: ParamKind::Boolean, required: true, help: "true to enable, false to skip." },
        ],
        writes: true,
        aliases: &[],
        run: c::checker_set_rule,
    },
    ActionSpec {
        name: "checker_apply_fix",
        title: "Apply a safe finding fix",
        journey: "B-35",
        description: "Apply a safe, explicit fix for a finding from continuity_check (e.g. replace an early name or mark a conflicting fact disputed). Never runs automatically. Author sessions only.",
        params: &[
            ParamSpec { name: "finding", kind: ParamKind::String, required: true, help: "Finding id from continuity_check." },
            ParamSpec { name: "mode", kind: ParamKind::String, required: false, help: "For early_reveal: replace (default) or reveal." },
            ParamSpec { name: "replacement", kind: ParamKind::String, required: false, help: "Explicit replacement text for early_reveal replace mode." },
        ],
        writes: true,
        aliases: &[],
        run: c::checker_apply_fix,
    },
    ActionSpec {
        name: "kit_leak_test",
        title: "Test that kits leak nothing",
        journey: "B-42",
        description: "Export a reader kit and a translator kit of the whole story to a temporary folder and verify, file by file, that nothing hidden is in them. Author sessions only. Changes nothing in the project.",
        params: &[],
        writes: false,
        aliases: &["leaktest"],
        run: c::kit_leak_test,
    },
    ActionSpec {
        name: "checkpoint_record",
        title: "Record a checkpoint",
        journey: "B-40",
        description: "Record the saved state of the whole project. With nothing new since the last checkpoint, nothing is recorded.",
        params: &[ParamSpec { name: "message", kind: ParamKind::String, required: true, help: "What changed." }],
        writes: true,
        aliases: &[],
        run: p::checkpoint_record,
    },
    ActionSpec {
        name: "checkpoint_list",
        title: "List checkpoints",
        journey: "B-40",
        description: "The project's checkpoints, newest first.",
        params: &[],
        writes: false,
        aliases: &[],
        run: p::checkpoint_list,
    },
    ActionSpec {
        name: "checkpoint_pending",
        title: "What changed since the last checkpoint",
        journey: "B-40",
        description: "The saved changes since the last checkpoint, as a patch.",
        params: &[],
        writes: false,
        aliases: &[],
        run: p::checkpoint_pending,
    },
    ActionSpec {
        name: "publish",
        title: "Publish the manuscript",
        journey: "B-45",
        description: "Write the manuscript as Markdown, HTML or DOCX into a new folder.",
        params: &[
            ParamSpec { name: "format", kind: ParamKind::String, required: false, help: "markdown (default), html or docx." },
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination folder; must not exist yet. Not needed for a dry run." },
        ],
        writes: true,
        aliases: &[],
        run: p::publish,
    },
    ActionSpec {
        name: "kit_diff",
        title: "What changed between two kits",
        journey: "B-43",
        description: "Compare two exported kits: what changed by id, and which chunks of prose a translator should revisit.",
        params: &[
            ParamSpec { name: "old", kind: ParamKind::String, required: true, help: "Folder of the earlier kit." },
            ParamSpec { name: "new", kind: ParamKind::String, required: true, help: "Folder of the later kit." },
        ],
        writes: false,
        aliases: &[],
        run: p::kit_diff,
    },
    ActionSpec {
        name: "returns_import",
        title: "Bring a translator's notes back",
        journey: "B-44",
        description: "Import a translator-returns file into the review queue. It changes no canon and no prose.",
        params: &[ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "The .jsonl file the translator sent." }],
        writes: true,
        aliases: &[],
        run: p::returns_import,
    },
    ActionSpec {
        name: "returns_list",
        title: "Translator notes",
        journey: "B-44",
        description: "The translator's notes, each with whether what it points at still matches what the translator saw.",
        params: &[],
        writes: false,
        aliases: &[],
        run: p::returns_list,
    },
    ActionSpec {
        name: "returns_decide",
        title: "Resolve or reject a translator note",
        journey: "B-44",
        description: "Mark a pending note as resolved or rejected. Nothing else changes.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Note id from returns_list." },
            ParamSpec { name: "decision", kind: ParamKind::String, required: true, help: "resolve or reject." },
        ],
        writes: true,
        aliases: &[],
        run: p::returns_decide,
    },
    ActionSpec {
        name: "checkpoint_restore",
        title: "Restore a checkpoint as a copy",
        journey: "B-41",
        description: "Make a new project from a checkpoint, in another folder. The project and its history are never changed.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Checkpoint id from checkpoint_list." },
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Folder for the copy; must not exist yet. Not needed for a dry run." },
        ],
        writes: true,
        aliases: &[],
        run: p::checkpoint_restore,
    },
    ActionSpec {
        name: "project_fork",
        title: "Fork the reference into a fix-it",
        journey: "B-27",
        description: "Copy this project into a new fix-it project that remembers this one as its reference. This project is not changed.",
        params: &[
            ParamSpec { name: "title", kind: ParamKind::String, required: true, help: "Title of the fix-it." },
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Folder for the fork; must not exist yet. Not needed for a dry run." },
        ],
        writes: true,
        aliases: &[],
        run: p::project_fork,
    },
    ActionSpec {
        name: "divergence_compare",
        title: "Differences from the reference",
        journey: "B-28",
        description: "For a fix-it project: each fact compared with the reference it was forked from, with any decision recorded about it.",
        params: &[],
        writes: false,
        aliases: &[],
        run: p::divergence_compare,
    },
    ActionSpec {
        name: "divergence_decide",
        title: "Record whether a difference is intentional",
        journey: "B-28",
        description: "Record that a difference from the reference is meant, or is a mistake to fix, with the reason. The canon is not changed.",
        params: &[
            ParamSpec { name: "fact", kind: ParamKind::String, required: true, help: "Fact id from divergence_compare." },
            ParamSpec { name: "intentional", kind: ParamKind::Boolean, required: true, help: "true if the difference is meant." },
            ParamSpec { name: "reason", kind: ParamKind::String, required: true, help: "Why, in a sentence." },
        ],
        writes: true,
        aliases: &[],
        run: p::divergence_decide,
    },
    ActionSpec {
        name: "canon_record_entity",
        title: "Record a character, place or thing",
        journey: "B-20",
        description: "Add an entity, or rename one by id. A name that is already taken is refused unless allow_same_name says a namesake is meant. Give request_key to make a retry safe.",
        params: &[
            ParamSpec { name: "name", kind: ParamKind::String, required: true, help: "The author's name for it." },
            ParamSpec { name: "kind", kind: ParamKind::String, required: false, help: "character (default), place, object, faction, concept or rule." },
            ParamSpec { name: "id", kind: ParamKind::String, required: false, help: "Id of an existing entity to rename." },
            ParamSpec { name: "notes", kind: ParamKind::String, required: false, help: "The author's notes on it. Never leaves an Author scope." },
            ParamSpec { name: "allow_same_name", kind: ParamKind::Boolean, required: false, help: "Create it although an entity of this name and kind exists: a namesake." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Any string of your own for this request. Sending the request again with the same key finds the entity it created and creates nothing." },
        ],
        writes: true,
        aliases: &[],
        run: p::canon_record_entity,
    },
    ActionSpec {
        name: "canon_record_alias",
        title: "Record a name the reader learns",
        journey: "B-21",
        description: "Record a name for an entity and the position from which the reader knows it.",
        params: &[
            ParamSpec { name: "entity", kind: ParamKind::String, required: true, help: "The entity: its id or a name." },
            ParamSpec { name: "name", kind: ParamKind::String, required: true, help: "The name." },
            ParamSpec { name: "known_from", kind: ParamKind::String, required: true, help: "Position where the reader learns it (book.chapter.scene)." },
            ParamSpec { name: "known_until", kind: ParamKind::String, required: false, help: "Position where the name stops being used, if any." },
            ParamSpec { name: "register", kind: ParamKind::String, required: false, help: "How the name is used, for example formal or pet name." },
        ],
        writes: true,
        aliases: &[],
        run: p::canon_record_alias,
    },
    ActionSpec {
        name: "archive_export",
        title: "Export the whole project",
        journey: "B-46",
        description: "Write an Author archive of everything, to carry the project to another machine. It is not a kit: never give it to a translator.",
        params: &[ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination folder; must not exist yet. Not needed for a dry run." }],
        writes: true,
        aliases: &[],
        run: p::archive_export,
    },
    ActionSpec {
        name: "plan_list",
        title: "The plan",
        journey: "B-32",
        description: "Every plan node the scope can see, with its span, status and synopsis. An Author session also sees each node's summary and the threads and facts it carries.",
        params: &[],
        writes: false,
        aliases: &[],
        run: pl::plan_list,
    },
    ActionSpec {
        name: "plan_save",
        title: "Plan a part of the story",
        journey: "B-32",
        description: "Add a plan node, or change one by id: its label, span, parent, order, status, summary, synopsis, and the threads and facts it carries. Arguments left out keep what the node has; an empty string clears. Without id or request_key, the same label at the same start under the same parent is the same node.",
        params: &[
            ParamSpec { name: "label", kind: ParamKind::String, required: false, help: "What it is: \"Act one\", \"chapter\", \"the duel\". Required for a new node." },
            ParamSpec { name: "from", kind: ParamKind::String, required: false, help: "Where its span starts (book.chapter.scene). Required for a new node." },
            ParamSpec { name: "until", kind: ParamKind::String, required: false, help: "Where its span ends, not included. An empty string makes it open-ended." },
            ParamSpec { name: "summary", kind: ParamKind::String, required: false, help: "What happens, written with hindsight. Never leaves an Author scope." },
            ParamSpec { name: "synopsis", kind: ParamKind::String, required: false, help: "A reader-safe line, the only plan text a kit may carry. An empty string clears it." },
            ParamSpec { name: "status", kind: ParamKind::String, required: false, help: "planned (default), drafted, written or cut." },
            ParamSpec { name: "parent", kind: ParamKind::String, required: false, help: "Id of the node it belongs under. An empty string makes it top-level." },
            ParamSpec { name: "order", kind: ParamKind::Integer, required: false, help: "Its place among its siblings; a new node goes last." },
            ParamSpec { name: "threads", kind: ParamKind::String, required: false, help: "Threads it carries: ids or exact titles, separated by commas. An empty string clears." },
            ParamSpec { name: "facts_to_establish", kind: ParamKind::String, required: false, help: "Fact ids that become true or known in it, separated by commas." },
            ParamSpec { name: "facts_to_plant", kind: ParamKind::String, required: false, help: "Fact ids it only hints at, separated by commas." },
            ParamSpec { name: "id", kind: ParamKind::String, required: false, help: "Id of an existing node to change." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Any string of your own for this request. Sending it again with the same key finds the node it created." },
        ],
        writes: true,
        aliases: &[],
        run: pl::plan_save,
    },
    ActionSpec {
        name: "voice_phase_list",
        title: "Voice phases",
        journey: "B-34",
        description: "How each character sounds over a stretch of the story: every voice phase the scope can see, with its span and its SillyTavern card. A reader or translator gets the name it has been told, never the author's, and never the author's system prompt.",
        params: &[
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "Only this character's phases: an id, or a name the scope knows." },
        ],
        writes: false,
        aliases: &[],
        run: vp::voice_phase_list,
    },
    ActionSpec {
        name: "voice_phase_save",
        title: "Define a voice phase",
        journey: "B-34",
        description: "Add a voice phase for a character, or change one by id: its label, span and card fields. Arguments left out keep what the phase has; an empty card field removes it. Other card keys, from an imported card, are kept. Without id or request_key, the same label for the same character is the same phase.",
        params: &[
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "The character: an id, or a name only one entity has. Required for a new phase." },
            ParamSpec { name: "label", kind: ParamKind::String, required: false, help: "\"before the exile\", \"as Duke\". Required for a new phase." },
            ParamSpec { name: "from", kind: ParamKind::String, required: false, help: "Where this voice starts (book.chapter.scene). Required for a new phase." },
            ParamSpec { name: "until", kind: ParamKind::String, required: false, help: "Where it stops, not included. An empty string means it is the current voice." },
            ParamSpec { name: "description", kind: ParamKind::String, required: false, help: "Card: who they are in this phase." },
            ParamSpec { name: "personality", kind: ParamKind::String, required: false, help: "Card: how they speak and behave." },
            ParamSpec { name: "scenario", kind: ParamKind::String, required: false, help: "Card: where they are in the story." },
            ParamSpec { name: "mes_example", kind: ParamKind::String, required: false, help: "Card: example dialogue, in SillyTavern's <START> form." },
            ParamSpec { name: "system_prompt", kind: ParamKind::String, required: false, help: "Card: the author's direction for a model. Never leaves an Author scope." },
            ParamSpec { name: "examples_from_prose", kind: ParamKind::Boolean, required: false, help: "Fill the example dialogue from the manuscript inside the phase, within each kit's scope." },
            ParamSpec { name: "id", kind: ParamKind::String, required: false, help: "Id of an existing phase to change." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Any string of your own for this request. Sending it again with the same key finds the phase it created." },
        ],
        writes: true,
        aliases: &[],
        run: vp::voice_phase_save,
    },
    ActionSpec {
        name: "canon_here",
        title: "Canon where I am writing",
        journey: "B-14",
        description: "For a position, its prose, and an optional caret byte offset: each entity mentioned (sorted around the caret when given), what the reader knows there, what is revealed later, and unlinked alias candidates for Link/Ignore offers. Author only.",
        params: &[
            ParamSpec { name: "at", kind: ParamKind::String, required: true, help: "The position, usually the scene's (book.chapter.scene)." },
            ParamSpec { name: "text", kind: ParamKind::String, required: false, help: "The prose to look at, saved or not. Without it, the saved scene at `at`." },
            ParamSpec { name: "caret", kind: ParamKind::Integer, required: false, help: "Optional UTF-8 byte offset of the caret inside the prose." },
        ],
        writes: false,
        aliases: &["canon_at_offset"],
        run: h::canon_here,
    },
    ActionSpec {
        name: "alias_link",
        title: "Link an alias to an entity",
        journey: "B-14",
        description: "Link an unlinked name from the prose to an entity as an alias from a position, clearing it from the ignored list if present. Author only.",
        params: &[
            ParamSpec { name: "entity", kind: ParamKind::String, required: true, help: "The entity: its id or a name." },
            ParamSpec { name: "name", kind: ParamKind::String, required: true, help: "The alias text to link." },
            ParamSpec { name: "known_from", kind: ParamKind::String, required: true, help: "Position where the reader learns this name (book.chapter.scene)." },
            ParamSpec { name: "known_until", kind: ParamKind::String, required: false, help: "Position where the name stops being used, if any." },
            ParamSpec { name: "register", kind: ParamKind::String, required: false, help: "How the name is used, for example formal or pet name." },
        ],
        writes: true,
        aliases: &[],
        run: h::alias_link,
    },
    ActionSpec {
        name: "alias_ignore",
        title: "Ignore an unlinked alias candidate",
        journey: "B-14",
        description: "Suppress an unlinked phrase from future alias-link offers (or restore it with unignore: true). Author only.",
        params: &[
            ParamSpec { name: "name", kind: ParamKind::String, required: true, help: "The phrase to ignore." },
            ParamSpec { name: "unignore", kind: ParamKind::Boolean, required: false, help: "Pass true to restore an ignored phrase." },
        ],
        writes: true,
        aliases: &[],
        run: h::alias_ignore,
    },
    ActionSpec {
        name: "alias_delete",
        title: "Delete an alias",
        journey: "B-21",
        description: "Delete a recorded alias by id, or by entity and name. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: false, help: "Alias id to delete." },
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "Entity id or name (give together with name)." },
            ParamSpec { name: "name", kind: ParamKind::String, required: false, help: "Alias name (give together with entity)." },
        ],
        writes: true,
        aliases: &[],
        run: p::alias_delete,
    },
    ActionSpec {
        name: "prose_early_names",
        title: "Names used before the reader learns them",
        journey: "B-15",
        description: "Every place in prose at a position where a name appears before the reader learns it, with the reason and suggested period-appropriate replacement. Offsets are UTF-8 bytes. Author only.",
        params: &[
            ParamSpec { name: "at", kind: ParamKind::String, required: true, help: "The prose's position (book.chapter.scene)." },
            ParamSpec { name: "text", kind: ParamKind::String, required: false, help: "The prose, saved or not. Without it, the saved scene at `at`." },
        ],
        writes: false,
        aliases: &[],
        run: h::prose_early_names,
    },
    ActionSpec {
        name: "early_name_fix",
        title: "Fix an early name",
        journey: "B-15",
        description: "Resolve an early name in a scene by replacing it with a period-appropriate alias or generic name (`mode: replace`) or moving its reveal position (`mode: reveal`). Author only.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "Scene id or position (book.chapter.scene)." },
            ParamSpec { name: "name", kind: ParamKind::String, required: true, help: "The early name to fix." },
            ParamSpec { name: "mode", kind: ParamKind::String, required: false, help: "replace (default) or reveal." },
            ParamSpec { name: "replacement", kind: ParamKind::String, required: false, help: "Replacement text for replace mode; defaults to active alias or generic name." },
            ParamSpec { name: "occurrence", kind: ParamKind::Integer, required: false, help: "1-based occurrence to replace; omit to replace all." },
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "Entity id or name (disambiguates namesakes)." },
            ParamSpec { name: "known_from", kind: ParamKind::String, required: false, help: "New known_from position for reveal mode; defaults to scene position." },
        ],
        writes: true,
        aliases: &[],
        run: h::early_name_fix,
    },
    ActionSpec {
        name: "canon_delete_fact",
        title: "Delete a fact",
        journey: "B-20",
        description: "Delete a fact by id and clear references to it from markers and plan nodes. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Fact id from canon_at." },
        ],
        writes: true,
        aliases: &[],
        run: p::canon_delete_fact,
    },
    ActionSpec {
        name: "canon_set_provenance",
        title: "Set a fact's provenance",
        journey: "B-20",
        description: "Set a fact's provenance back to author (or to imported with a source) and optionally update its confidence. Author only.",
        params: &[
            ParamSpec { name: "fact", kind: ParamKind::String, required: true, help: "Fact id from canon_at." },
            ParamSpec { name: "provenance", kind: ParamKind::String, required: false, help: "author (default) or imported." },
            ParamSpec { name: "source", kind: ParamKind::String, required: false, help: "Source label when provenance is imported." },
            ParamSpec { name: "confidence", kind: ParamKind::String, required: false, help: "Optional new confidence: asserted, proposed, or disputed." },
        ],
        writes: true,
        aliases: &[],
        run: p::canon_set_provenance,
    },
    ActionSpec {
        name: "marker_waiting_all",
        title: "Waiting markers across all scenes",
        journey: "B-31",
        description: "List every marker waiting to be reattached across all scenes, with scene title and position. Non-Author sessions receive an empty list.",
        params: &[],
        writes: false,
        aliases: &[],
        run: m::marker_waiting_all,
    },
    ActionSpec {
        name: "marker_edit",
        title: "Edit a marker",
        journey: "B-16",
        description: "Edit a marker's kind, note, visibility, thread link, or fact link. Empty string clears note, thread, or fact. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Marker id from marker_list." },
            ParamSpec { name: "kind", kind: ParamKind::String, required: false, help: "foreshadow, payoff, motif, wordplay, meaningful_name, load_bearing or note." },
            ParamSpec { name: "note", kind: ParamKind::String, required: false, help: "Updated note; empty string clears." },
            ParamSpec { name: "note_visibility", kind: ParamKind::String, required: false, help: "author, translator or reader." },
            ParamSpec { name: "thread", kind: ParamKind::String, required: false, help: "Thread id; empty string clears." },
            ParamSpec { name: "fact", kind: ParamKind::String, required: false, help: "Fact id; empty string clears." },
        ],
        writes: true,
        aliases: &[],
        run: m::marker_edit,
    },
    ActionSpec {
        name: "marker_delete",
        title: "Delete a marker",
        journey: "B-16",
        description: "Delete a marker by id. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Marker id from marker_list." },
        ],
        writes: true,
        aliases: &[],
        run: m::marker_delete,
    },
    ActionSpec {
        name: "note_edit",
        title: "Edit a notebook entry",
        journey: "B-18",
        description: "Edit the text of a notebook entry by id. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Note id from note_list." },
            ParamSpec { name: "body", kind: ParamKind::String, required: true, help: "Updated note text." },
        ],
        writes: true,
        aliases: &[],
        run: n::note_edit,
    },
    ActionSpec {
        name: "note_delete",
        title: "Delete a notebook entry",
        journey: "B-18",
        description: "Delete a notebook entry by id. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Note id from note_list." },
        ],
        writes: true,
        aliases: &[],
        run: n::note_delete,
    },
    ActionSpec {
        name: "plan_delete",
        title: "Delete a plan node",
        journey: "B-32",
        description: "Delete a plan node by id. Refuses if it has children unless cascade is true. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Plan node id from plan_list." },
            ParamSpec { name: "cascade", kind: ParamKind::Boolean, required: false, help: "Delete child nodes together with this node." },
        ],
        writes: true,
        aliases: &[],
        run: pl::plan_delete,
    },
    ActionSpec {
        name: "plan_reorder",
        title: "Reorder sibling plan nodes",
        journey: "B-32",
        description: "Set the order of sibling plan nodes sharing a parent (or top-level when parent is omitted). Author only.",
        params: &[
            ParamSpec { name: "ids", kind: ParamKind::String, required: true, help: "Comma-separated sibling plan node ids in desired order." },
            ParamSpec { name: "parent", kind: ParamKind::String, required: false, help: "Parent plan node id, or empty for top-level nodes." },
        ],
        writes: true,
        aliases: &[],
        run: pl::plan_reorder,
    },
    ActionSpec {
        name: "draft_list",
        title: "List recovered drafts",
        journey: "B-13",
        description: "List every unsaved draft waiting in the durable draft journal for this project, with scene title, position, byte counts, and timestamp. Author only.",
        params: &[],
        writes: false,
        aliases: &[],
        run: p::draft_list,
    },
    ActionSpec {
        name: "draft_discard",
        title: "Discard a recovered draft",
        journey: "B-13",
        description: "Explicitly discard a waiting journaled draft for any scene (by scene id or position). Author only.",
        params: &[
            ParamSpec { name: "scene", kind: ParamKind::String, required: true, help: "Scene id or position (book.chapter.scene)." },
        ],
        writes: true,
        aliases: &[],
        run: p::draft_discard,
    },
    ActionSpec {
        name: "studio_bundle_export",
        title: "Export studio bundle",
        journey: "B-50",
        description: "Export this writer's shared canon as a deterministic byron-studio-bundle-v1 file. Notebook notes, author-only marker notes, entity notes, citations and plan summaries stay local. Author only.",
        params: &[
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination .json bundle path (must not exist yet, unless it is identical)." },
            ParamSpec { name: "path", kind: ParamKind::String, required: false, help: "Alias for out." },
            ParamSpec { name: "writer_id", kind: ParamKind::String, required: false, help: "This writer's stable label, for example writer-a. Defaults to author." },
            ParamSpec { name: "writer", kind: ParamKind::String, required: false, help: "Alias for writer_id." },
        ],
        writes: true,
        aliases: &[],
        run: st::studio_bundle_export,
    },
    ActionSpec {
        name: "studio_bundle_inspect",
        title: "Inspect studio bundle",
        journey: "B-50",
        description: "Validate a studio bundle's format and SHA-256 checksum and report its writer and shared record counts. Refuses corrupt or tampered files. Author only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: false, help: "The studio bundle .json file." },
            ParamSpec { name: "bundle", kind: ParamKind::String, required: false, help: "Alias for path." },
            ParamSpec { name: "dry_run", kind: ParamKind::Boolean, required: false, help: "Validate and report without changing anything." },
        ],
        writes: false,
        aliases: &[],
        run: st::studio_bundle_inspect,
    },
    ActionSpec {
        name: "studio_bundle_import",
        title: "Merge studio bundle",
        journey: "B-50",
        description: "Merge a verified studio bundle into this writer's canon. Conflicts default to flag_review: keep local and surface the conflict in the Unified Queue. Idempotent: the same bundle twice writes nothing. Author only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: false, help: "The studio bundle .json file." },
            ParamSpec { name: "bundle", kind: ParamKind::String, required: false, help: "Alias for path." },
            ParamSpec { name: "conflict_policy", kind: ParamKind::String, required: false, help: "flag_review (default), keep_local, or take_incoming." },
            ParamSpec { name: "policy", kind: ParamKind::String, required: false, help: "Alias for conflict_policy." },
        ],
        writes: true,
        aliases: &[],
        run: st::studio_bundle_import,
    },
    ActionSpec {
        name: "story_lines",
        title: "Story Lines",
        journey: "B-33",
        description: "Every thread drawn across the chapters: where it is raised, where the story touches it (markers linked to it), where it is kept or dropped, the chapters it goes quiet in, and the scenes several threads share. A reader's session sees only what its scope can; the author's also sees what the plan intends and what the check calls overdue.",
        params: &[],
        writes: false,
        aliases: &[],
        run: sl::story_lines,
    },
    ActionSpec {
        name: "plan_context",
        title: "What the plan says about here",
        journey: "B-17",
        description: "The plan nodes whose span covers a position, innermost first, with their summaries and the threads and facts they carry (summaries and links for an Author session only).",
        params: &[
            ParamSpec { name: "at", kind: ParamKind::String, required: true, help: "The position, usually a scene's (book.chapter.scene)." },
        ],
        writes: false,
        aliases: &[],
        run: pl::plan_context,
    },
    ActionSpec {
        name: "card_import",
        title: "Import a character card",
        journey: "B-07",
        description: "Import a SillyTavern V2 or V3 character card (.json or .png with chara/ccv3 tEXt chunk) verbatim into a Character and voice phase. Any embedded character_book entries become Proposed facts with Imported provenance (never auto-asserted). Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .json or .png character card file." },
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "Attach the voice phase to an existing character (id or name) instead of creating a new one." },
            ParamSpec { name: "label", kind: ParamKind::String, required: false, help: "Voice phase label (defaults to \"Imported card\")." },
            ParamSpec { name: "from", kind: ParamKind::String, required: false, help: "Where the voice phase starts (book.chapter.scene; defaults to 1.1.1)." },
            ParamSpec { name: "until", kind: ParamKind::String, required: false, help: "Where the voice phase stops, exclusive (book.chapter.scene)." },
            ParamSpec { name: "source", kind: ParamKind::String, required: false, help: "Provenance source label for any imported lorebook entries." },
            ParamSpec { name: "import_lorebook", kind: ParamKind::Boolean, required: false, help: "Whether to import an embedded character_book as Proposed facts (default true)." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Stable key so retrying the same import maps to the same entity/phase ids." },
        ],
        writes: true,
        aliases: &["voice_phase_import_card"],
        run: ic::card_import,
    },
    ActionSpec {
        name: "card_export",
        title: "Export a character card",
        journey: "B-07",
        description: "Export a character's voice phase as a lossless SillyTavern V2 or V3 JSON or PNG card. Non-Author scopes gate unrevealed canonical names and strip system_prompt. Author sessions only.",
        params: &[
            ParamSpec { name: "phase", kind: ParamKind::String, required: false, help: "Voice phase id from voice_phase_list." },
            ParamSpec { name: "entity", kind: ParamKind::String, required: false, help: "Character id or name (used when the character has one phase)." },
            ParamSpec { name: "format", kind: ParamKind::String, required: false, help: "json (default) or png." },
            ParamSpec { name: "version", kind: ParamKind::String, required: false, help: "auto (default, preserves original spec), v2, or v3." },
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination file path; must not exist yet. Not needed for a dry run." },
            ParamSpec { name: "base_png", kind: ParamKind::String, required: false, help: "Optional existing PNG image to embed the card chunk into (when format is png)." },
            ParamSpec { name: "scope", kind: ParamKind::String, required: false, help: "author (default), reader, or translator." },
            ParamSpec { name: "upto", kind: ParamKind::String, required: false, help: "Position bound when scope is reader or translator (book.chapter.scene)." },
        ],
        writes: true,
        aliases: &[],
        run: ic::card_export,
    },
    ActionSpec {
        name: "lorebook_import",
        title: "Import a lorebook",
        journey: "B-07",
        description: "Import a SillyTavern/Agnai lorebook or world-info JSON (or PNG card character_book) into Proposed canon facts with Imported provenance and keyword triggers in the note. Never auto-asserted. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the lorebook .json (or .png card with character_book)." },
            ParamSpec { name: "subject", kind: ParamKind::String, required: false, help: "Attach imported facts to an existing entity (id or name); otherwise creates a Concept entity for the lorebook." },
            ParamSpec { name: "source", kind: ParamKind::String, required: false, help: "Provenance source label (defaults to file name)." },
            ParamSpec { name: "at", kind: ParamKind::String, required: false, help: "Start/reveal position for the proposed facts (defaults to 1.1.1)." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Stable key so retrying the same import maps to the same ids." },
        ],
        writes: true,
        aliases: &[],
        run: ic::lorebook_import,
    },
    ActionSpec {
        name: "plan_templates",
        title: "List story-method templates",
        journey: "B-08",
        description: "List the built-in optional story-method plan tree templates (Three-Act, Save the Cat, Hero's Journey, Kishōtenketsu, Seven-Point, Snowflake).",
        params: &[],
        writes: false,
        aliases: &[],
        run: ic::plan_templates,
    },
    ActionSpec {
        name: "plan_apply_template",
        title: "Apply a story-method template",
        journey: "B-08",
        description: "Seed a hierarchical plan tree with empty summaries from a built-in story-method template. Optional, never enforced, dry-run previewable, and idempotent. Author sessions only.",
        params: &[
            ParamSpec { name: "template", kind: ParamKind::String, required: true, help: "Template id: three_act, save_the_cat, heros_journey, kishotenketsu, seven_point, or snowflake." },
            ParamSpec { name: "book", kind: ParamKind::Integer, required: false, help: "Book number from 1 (default 1)." },
            ParamSpec { name: "start_chapter", kind: ParamKind::Integer, required: false, help: "First chapter covered by the template from 1 (default 1)." },
            ParamSpec { name: "chapters", kind: ParamKind::Integer, required: false, help: "Number of chapters the template spans." },
            ParamSpec { name: "parent", kind: ParamKind::String, required: false, help: "Optional parent plan node id to nest the template under." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Stable key so retrying the same call maps to the same plan nodes." },
        ],
        writes: true,
        aliases: &[],
        run: ic::plan_apply_template,
    },
    ActionSpec {
        name: "scrivener_import",
        title: "Import a Scrivener .scriv project",
        journey: "B-05",
        description: "Import a Scrivener 2 or 3 .scriv bundle (binder .scrivx XML + RTF/TXT scenes) into positioned chapters, scenes, plan synopses, and notebook notes. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .scriv project directory." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::scrivener_import,
    },
    ActionSpec {
        name: "docx_import",
        title: "Import a DOCX manuscript",
        journey: "B-06",
        description: "Import a .docx Word manuscript (heading-styled chapters/scenes or Byron published DOCX) into positioned scenes. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .docx file." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::docx_import,
    },
    ActionSpec {
        name: "fountain_import",
        title: "Import a Fountain screenplay",
        journey: "B-06",
        description: "Import a Fountain screenplay (.fountain) into positioned scenes and plan synopses. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .fountain file." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::fountain_import,
    },
    ActionSpec {
        name: "fountain_export",
        title: "Export a Fountain screenplay",
        journey: "B-06",
        description: "Export the manuscript as a Fountain screenplay (.fountain) to a fresh file. Author sessions only.",
        params: &[
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination .fountain file path; must not exist yet. Not needed for a dry run." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "Title page title (defaults to the project title)." },
        ],
        writes: true,
        aliases: &[],
        run: ic::fountain_export,
    },
    ActionSpec {
        name: "ywriter_import",
        title: "Import a yWriter .yw7 project",
        journey: "B-06",
        description: "Import a yWriter 7 (.yw7) XML project into chapters, scenes, plan notes, entities, and Proposed facts. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .yw7 file." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::ywriter_import,
    },
    ActionSpec {
        name: "ywriter_export",
        title: "Export a yWriter .yw7 project",
        journey: "B-06",
        description: "Export the project as a yWriter 7 (.yw7) XML file. Author sessions only.",
        params: &[
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination .yw7 file path; must not exist yet. Not needed for a dry run." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "Project title in the XML header (defaults to the project title)." },
        ],
        writes: true,
        aliases: &[],
        run: ic::ywriter_export,
    },
    ActionSpec {
        name: "plottr_import",
        title: "Import a Plottr .pltr project",
        journey: "B-06",
        description: "Import a Plottr (.pltr) JSON project mapping timeline beats, plotlines, outline cards, characters, and places into PlanNodes, Threads, Scenes, and Proposed facts. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the .pltr JSON file." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::plottr_import,
    },
    ActionSpec {
        name: "plottr_export",
        title: "Export a Plottr .pltr project",
        journey: "B-06",
        description: "Export the project's plan tree, threads, scenes, and entities as a Plottr (.pltr) JSON file. Author sessions only.",
        params: &[
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination .pltr file path; must not exist yet. Not needed for a dry run." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "Series title in the Plottr JSON (defaults to the project title)." },
        ],
        writes: true,
        aliases: &[],
        run: ic::plottr_export,
    },
    ActionSpec {
        name: "manuskript_import",
        title: "Import a Manuskript project folder",
        journey: "B-06",
        description: "Import a Manuskript plain-file project folder (outline/, characters/, world/, plots/) into chapters, scenes, entities, threads, and Proposed facts. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the Manuskript project directory." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Optional retry key." },
        ],
        writes: true,
        aliases: &[],
        run: ic::manuskript_import,
    },
    ActionSpec {
        name: "obsidian_export",
        title: "Export an Obsidian vault",
        journey: "B-06",
        description: "Export a browsable Obsidian vault (.md notes with YAML frontmatter and [[wikilinks]]). Strictly respects scope: author gets full canon/scenes/plan/threads/notebook; reader/translator at a bound gets zero future facts, zero unrevealed names, and zero private notes. Author sessions only.",
        params: &[
            ParamSpec { name: "out", kind: ParamKind::String, required: false, help: "Destination vault folder; must not exist yet. Not needed for a dry run." },
            ParamSpec { name: "scope", kind: ParamKind::String, required: false, help: "author (default), reader, or translator." },
            ParamSpec { name: "through_chapter", kind: ParamKind::Integer, required: false, help: "Last chapter visible when scope is reader or translator." },
            ParamSpec { name: "upto", kind: ParamKind::String, required: false, help: "Exact position bound (book.chapter.scene) when scope is reader or translator." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "Vault index title (defaults to the project title)." },
        ],
        writes: true,
        aliases: &[],
        run: ic::obsidian_export,
    },
    ActionSpec {
        name: "obsidian_import",
        title: "Import an Obsidian vault",
        journey: "B-06",
        description: "Import an Obsidian vault folder (.md notes with YAML frontmatter, [[wikilinks]], aliases, and #tags) into scenes, entities, aliases, Proposed facts (never auto-asserted), threads, plan nodes, and notebook notes. Author sessions only.",
        params: &[
            ParamSpec { name: "path", kind: ParamKind::String, required: true, help: "Path to the Obsidian vault directory." },
            ParamSpec { name: "source", kind: ParamKind::String, required: false, help: "Provenance source label (defaults to folder name)." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Stable key so retrying the same import maps to the same ids." },
        ],
        writes: true,
        aliases: &[],
        run: ic::obsidian_import,
    },
    ActionSpec {
        name: "series_overview",
        title: "Series overview",
        journey: "B-09",
        description: "Dashboard summary of the open series: writing position, word counts, queue counts, overdue threads, waiting markers, pending returns, stale flags, and last checkpoint. Strictly scoped.",
        params: &[],
        writes: false,
        aliases: &[],
        run: wf::series_overview,
    },
    ActionSpec {
        name: "chapter_new",
        title: "Start a new chapter",
        journey: "B-11",
        description: "Create the next chapter's planned leaf node and first scene atomically in one action. Author only.",
        params: &[
            ParamSpec { name: "book", kind: ParamKind::Integer, required: false, help: "Book number, from 1 (default 1)." },
            ParamSpec { name: "chapter", kind: ParamKind::Integer, required: false, help: "Explicit chapter number; defaults to next free chapter." },
            ParamSpec { name: "title", kind: ParamKind::String, required: false, help: "Chapter label on the plan tree." },
            ParamSpec { name: "scene_title", kind: ParamKind::String, required: false, help: "Title of the first scene." },
            ParamSpec { name: "summary", kind: ParamKind::String, required: false, help: "Optional author plan summary." },
            ParamSpec { name: "parent", kind: ParamKind::String, required: false, help: "Optional parent plan node id." },
            ParamSpec { name: "request_key", kind: ParamKind::String, required: false, help: "Idempotency key for safe retries." },
        ],
        writes: true,
        aliases: &[],
        run: wf::chapter_new,
    },
    ActionSpec {
        name: "chapter_finish",
        title: "Finish a chapter",
        journey: "B-19",
        description: "Run chapter-scoped continuity checks, surface waiting markers and extraction readiness, and produce a checkpoint prompt summary. Author only.",
        params: &[
            ParamSpec { name: "chapter", kind: ParamKind::Integer, required: true, help: "Chapter number to finish." },
            ParamSpec { name: "book", kind: ParamKind::Integer, required: false, help: "Book number (default 1)." },
            ParamSpec { name: "include_extract_preview", kind: ParamKind::Boolean, required: false, help: "Include dry-run extraction previews per scene when a model is bound." },
        ],
        writes: false,
        aliases: &[],
        run: wf::chapter_finish,
    },
    ActionSpec {
        name: "queue_list",
        title: "Unified triage queue",
        journey: "B-36",
        description: "Unified view over proposed extractions, continuity findings, waiting markers, translator return notes, and stale-fact review flags. Non-Author sessions receive an empty list.",
        params: &[
            ParamSpec { name: "kind", kind: ParamKind::String, required: false, help: "Filter by kind: all (default), extraction, continuity, marker_reanchor, translator_return, or stale_review." },
        ],
        writes: false,
        aliases: &[],
        run: wf::queue_list,
    },
    ActionSpec {
        name: "queue_act",
        title: "Act on a triage queue item",
        journey: "B-36",
        description: "Resolve, accept, assert, reject, dismiss, or apply a safe fix to one item from queue_list. Author only.",
        params: &[
            ParamSpec { name: "kind", kind: ParamKind::String, required: true, help: "Item kind from queue_list." },
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Item id from queue_list." },
            ParamSpec { name: "action", kind: ParamKind::String, required: true, help: "Action to take: assert, reject, resolve, dismiss, or apply_fix." },
        ],
        writes: true,
        aliases: &[],
        run: wf::queue_act,
    },
    ActionSpec {
        name: "backfill_plan",
        title: "Plan canon backfill from import",
        journey: "B-25",
        description: "Plan a budgeted chapter-by-chapter canon backfill walk starting from chapter 1, reporting token estimates, progress, and batches. Author only.",
        params: &[
            ParamSpec { name: "budget_tokens", kind: ParamKind::Integer, required: false, help: "Token budget per batch (default 4000)." },
        ],
        writes: false,
        aliases: &[],
        run: wf::backfill_plan,
    },
    ActionSpec {
        name: "backfill_step",
        title: "Run next canon backfill step",
        journey: "B-25",
        description: "Process the next chapter(s) in a canon backfill walk, surfacing unlinked alias candidates and optional dry-run extraction previews, and advancing progress. Author only.",
        params: &[
            ParamSpec { name: "book", kind: ParamKind::Integer, required: false, help: "Book number (default 1)." },
            ParamSpec { name: "start_chapter", kind: ParamKind::Integer, required: false, help: "Start from this chapter instead of the next uncompleted chapter." },
            ParamSpec { name: "max_chapters", kind: ParamKind::Integer, required: false, help: "How many chapters to process in this step (default 1)." },
            ParamSpec { name: "use_model", kind: ParamKind::Boolean, required: false, help: "Also build dry-run extraction previews per scene." },
        ],
        writes: true,
        aliases: &[],
        run: wf::backfill_step,
    },
    ActionSpec {
        name: "plan_expand",
        title: "Expand a plan node into child beats",
        journey: "B-32",
        description: "Split a plan node's span into nested, non-overlapping child plan nodes. Preview with dry_run first; never mutates without explicit acceptance. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Parent plan node id from plan_list." },
            ParamSpec { name: "parts", kind: ParamKind::Integer, required: false, help: "Number of child beats to create (default 3, 2..=12)." },
            ParamSpec { name: "labels", kind: ParamKind::String, required: false, help: "Optional comma-separated labels for the child nodes." },
        ],
        writes: true,
        aliases: &[],
        run: wf::plan_expand,
    },
    ActionSpec {
        name: "plan_collapse",
        title: "Collapse child plan nodes into parent",
        journey: "B-32",
        description: "Fold a plan node's direct children (summaries, threads, facts) into the parent and remove the collapsed children atomically. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Parent plan node id from plan_list." },
        ],
        writes: true,
        aliases: &[],
        run: wf::plan_collapse,
    },
    ActionSpec {
        name: "plan_synopsise",
        title: "Generate a reader-safe synopsis for a plan node",
        journey: "B-32",
        description: "Build a reveal-gated, reader-safe synopsis for a plan node so unrevealed names are genericised before saving. Author only.",
        params: &[
            ParamSpec { name: "id", kind: ParamKind::String, required: true, help: "Plan node id from plan_list." },
            ParamSpec { name: "text", kind: ParamKind::String, required: false, help: "Optional draft text to reveal-gate; defaults to the node's summary." },
            ParamSpec { name: "as_of", kind: ParamKind::String, required: false, help: "Position to gate reveals against; defaults to the node's span start." },
        ],
        writes: true,
        aliases: &[],
        run: wf::plan_synopsise,
    },
];

/// Every action, in the order they are listed to people and agents.
pub fn registry() -> &'static [ActionSpec] {
    REGISTRY
}

/// An action by its name, or by an older command-line name it still answers
/// to.
pub fn find(name: &str) -> Option<&'static ActionSpec> {
    REGISTRY
        .iter()
        .find(|a| a.name == name || a.aliases.contains(&name))
}

/// Run an action that only reads folders it is given (kit_diff), with no
/// project or session at all.
pub fn call_folders(name: &str, args: &Value) -> ActionResult {
    let action = find(name).filter(|a| a.name == "kit_diff").ok_or_else(|| {
        ActionError::new(
            format!("`{name}` needs a project."),
            "Pass the project folder with --project.",
        )
    })?;
    let empty = Map::new();
    let (args, _) = check_arguments(action, args, &empty)?;
    p::kit_diff_folders(args)
}

/// Actions that can run before any project exists.
pub fn needs_no_project(name: &str) -> bool {
    find(name).is_some_and(|a| a.name == "project_create")
}

/// Run an action that needs no project (see [`needs_no_project`]).
pub fn call_without_project(name: &str, args: &Value) -> ActionResult {
    let action = find(name)
        .filter(|a| a.name == "project_create")
        .ok_or_else(|| {
            ActionError::new(
                format!("`{name}` needs a project."),
                "Pass the project folder, or create one first with project_create.",
            )
        })?;
    let empty = Map::new();
    let (args, dry_run) = check_arguments(action, args, &empty)?;
    p::create_project(args, dry_run)
}

/// The JSON Schema of an action's arguments. Write actions also take
/// `dry_run`.
pub fn input_schema(action: &ActionSpec) -> Value {
    let mut properties = Map::new();
    for p in action.params {
        if p.name == "dry_run" && action.previews() {
            continue;
        }
        properties.insert(
            p.name.to_string(),
            json!({
                "type": match p.kind {
                    ParamKind::String => "string",
                    ParamKind::Integer => "integer",
                    ParamKind::Boolean => "boolean",
                },
                "description": p.help,
            }),
        );
    }
    if action.previews() {
        properties.insert(
            "dry_run".to_string(),
            json!({
                "type": "boolean",
                "description": if action.writes {
                    "Report what would change and change nothing."
                } else if action.params.iter().any(|p| p.name == "dry_run") {
                    "Report the result and change nothing."
                } else {
                    "Show exactly what would be sent, and to whom, and send nothing."
                },
            }),
        );
    }
    let required: Vec<&str> = action
        .params
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name)
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// Run an action by name. Arguments are checked against the action's
/// parameter list first: an unknown argument or a wrong type is refused
/// before anything runs.
pub fn call(session: &AgentSession, name: &str, args: &Value) -> ActionResult {
    let action = find(name).ok_or_else(|| {
        let names: Vec<&str> = REGISTRY.iter().map(|a| a.name).collect();
        ActionError::new(
            format!("There is no action `{name}`."),
            format!("Use one of: {}.", names.join(", ")),
        )
    })?;
    let empty = Map::new();
    let (args, dry_run) = check_arguments(action, args, &empty)?;
    (action.run)(session, args, dry_run)
}

/// Check arguments against an action's parameter list: an unknown argument
/// or a wrong type is refused before anything runs. Returns the argument
/// map and whether this is a dry run.
fn check_arguments<'a>(
    action: &ActionSpec,
    args: &'a Value,
    empty: &'a Map<String, Value>,
) -> Result<(&'a Map<String, Value>, bool), ActionError> {
    let name = action.name;
    let args = match args {
        Value::Null => empty,
        Value::Object(map) => map,
        _ => {
            return Err(ActionError::new(
                "Arguments must be a JSON object.",
                format!("Call {name} with an object of named arguments, for example {{}}."),
            ))
        }
    };
    let mut dry_run = false;
    for (key, value) in args {
        if key == "dry_run" && action.previews() {
            dry_run = value.as_bool().ok_or_else(|| {
                ActionError::new(
                    "`dry_run` must be true or false.",
                    "Call again with `dry_run` set to true or false.",
                )
            })?;
            continue;
        }
        let Some(param) = action.params.iter().find(|p| p.name == key) else {
            let known: Vec<&str> = action.params.iter().map(|p| p.name).collect();
            return Err(ActionError::new(
                format!("`{name}` has no argument `{key}`."),
                if known.is_empty() {
                    format!("Call {name} with no arguments.")
                } else {
                    format!("Its arguments are: {}.", known.join(", "))
                },
            ));
        };
        let ok = match param.kind {
            ParamKind::String => value.is_string(),
            ParamKind::Integer => value.is_u64(),
            ParamKind::Boolean => value.is_boolean(),
        };
        if !ok {
            return Err(ActionError::new(
                format!("`{key}` has the wrong type."),
                format!("{}: {}", key, param.help),
            ));
        }
    }
    Ok((args, dry_run))
}

/// The session's bound as text, for a caller that wants to show it.
pub fn bound_text(session: &AgentSession) -> Option<String> {
    session.bound().map(|p| p.to_string())
}

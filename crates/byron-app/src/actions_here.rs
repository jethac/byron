//! What the Desk shows beside the text: the canon true and known where the
//! author is writing (B-14), unlinked alias candidates with Link/Ignore offers,
//! and the names used there before the reader learns them (B-15) with a fix
//! action. Registered in [`crate::actions`]. All of these read or modify the
//! author's canon, so they need an Author session.

use std::collections::BTreeSet;

use byron_core::checker::{early_names, name_spans};
use byron_core::Scope;
use byron_studio::{FactObject, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

const IGNORED_ALIASES_META: &str = "ignored_aliases";

fn at(args: &Map<String, Value>) -> Result<Position, ActionError> {
    let value = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required.",
            "Call again with `at`, the scene's position, for example 1.3.1.",
        )
    })?;
    Position::parse(value).map_err(|e| {
        ActionError::new(
            format!("`at` is not a position: {e}"),
            "Give `at` as book.chapter.scene, for example 1.3.1.",
        )
    })
}

/// The prose to look at: `text` when given (a draft not saved yet), else
/// the saved text of the scene at `at`.
fn prose(
    session: &AgentSession,
    args: &Map<String, Value>,
    at: Position,
) -> Result<String, ActionError> {
    if let Some(text) = args.get("text").and_then(Value::as_str) {
        return Ok(text.to_string());
    }
    let snapshot = session.project.snapshot().map_err(store_error)?;
    Ok(snapshot
        .scenes
        .iter()
        .find(|s| s.position == at)
        .map(|s| s.text.clone())
        .unwrap_or_default())
}

fn load_ignored_aliases(session: &AgentSession) -> Result<BTreeSet<String>, ActionError> {
    let raw = session
        .project
        .store()
        .get_meta(IGNORED_ALIASES_META)
        .map_err(store_error)?;
    let list: Vec<String> = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(list.into_iter().collect())
}

fn save_ignored_aliases(session: &AgentSession, set: &BTreeSet<String>) -> Result<(), ActionError> {
    let list: Vec<&String> = set.iter().collect();
    let encoded = serde_json::to_string(&list).map_err(store_error)?;
    session
        .project
        .store()
        .set_meta(IGNORED_ALIASES_META, &encoded)
        .map_err(store_error)
}

/// Find the paragraph byte range `[start, end]` containing `caret`.
fn paragraph_bounds(text: &str, caret: usize) -> (usize, usize) {
    let caret = caret.min(text.len());
    // Ensure caret lands on a valid UTF-8 char boundary.
    let mut c = caret;
    while c > 0 && !text.is_char_boundary(c) {
        c -= 1;
    }
    let start = text[..c].rfind("\n\n").map(|i| i + 2).unwrap_or(0);
    let end = text[c..].find("\n\n").map(|i| c + i).unwrap_or(text.len());
    (start, end)
}

/// Detect capitalized mid-sentence tokens or multi-word phrases (e.g.
/// "Captain Kestrel", "Silver Harbor") that are not yet linked to any entity
/// or alias and not in the ignored list.
fn detect_alias_candidates(
    text: &str,
    known_names: &BTreeSet<String>,
    ignored: &BTreeSet<String>,
) -> Vec<(String, usize, usize)> {
    // Common sentence-initial pronouns / determiners / conjunctions that are
    // capitalized only because they open a sentence or stand alone ("I").
    const STOP: &[&str] = &[
        "A", "An", "And", "Are", "As", "At", "Be", "Been", "Before", "Behind", "Below", "Beneath",
        "Beside", "Between", "Beyond", "Both", "But", "By", "Can", "Could", "Did", "Do", "Does",
        "Down", "During", "Each", "Even", "Every", "Few", "For", "From", "Had", "Has", "Have",
        "He", "Her", "Here", "Hers", "Him", "His", "How", "I", "If", "In", "Into", "Is", "It",
        "Its", "Just", "May", "Maybe", "Me", "Might", "More", "Most", "Must", "My", "Neither",
        "Never", "No", "Nor", "Not", "Now", "Of", "Off", "On", "Once", "One", "Only", "Or",
        "Other", "Our", "Out", "Over", "Perhaps", "Shall", "She", "Should", "Since", "So", "Some",
        "Still", "Such", "Than", "That", "The", "Their", "Them", "Then", "There", "These", "They",
        "This", "Those", "Though", "Through", "To", "Too", "Under", "Until", "Up", "Upon", "Us",
        "Very", "Was", "We", "Well", "Were", "What", "When", "Where", "Which", "While", "Who",
        "Whom", "Whose", "Why", "Will", "With", "Within", "Without", "Would", "Yes", "Yet", "You",
        "Your",
    ];
    let bytes = text.as_bytes();
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // Tokenize into words with byte spans, noting whether each word opens a
    // sentence (start of text or preceded by `.`, `!`, `?`, `\n`, `"`, `“`).
    struct Word {
        start: usize,
        end: usize,
        sentence_start: bool,
        capitalized: bool,
    }
    let mut words: Vec<Word> = Vec::new();
    let mut i = 0;
    let mut sentence_start = true;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch.is_alphabetic() {
            let start = i;
            i += ch.len_utf8();
            while i < text.len() {
                let c = text[i..].chars().next().unwrap();
                if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' || c == '-' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let slice = &text[start..i];
            let first = slice.chars().next().unwrap();
            let capitalized = first.is_uppercase()
                && slice.chars().count() >= 2
                && slice.chars().skip(1).any(|c| c.is_lowercase());
            words.push(Word {
                start,
                end: i,
                sentence_start,
                capitalized,
            });
            sentence_start = false;
        } else {
            if matches!(ch, '.' | '!' | '?' | '\n' | '\r' | '"' | '\u{201c}') {
                sentence_start = true;
            }
            i += ch.len_utf8();
        }
    }

    let mut idx = 0;
    while idx < words.len() {
        if !words[idx].capitalized {
            idx += 1;
            continue;
        }
        // Group consecutive capitalized words separated only by single spaces.
        let group_start = idx;
        let mut group_end = idx;
        while group_end + 1 < words.len() && words[group_end + 1].capitalized {
            let gap = &text[words[group_end].end..words[group_end + 1].start];
            if gap == " " {
                group_end += 1;
            } else {
                break;
            }
        }
        let span_start = words[group_start].start;
        let span_end = words[group_end].end;
        let phrase = &text[span_start..span_end];
        let single_sentence_initial = group_start == group_end && words[group_start].sentence_start;
        let is_stop = group_start == group_end && STOP.contains(&phrase);
        // Check if this span is already covered by a known entity/alias name.
        let already_known = known_names.contains(phrase)
            || known_names.iter().any(|k| {
                !k.is_empty()
                    && name_spans(text, k)
                        .iter()
                        .any(|&(s, e)| s <= span_start && e >= span_end)
            });
        if !already_known
            && !ignored.contains(phrase)
            && !is_stop
            && (!single_sentence_initial || (span_start > 0 && bytes[span_start - 1] == b' '))
            && seen.insert(phrase.to_string())
        {
            out.push((phrase.to_string(), span_start, span_end));
        }
        idx = group_end + 1;
    }
    out
}

/// Best replacement name for an entity at `at`: the latest currently active
/// alias known at `at`, else the entity's generic name.
fn replacement_for(
    store: &byron_core::Store,
    entity: &byron_studio::EntityId,
    at: Position,
    aliases: &[byron_studio::Alias],
) -> Option<String> {
    let mut current: Vec<&byron_studio::Alias> = aliases
        .iter()
        .filter(|a| {
            a.entity == *entity
                && a.known_from <= at
                && a.known_until.is_none_or(|until| at < until)
        })
        .collect();
    current.sort_by_key(|a| std::cmp::Reverse(a.known_from));
    if let Some(best) = current.first() {
        return Some(best.name.clone());
    }
    store.generic_for(entity).ok().flatten()
}

pub(crate) fn canon_here(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Canon at the cursor")?;
    let at = at(args)?;
    let text = prose(session, args, at)?;
    let caret = args
        .get("caret")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    let store = session.project.store();
    let reader = Scope::Reader { upto: at };
    let entities = store.entities(&Scope::Author, None).map_err(store_error)?;
    let aliases = store.aliases(&Scope::Author, None).map_err(store_error)?;
    let known = store.names_known_at(&reader).map_err(store_error)?;
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let ignored = load_ignored_aliases(session)?;

    let name_of = |id: &byron_studio::EntityId| {
        known
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, n)| n.clone())
            .or_else(|| {
                entities
                    .iter()
                    .find(|e| &e.id == id)
                    .map(|e| e.canonical.clone())
            })
            .unwrap_or_else(|| id.as_str().to_string())
    };
    let statement = |f: &byron_studio::Fact| {
        let value = match &f.object {
            FactObject::Literal(t) => t.clone(),
            FactObject::Entity(e) => name_of(e),
        };
        format!("{} {value}", f.predicate)
    };

    let para_range = caret.map(|c| paragraph_bounds(&text, c));
    let mut focused_entity: Option<String> = None;
    let mut best_distance: usize = usize::MAX;
    let mut rows: Vec<(bool, usize, Value)> = Vec::new();
    let mut all_known_names: BTreeSet<String> = BTreeSet::new();

    for entity in &entities {
        all_known_names.insert(entity.canonical.clone());
        let names: Vec<&str> = std::iter::once(entity.canonical.as_str())
            .chain(
                aliases
                    .iter()
                    .filter(|a| a.entity == entity.id)
                    .map(|a| a.name.as_str()),
            )
            .collect();
        for a in aliases.iter().filter(|a| a.entity == entity.id) {
            all_known_names.insert(a.name.clone());
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for n in &names {
            spans.extend(name_spans(&text, n));
        }
        if spans.is_empty() {
            continue;
        }
        spans.sort_unstable();
        spans.dedup();

        let (at_caret, dist) = match caret {
            Some(c) => {
                let direct = spans.iter().any(|&(s, e)| c >= s && c <= e);
                let min_dist = spans
                    .iter()
                    .map(|&(s, e)| if c < s { s - c } else { c.saturating_sub(e) })
                    .min()
                    .unwrap_or(usize::MAX);
                let in_para = para_range
                    .is_some_and(|(ps, pe)| spans.iter().any(|&(s, e)| s >= ps && e <= pe));
                if (direct || (in_para && min_dist < best_distance))
                    && (direct || focused_entity.is_none() || min_dist < best_distance)
                {
                    best_distance = if direct { 0 } else { min_dist };
                    focused_entity = Some(entity.id.as_str().to_string());
                }
                (direct, min_dist)
            }
            None => (false, usize::MAX),
        };

        let met = known.iter().any(|(id, _)| id == &entity.id);
        let mut current: Vec<&byron_studio::Alias> = aliases
            .iter()
            .filter(|a| {
                a.entity == entity.id
                    && a.known_from <= at
                    && a.known_until.is_none_or(|until| at < until)
            })
            .collect();
        current.sort_by_key(|a| std::cmp::Reverse(a.known_from));
        let known_as: Vec<String> = current.iter().map(|a| a.name.clone()).collect();
        let past: Vec<String> = aliases
            .iter()
            .filter(|a| a.entity == entity.id && a.known_until.is_some_and(|until| until <= at))
            .map(|a| a.name.clone())
            .collect();
        let true_here: Vec<String> = store
            .facts_true_at(&reader, &entity.id, &at)
            .map_err(store_error)?
            .iter()
            .map(statement)
            .collect();
        let later: Vec<Value> = snapshot
            .facts
            .iter()
            .filter(|f| f.subject == entity.id && f.revealed_at > at)
            .map(|f| json!({ "statement": statement(f), "revealed_at": f.revealed_at.to_string() }))
            .collect();
        let voice = store
            .phases(&Scope::Author, Some(&entity.id))
            .map_err(store_error)?
            .into_iter()
            .find(|p| p.from <= at && p.until.is_none_or(|until| at < until))
            .map(|p| p.label);
        rows.push((
            at_caret,
            dist,
            json!({
                "id": entity.id.as_str(),
                "name": entity.canonical,
                "kind": byron_core::scope::kind_str(entity.kind),
                "met": met,
                "at_caret": at_caret,
                "known_as": known_as,
                "no_longer_known_as": past,
                "true_here": true_here,
                "voice": voice,
                "later": later,
            }),
        ));
    }

    if caret.is_some() {
        rows.sort_by_key(|(at_caret, dist, _)| (!*at_caret, *dist));
    }
    let entity_rows: Vec<Value> = rows.into_iter().map(|(_, _, v)| v).collect();

    // Unlinked alias candidates in the prose (or near the caret) for B-14 Link/Ignore offers.
    let suggested_entities: Vec<Value> = entities
        .iter()
        .map(|e| {
            json!({
                "id": e.id.as_str(),
                "name": e.canonical,
                "kind": byron_core::scope::kind_str(e.kind),
            })
        })
        .collect();
    let alias_candidates: Vec<Value> = detect_alias_candidates(&text, &all_known_names, &ignored)
        .into_iter()
        .map(|(phrase, byte_start, byte_end)| {
            let at_caret = caret.is_some_and(|c| c >= byte_start && c <= byte_end);
            json!({
                "text": phrase,
                "byte_start": byte_start,
                "byte_end": byte_end,
                "at_caret": at_caret,
                "suggested_entities": suggested_entities,
            })
        })
        .collect();

    Ok(json!({
        "at": at.to_string(),
        "caret": caret,
        "focused_entity": focused_entity,
        "entities": entity_rows,
        "alias_candidates": alias_candidates,
    }))
}

pub(crate) fn alias_link(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Linking an alias")?;
    let mut record_args = Map::new();
    for key in ["entity", "name", "known_from", "known_until", "register"] {
        if let Some(v) = args.get(key) {
            record_args.insert(key.to_string(), v.clone());
        }
    }
    let mut out = crate::actions_project::canon_record_alias(session, &record_args, dry_run)?;
    if !dry_run {
        if let Some(name) = text(args, "name") {
            let mut ignored = load_ignored_aliases(session)?;
            if ignored.remove(name) {
                save_ignored_aliases(session, &ignored)?;
            }
        }
    }
    out["linked"] = json!(true);
    Ok(out)
}

pub(crate) fn alias_ignore(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Ignoring an alias candidate")?;
    let name = text(args, "name").ok_or_else(|| {
        ActionError::new(
            "`name` is required.",
            "Call again with `name`: the unlinked phrase to ignore.",
        )
    })?;
    let unignore = args.get("unignore").and_then(Value::as_bool) == Some(true);
    let mut ignored = load_ignored_aliases(session)?;
    let changed = if unignore {
        ignored.remove(name)
    } else {
        ignored.insert(name.to_string())
    };
    if changed && !dry_run {
        save_ignored_aliases(session, &ignored)?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "name": name,
        "ignored": !unignore,
    }))
}

pub(crate) fn prose_early_names(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Checking names in a draft")?;
    let at = at(args)?;
    let text = prose(session, args, at)?;
    let store = session.project.store();
    let entities = store.entities(&Scope::Author, None).map_err(store_error)?;
    let aliases = store.aliases(&Scope::Author, None).map_err(store_error)?;
    let found: Vec<Value> = early_names(&text, &at, &aliases, &entities)
        .iter()
        .map(|n| {
            let reason = match n.known_from {
                Some(from) => format!(
                    "The reader does not learn \u{201c}{}\u{201d} until {from}.",
                    n.name
                ),
                None => format!(
                    "\u{201c}{}\u{201d} is your name for them; no name the reader knows at {at} covers it.",
                    n.name
                ),
            };
            let suggested_replacement = replacement_for(store, &n.entity, at, &aliases);
            json!({
                "byte_start": n.start,
                "byte_end": n.end,
                "name": n.name,
                "entity": n.entity.as_str(),
                "known_from": n.known_from.map(|p| p.to_string()),
                "reason": reason,
                "suggested_replacement": suggested_replacement,
            })
        })
        .collect();
    Ok(json!({ "at": at.to_string(), "count": found.len(), "names": found }))
}

/// Fix an early name in a scene (B-15): either replace the early mention(s) in
/// the scene with a period-appropriate alias/generic name (`mode = "replace"`),
/// or adjust the alias's reveal position (`mode = "reveal"`).
pub(crate) fn early_name_fix(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Fixing an early name")?;
    let which = text(args, "scene").ok_or_else(|| {
        ActionError::new(
            "`scene` is required.",
            "Call again with `scene`: the scene id or its position such as 1.2.1.",
        )
    })?;
    let name = text(args, "name").ok_or_else(|| {
        ActionError::new(
            "`name` is required.",
            "Give the early name reported by prose_early_names.",
        )
    })?;
    let mode = text(args, "mode").unwrap_or("replace");
    let snapshot = session.project.snapshot().map_err(store_error)?;
    let scene = snapshot
        .scenes
        .iter()
        .find(|s| s.id == which || s.position.to_string() == which)
        .ok_or_else(|| {
            ActionError::new(
                format!("There is no scene `{which}`."),
                "Call prose_read to see the scenes and pass an id or position.",
            )
        })?;
    let store = session.project.store();
    let entities = store.entities(&Scope::Author, None).map_err(store_error)?;
    let aliases = store.aliases(&Scope::Author, None).map_err(store_error)?;
    let early = early_names(&scene.text, &scene.position, &aliases, &entities);

    // Resolve the target entity: explicit `entity`, else from the early-name hit.
    let target_entity = match text(args, "entity") {
        Some(wanted) => Some(crate::actions_checks::resolve_entity(
            session,
            &Scope::Author,
            wanted,
        )?),
        None => early
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.entity.clone())
            .or_else(|| {
                aliases
                    .iter()
                    .find(|a| a.name == name)
                    .map(|a| a.entity.clone())
                    .or_else(|| {
                        entities
                            .iter()
                            .find(|e| e.canonical == name)
                            .map(|e| e.id.clone())
                    })
            }),
    };

    match mode {
        "replace" => {
            let spans = name_spans(&scene.text, name);
            if spans.is_empty() {
                return Ok(json!({
                    "dry_run": dry_run,
                    "changed": false,
                    "mode": "replace",
                    "scene": scene.id,
                    "name": name,
                    "replacements": 0,
                }));
            }
            let replacement = match text(args, "replacement") {
                Some(r) => r.to_string(),
                None => target_entity
                    .as_ref()
                    .and_then(|eid| replacement_for(store, eid, scene.position, &aliases))
                    .ok_or_else(|| {
                        ActionError::new(
                            format!(
                                "No period-appropriate alias or generic name is recorded for `{name}` at {}.",
                                scene.position
                            ),
                            "Pass `replacement` explicitly, record an earlier alias with canon_record_alias, or use `mode: \"reveal\"`.",
                        )
                    })?,
            };
            if replacement == name {
                return Ok(json!({
                    "dry_run": dry_run,
                    "changed": false,
                    "mode": "replace",
                    "scene": scene.id,
                    "name": name,
                    "replacement": replacement,
                    "replacements": 0,
                }));
            }
            let pick = args.get("occurrence").and_then(Value::as_u64);
            let selected: Vec<(usize, usize)> = match pick {
                None => spans,
                Some(k) if k >= 1 && (k as usize) <= spans.len() => vec![spans[k as usize - 1]],
                Some(k) => {
                    return Err(ActionError::new(
                        format!(
                            "`occurrence` is {k}, but `{name}` occurs {} time(s) in this scene.",
                            spans.len()
                        ),
                        format!("Give `occurrence` from 1 to {}, or omit it to replace all.", spans.len()),
                    ))
                }
            };
            let mut updated = String::with_capacity(scene.text.len());
            let mut cursor = 0;
            for (s, e) in &selected {
                updated.push_str(&scene.text[cursor..*s]);
                updated.push_str(&replacement);
                cursor = *e;
            }
            updated.push_str(&scene.text[cursor..]);
            if !dry_run {
                session
                    .project
                    .save_scene(&scene.id, &updated)
                    .map_err(|e| {
                        ActionError::new(
                            format!("The scene was not updated: {e:#}"),
                            "Nothing was changed. Fix what the message names and call again.",
                        )
                    })?;
            }
            Ok(json!({
                "dry_run": dry_run,
                "changed": true,
                "mode": "replace",
                "scene": scene.id,
                "position": scene.position.to_string(),
                "name": name,
                "replacement": replacement,
                "replacements": selected.len(),
            }))
        }
        "reveal" => {
            let entity_id = target_entity.ok_or_else(|| {
                ActionError::new(
                    format!("No entity owns the name `{name}`."),
                    "Pass `entity` explicitly, or check canon_at for the entity id.",
                )
            })?;
            let reveal_pos = match text(args, "known_from") {
                Some(pos_str) => Position::parse(pos_str).map_err(|e| {
                    ActionError::new(
                        format!("`known_from` is not a position: {e}"),
                        "Give `known_from` as book.chapter.scene, for example 1.2.1.",
                    )
                })?,
                None => scene.position,
            };
            let existing = aliases
                .iter()
                .find(|a| a.entity == entity_id && a.name == name);
            let already_ok = existing.is_some_and(|a| a.known_from <= reveal_pos);
            if already_ok {
                return Ok(json!({
                    "dry_run": dry_run,
                    "changed": false,
                    "mode": "reveal",
                    "entity": entity_id.as_str(),
                    "name": name,
                    "known_from": existing.map(|a| a.known_from.to_string()),
                }));
            }
            let alias = byron_studio::Alias {
                id: existing.map(|a| a.id.clone()).unwrap_or_default(),
                entity: entity_id.clone(),
                name: name.to_string(),
                known_from: reveal_pos,
                known_until: existing.and_then(|a| a.known_until),
                register: existing.and_then(|a| a.register.clone()),
            };
            if !dry_run {
                session.project.upsert_alias(alias).map_err(|e| {
                    ActionError::new(
                        format!("The alias reveal position was not updated: {e:#}"),
                        "Nothing was changed. Fix what the message names and call again.",
                    )
                })?;
            }
            Ok(json!({
                "dry_run": dry_run,
                "changed": true,
                "mode": "reveal",
                "entity": entity_id.as_str(),
                "name": name,
                "known_from": reveal_pos.to_string(),
            }))
        }
        other => Err(ActionError::new(
            format!("`mode` is `{other}`."),
            "Use `replace` (swap in the period-appropriate name) or `reveal` (move known_from to this scene).",
        )),
    }
}

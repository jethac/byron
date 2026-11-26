//! Actions that ask questions of the canon rather than change it: what is
//! true at a point of the story, the continuity check, and the kit leak
//! test. Registered in [`crate::actions`].

use byron_core::Scope;
use byron_studio::{EntityId, Position};
use serde_json::{json, Map, Value};

use crate::actions::{store_error, text, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

/// Find an entity by its id, by a name the scope knows it by, or (for the
/// author) by the author's own name for it. A scope that has not been told
/// a name cannot use it to find the entity.
pub(crate) fn resolve_entity(
    session: &AgentSession,
    scope: &Scope,
    wanted: &str,
) -> Result<EntityId, ActionError> {
    let store = session.project.store();
    let entities = store.entities(scope, None).map_err(store_error)?;
    if let Some(e) = entities.iter().find(|e| e.id.as_str() == wanted) {
        return Ok(e.id.clone());
    }
    if scope.is_author() {
        let named: Vec<_> = entities.iter().filter(|e| e.canonical == wanted).collect();
        match named.as_slice() {
            [one] => return Ok(one.id.clone()),
            [] => {}
            several => {
                return Err(ActionError::new(
                    format!("{} entities are named `{wanted}`.", several.len()),
                    format!(
                        "Use the id of the one you mean: {}.",
                        several
                            .iter()
                            .map(|e| format!(
                                "`{}` ({})",
                                e.id.as_str(),
                                byron_core::scope::kind_str(e.kind)
                            ))
                            .collect::<Vec<_>>()
                            .join(" or ")
                    ),
                ))
            }
        }
    }
    let known = store.names_known_at(scope).map_err(store_error)?;
    if let Some((id, _)) = known.iter().find(|(_, name)| name == wanted) {
        return Ok(id.clone());
    }
    Err(ActionError::new(
        format!("No entity `{wanted}` is visible in this scope."),
        "Call canon_at to list the entities this scope can see, and use an id or a name from it.",
    ))
}

/// A chapter number (`3`) or a full position (`1.3.2`). A bare chapter is
/// its first scene as a start and its end as a finish.
fn range_side(name: &str, value: &str, start: bool) -> Result<Position, ActionError> {
    let bad = |e: String| {
        ActionError::new(
            format!("`{name}` is not a chapter or a position: {e}"),
            format!("Give `{name}` as a chapter number such as 3, or as book.chapter.scene such as 1.3.1."),
        )
    };
    if !value.contains('.') {
        let chapter: u32 = value.parse().map_err(|_| bad(format!("{value:?}")))?;
        return Ok(if start {
            Position::new(1, chapter, 1)
        } else {
            Position::end_of_chapter(1, chapter)
        });
    }
    Position::parse(value).map_err(|e| bad(e.to_string()))
}

pub(crate) fn canon_true_at(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    let scope = session.scope().clone();
    let wanted = text(args, "entity").ok_or_else(|| {
        ActionError::new(
            "`entity` is required.",
            "Call again with `entity`: an id or a name from canon_at.",
        )
    })?;
    let at_text = text(args, "at").ok_or_else(|| {
        ActionError::new(
            "`at` is required.",
            "Call again with `at`: a story position such as 1.3.1.",
        )
    })?;
    let at = Position::parse(at_text).map_err(|e| {
        ActionError::new(
            format!("`at` is not a position: {e}"),
            "Give `at` as book.chapter.scene, for example 1.3.1.",
        )
    })?;
    let entity = resolve_entity(session, &scope, wanted)?;
    let facts = session
        .project
        .store()
        .facts_true_at(&scope, &entity, &at)
        .map_err(store_error)?;
    let author = scope.is_author();
    let facts: Vec<Value> = facts
        .iter()
        .map(|f| {
            let mut wire = byron_formats::wire::WireFact::from_model(f);
            if !author {
                // The author's source citation never leaves an Author scope.
                wire.note = String::new();
            }
            serde_json::to_value(wire).unwrap_or(Value::Null)
        })
        .collect();
    Ok(json!({ "entity": entity.as_str(), "at": at.to_string(), "facts": facts }))
}

pub(crate) const CHECKER_DISABLED_RULES_META: &str = "checker_disabled_rules";

pub(crate) struct RuleMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub default_enabled: bool,
}

pub(crate) const KNOWN_RULES: &[RuleMeta] = &[
    RuleMeta {
        id: byron_core::checker::RULE_EARLY_REVEAL,
        title: "Early reveal",
        description: "Flags names used in prose before the reader learns them.",
        default_enabled: true,
    },
    RuleMeta {
        id: byron_core::checker::RULE_CONTRADICTION,
        title: "Structured contradiction",
        description:
            "Flags asserted facts on single-valued predicates whose truth windows conflict.",
        default_enabled: true,
    },
    RuleMeta {
        id: byron_core::checker::RULE_MISSED_BEAT,
        title: "Missed beat",
        description:
            "Flags planned facts to establish or plant that have no marker or reveal in their span.",
        default_enabled: true,
    },
    RuleMeta {
        id: byron_core::checker::RULE_DROPPED_THREAD,
        title: "Dropped thread",
        description: "Flags open threads untouched past their quiet limit.",
        default_enabled: true,
    },
    RuleMeta {
        id: byron_core::checker::RULE_OVERDUE_PAYOFF,
        title: "Overdue payoff",
        description: "Flags load-bearing threads unpaid past their planned node's end.",
        default_enabled: true,
    },
];

fn load_disabled_rules(
    session: &AgentSession,
) -> Result<std::collections::BTreeSet<String>, ActionError> {
    let raw = session
        .project
        .store()
        .get_meta(CHECKER_DISABLED_RULES_META)
        .map_err(store_error)?;
    let list: Vec<String> = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    Ok(list.into_iter().collect())
}

fn save_disabled_rules(
    session: &AgentSession,
    disabled: &std::collections::BTreeSet<String>,
) -> Result<(), ActionError> {
    let list: Vec<&String> = disabled.iter().collect();
    let encoded = serde_json::to_string(&list).map_err(store_error)?;
    session
        .project
        .store()
        .set_meta(CHECKER_DISABLED_RULES_META, &encoded)
        .map_err(store_error)
}

pub(crate) fn checker_rules(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("Reading checker rule settings")?;
    let disabled = load_disabled_rules(session)?;
    let rules: Vec<Value> = KNOWN_RULES
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "title": r.title,
                "description": r.description,
                "default_enabled": r.default_enabled,
                "enabled": !disabled.contains(r.id),
            })
        })
        .collect();
    Ok(json!({ "rules": rules }))
}

pub(crate) fn checker_set_rule(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Changing checker rule settings")?;
    let rule = text(args, "rule").ok_or_else(|| {
        ActionError::new(
            "`rule` is required.",
            "Call checker_rules to see the rule ids and pass one as `rule`.",
        )
    })?;
    if !KNOWN_RULES.iter().any(|r| r.id == rule) {
        let ids: Vec<&str> = KNOWN_RULES.iter().map(|r| r.id).collect();
        return Err(ActionError::new(
            format!("Unknown checker rule `{rule}`."),
            format!("Use one of: {}.", ids.join(", ")),
        ));
    }
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            ActionError::new(
                "`enabled` is required.",
                "Pass `enabled: true` to turn the rule on or `enabled: false` to skip it.",
            )
        })?;
    let mut disabled = load_disabled_rules(session)?;
    let changed = if enabled {
        disabled.remove(rule)
    } else {
        disabled.insert(rule.to_string())
    };
    if changed && !dry_run {
        save_disabled_rules(session, &disabled)?;
    }
    Ok(json!({
        "dry_run": dry_run,
        "changed": changed,
        "rule": rule,
        "enabled": enabled,
    }))
}

pub(crate) fn continuity_check(
    session: &AgentSession,
    args: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    // A finding names what the prose gives away too early, so the list
    // itself is something only the author may read.
    session.require_author("The continuity check")?;
    let store = session.project.store();
    let range = match (text(args, "from"), text(args, "until")) {
        (None, None) => None,
        (Some(from), Some(until)) => Some((
            range_side("from", from, true)?,
            range_side("until", until, false)?,
        )),
        _ => {
            return Err(ActionError::new(
                "`from` and `until` go together.",
                "Give both to check a range, or neither to check the whole story.",
            ))
        }
    };
    let mut skip: Vec<String> = load_disabled_rules(session)?.into_iter().collect();
    if let Some(extra) = text(args, "skip") {
        for r in extra.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !skip.iter().any(|existing| existing == r) {
                skip.push(r.to_string());
            }
        }
    }
    let opts = byron_core::checker::CheckOpts {
        range,
        skip: skip.clone(),
        ..byron_core::checker::CheckOpts::default()
    };
    let findings =
        byron_core::checker::check_with(store, &Scope::Author, &opts).map_err(store_error)?;
    let rows: Vec<Value> = findings
        .iter()
        .map(|f| serde_json::to_value(f).unwrap_or(Value::Null))
        .collect();
    Ok(json!({
        "checked": match &range {
            None => json!("the whole story"),
            Some((from, until)) => json!({ "from": from.to_string(), "until": until.to_string() }),
        },
        "skipped_rules": skip,
        "count": rows.len(),
        "findings": rows,
    }))
}

pub(crate) fn checker_apply_fix(
    session: &AgentSession,
    args: &Map<String, Value>,
    dry_run: bool,
) -> ActionResult {
    session.require_author("Applying a checker fix")?;
    let finding_id = text(args, "finding").ok_or_else(|| {
        ActionError::new(
            "`finding` is required.",
            "Call continuity_check and pass the `id` of the finding to fix.",
        )
    })?;
    let store = session.project.store();
    let findings = byron_core::checker::check(store, &Scope::Author).map_err(store_error)?;
    let Some(finding) = findings.iter().find(|f| f.id.as_str() == finding_id) else {
        return Ok(json!({
            "dry_run": dry_run,
            "changed": false,
            "finding": finding_id,
            "note": "That finding is no longer present; nothing to fix.",
        }));
    };
    match finding.rule.as_str() {
        byron_core::checker::RULE_EARLY_REVEAL => {
            let span = finding.span.as_ref().ok_or_else(|| {
                ActionError::new(
                    "This early-reveal finding has no prose span to fix automatically.",
                    "Open the scene and edit the name manually.",
                )
            })?;
            let chunk = store
                .chunk(&span.chunk)
                .map_err(store_error)?
                .ok_or_else(|| {
                    ActionError::new(
                        "The chunk referenced by this finding no longer exists.",
                        "Re-run continuity_check to refresh the findings.",
                    )
                })?;
            let early_name = chunk
                .text
                .get(span.byte_start..span.byte_end)
                .ok_or_else(|| {
                    ActionError::new(
                        "The finding's span no longer aligns with the saved prose.",
                        "Re-run continuity_check to refresh the findings.",
                    )
                })?
                .to_string();
            let mode = text(args, "mode").unwrap_or("replace");
            let mut fix_args = Map::new();
            fix_args.insert("scene".into(), json!(chunk.scene.as_str()));
            fix_args.insert("name".into(), json!(early_name));
            fix_args.insert("mode".into(), json!(mode));
            if let Some(rep) = text(args, "replacement") {
                fix_args.insert("replacement".into(), json!(rep));
            }
            let mut res = crate::actions_here::early_name_fix(session, &fix_args, dry_run)?;
            res["finding"] = json!(finding_id);
            res["rule"] = json!(finding.rule);
            Ok(res)
        }
        byron_core::checker::RULE_CONTRADICTION => {
            // Mark the later conflicting fact as disputed so the author can
            // resolve it cleanly without silently deleting canon.
            let fact_ids: Vec<&byron_studio::FactId> = finding
                .evidence
                .iter()
                .filter_map(|e| match e {
                    byron_core::model::EvidenceRef::Fact(fid) => Some(fid),
                    _ => None,
                })
                .collect();
            let target_id = fact_ids.last().copied().ok_or_else(|| {
                ActionError::new(
                    "This contradiction finding does not reference a fact to mark disputed.",
                    "Edit or delete one of the conflicting facts in Canon.",
                )
            })?;
            let mut fact = store
                .fact(target_id, &Scope::Author)
                .map_err(store_error)?
                .ok_or_else(|| {
                    ActionError::new(
                        format!("Fact `{target_id}` no longer exists."),
                        "Re-run continuity_check.",
                    )
                })?;
            let changed = fact.confidence != byron_studio::Confidence::Disputed;
            fact.confidence = byron_studio::Confidence::Disputed;
            if changed && !dry_run {
                session.project.upsert_fact(fact).map_err(|e| {
                    ActionError::new(
                        format!("The fact could not be marked disputed: {e:#}"),
                        "Nothing was changed.",
                    )
                })?;
            }
            Ok(json!({
                "dry_run": dry_run,
                "changed": changed,
                "finding": finding_id,
                "rule": finding.rule,
                "action": "marked_disputed",
                "fact": target_id.as_str(),
            }))
        }
        other => Err(ActionError::new(
            format!("Rule `{other}` has no automatic fix."),
            "Open the referenced scene, thread, or plan node and resolve it manually.",
        )),
    }
}

/// The last (book, chapter) that has prose, from a zero-padded sort key.
fn last_chapter(key: &str) -> Option<(u16, u32)> {
    let mut parts = key.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

pub(crate) fn kit_leak_test(
    session: &AgentSession,
    _: &Map<String, Value>,
    _: bool,
) -> ActionResult {
    session.require_author("The kit leak test")?;
    let store = session.project.store();
    let last = store
        .max_position_sort()
        .map_err(store_error)?
        .and_then(|key| last_chapter(&key));
    let Some((book, chapter)) = last else {
        return Ok(
            json!({ "passed": true, "checks": [], "note": "The project has no prose to leak." }),
        );
    };
    let upto = Position::end_of_chapter(book, chapter);
    let scopes = [
        Scope::Reader { upto },
        Scope::Translator {
            upto,
            redact: Default::default(),
        },
    ];
    // The kits are written outside the project, and removed when clean.
    static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let work = std::env::temp_dir().join(format!(
        "byron-leaktest-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let report = byron_formats::run_leaktest(store, &scopes, &work).map_err(|e| {
        ActionError::new(
            format!("The leak test could not run: {e:#}"),
            "Check that the system temporary folder is writable, then try again.",
        )
    })?;
    let checks: Vec<Value> = report
        .results
        .iter()
        .map(|c| json!({ "name": c.name, "passed": c.passed, "detail": c.detail }))
        .collect();
    if report.is_clean() {
        let _ = std::fs::remove_dir_all(&work);
        return Ok(json!({ "passed": true, "checks": checks }));
    }
    Ok(json!({
        "passed": false,
        "checks": checks,
        "kits_kept_at": work.to_string_lossy(),
        "next": "Do not send a kit until this passes. The failing checks name the file and the text that leaked.",
    }))
}

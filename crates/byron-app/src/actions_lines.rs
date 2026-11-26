//! Story Lines (B-33): every thread drawn across the chapters, with where
//! it is raised, touched, kept or dropped, the chapters it goes quiet in,
//! and the scenes several threads share. Registered in [`crate::actions`].
//!
//! Everything comes through the session's scope: a reader's map stops at
//! its bound and shows no idea, no plan and nothing the check says.

use std::collections::{BTreeMap, BTreeSet};

use byron_core::model::{EvidenceRef, ThreadStatus};
use byron_core::Scope;
use serde_json::{json, Map, Value};

use crate::actions::{store_error, ActionError, AgentSession};

type ActionResult = Result<Value, ActionError>;

pub(crate) fn story_lines(session: &AgentSession, _: &Map<String, Value>, _: bool) -> ActionResult {
    let scope = session.scope().clone();
    let author = scope.is_author();
    let store = session.project.store();

    // Columns: the chapters the scope can read, in story order.
    let chunks = store.chunks(&scope, None).map_err(store_error)?;
    let mut chapters: BTreeSet<(u16, u32)> = chunks
        .iter()
        .map(|c| (c.position.book, c.position.chapter))
        .collect();
    // Nothing past the session's bound: a later payoff is not a payoff yet.
    let bound = match &scope {
        Scope::Author => None,
        Scope::Reader { upto } | Scope::Translator { upto, .. } | Scope::Drafter { upto, .. } => {
            Some(*upto)
        }
    };
    let visible = |p: &byron_studio::Position| bound.is_none_or(|b| p.within(&b));
    let threads: Vec<_> = store
        .threads(&scope, true)
        .map_err(store_error)?
        .into_iter()
        .filter(|t| t.opened_at.as_ref().is_some_and(&visible))
        .map(|mut t| {
            if t.paid_at.as_ref().is_some_and(|p| !visible(p)) {
                t.paid_at = None;
                t.status = ThreadStatus::Open;
            }
            t
        })
        .collect();
    // A thread may be raised or kept in a chapter with no prose yet.
    for t in &threads {
        for p in t.opened_at.iter().chain(t.paid_at.iter()) {
            chapters.insert((p.book, p.chapter));
        }
    }
    // The author also sees where the plan means threads to go.
    let nodes = if author {
        store.nodes(&Scope::Author, None).map_err(store_error)?
    } else {
        Vec::new()
    };
    for n in &nodes {
        if !n.threads.is_empty() {
            chapters.insert((n.span.0.book, n.span.0.chapter));
        }
    }
    let chapters: Vec<(u16, u32)> = chapters.into_iter().collect();
    let column = |book: u16, chapter: u32| {
        chapters
            .iter()
            .position(|c| *c == (book, chapter))
            .map(|i| i as f64)
    };
    let books: BTreeSet<u16> = chapters.iter().map(|c| c.0).collect();
    let columns: Vec<Value> = chapters
        .iter()
        .map(|(b, c)| {
            json!({
                "chapter": format!("{b}.{c}"),
                "label": if books.len() > 1 { format!("B{b} ch {c}") } else { format!("ch {c}") },
            })
        })
        .collect();
    let last = chapters.len().saturating_sub(1) as f64;
    let writing_position = chunks.last().and_then(|c| {
        column(c.position.book, c.position.chapter).map(|at| {
            json!({
                "position": c.position.to_string(),
                "chapter": format!("{}.{}", c.position.book, c.position.chapter),
                "at": at,
            })
        })
    });
    let kit_bound = bound.map(|b| {
        let at = column(b.book, b.chapter).unwrap_or(last);
        json!({
            "position": b.to_string(),
            "chapter": format!("{}.{}", b.book, b.chapter),
            "at": at,
        })
    });
    // Top-level plan bands (e.g. Acts / Books) for ThreadMap shading.
    // Non-Author sessions see only nodes within scope (never summaries/links).
    let band_nodes = if author {
        nodes.clone()
    } else {
        store.nodes(&scope, None).map_err(store_error)?
    };
    let bands: Vec<Value> = band_nodes
        .iter()
        .filter(|n| n.parent.is_none())
        .filter_map(|n| {
            let from = column(n.span.0.book, n.span.0.chapter)?;
            let to = n
                .span
                .1
                .and_then(|u| column(u.book, u.chapter))
                .unwrap_or(last);
            Some(json!({
                "id": n.id.as_str(),
                "label": n.label,
                "from": from,
                "to": to.max(from),
            }))
        })
        .collect();

    // What the check says is overdue, for the author.
    let mut overdue_warnings: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut overdue: BTreeSet<String> = BTreeSet::new();
    if author {
        for f in byron_core::checker::check(store, &Scope::Author).map_err(store_error)? {
            if f.rule == byron_core::checker::RULE_OVERDUE_PAYOFF
                || f.rule == byron_core::checker::RULE_DROPPED_THREAD
            {
                for e in &f.evidence {
                    if let EvidenceRef::Thread(id) = e {
                        let key = id.as_str().to_string();
                        overdue.insert(key.clone());
                        overdue_warnings
                            .entry(key)
                            .or_default()
                            .push(f.message.clone());
                    }
                }
            }
        }
    }

    let markers = store.markers(&scope, None).map_err(store_error)?;
    let scenes = session.project.snapshot().map_err(store_error)?.scenes;
    let scene_title = |b: u16, c: u32, s: u16| {
        scenes
            .iter()
            .find(|x| x.position.book == b && x.position.chapter == c && x.position.scene == s)
            .map(|x| x.title.clone())
    };

    // Where a beat happens, as the scene to open on the Desk.
    let scene_at = |p: &byron_studio::Position| format!("{}.{}.{}", p.book, p.chapter, p.scene);
    let mut rows = Vec::new();
    let mut spans = Vec::new();
    let mut beats = Vec::new();
    // scene position -> the threads touched there
    let mut touched: BTreeMap<(u16, u32, u16), BTreeSet<usize>> = BTreeMap::new();
    for (i, t) in threads.iter().enumerate() {
        let opened = t.opened_at.expect("filtered above");
        // Every thread's own chapters are columns, so this always finds one.
        let from = column(opened.book, opened.chapter).unwrap_or(0.0);
        let state = match t.status {
            ThreadStatus::Paid => "paid",
            ThreadStatus::Dropped => "dropped",
            _ if overdue.contains(t.id.as_str()) => "overdue",
            _ => "open",
        };
        let mut row = json!({
            "id": t.id.as_str(),
            "title": t.title,
            "status": state,
            "load_bearing": t.load_bearing,
        });
        if author {
            row["notes"] = json!(t.notes);
            row["overdue_warnings"] = json!(overdue_warnings
                .get(t.id.as_str())
                .cloned()
                .unwrap_or_default());
        }
        rows.push(row);
        beats.push(json!({
            "id": format!("{}:raised", t.id.as_str()),
            "thread": i, "at": from, "kind": "raised", "planned": false, "scene": scene_at(&opened),
            "label": format!("{} is raised in ch {}", t.title, opened.chapter),
        }));
        // Where the story touches it: markers linked to it.
        let mut touches: Vec<f64> = Vec::new();
        for m in markers.iter().filter(|m| m.thread.as_ref() == Some(&t.id)) {
            let p = m.position;
            touched
                .entry((p.book, p.chapter, p.scene))
                .or_default()
                .insert(i);
            if let Some(at) = column(p.book, p.chapter) {
                touches.push(at);
                beats.push(json!({
                    "id": m.id.as_str(),
                    "thread": i, "at": at, "kind": "beat", "planned": false, "scene": format!("{}.{}.{}", p.book, p.chapter, p.scene),
                    "label": match scene_title(p.book, p.chapter, p.scene) {
                        Some(title) => format!("{} in {title} ({p})", t.title),
                        None => format!("{} at {p}", t.title),
                    },
                }));
            }
        }
        let end = match (t.status, t.paid_at) {
            (ThreadStatus::Paid | ThreadStatus::Dropped, Some(p)) => column(p.book, p.chapter),
            _ => None,
        };
        match (t.status, end) {
            (ThreadStatus::Paid, Some(to)) => {
                spans.push(json!({"thread": i, "from": from, "to": to, "style": "written"}));
                beats.push(json!({
                    "id": format!("{}:paid", t.id.as_str()),
                    "thread": i, "at": to, "kind": "paid", "planned": false, "scene": t.paid_at.as_ref().map(&scene_at),
                    "label": format!("{} is kept in ch {}", t.title, chapters[to as usize].1),
                }));
            }
            (ThreadStatus::Dropped, end) => {
                let to = end.unwrap_or_else(|| touches.iter().cloned().fold(from, f64::max));
                spans.push(json!({"thread": i, "from": from, "to": to, "style": "written"}));
                beats.push(json!({
                    "id": format!("{}:dropped", t.id.as_str()),
                    "thread": i, "at": to, "kind": "dropped", "planned": false, "scene": t.paid_at.as_ref().map(&scene_at),
                    "label": format!("{} is dropped", t.title),
                }));
            }
            _ => {
                // Open: written up to the last touch, then quiet (overdue,
                // for the author, when the check says so) to the last
                // chapter, and on past it.
                let touched_to = touches.iter().cloned().fold(from, f64::max);
                spans
                    .push(json!({"thread": i, "from": from, "to": touched_to, "style": "written"}));
                if last > touched_to {
                    let style = if state == "overdue" {
                        "overdue"
                    } else {
                        "offstage"
                    };
                    let quiet_chapters = (last - touched_to).round() as u32;
                    let label = if style == "overdue" {
                        format!("overdue · quiet {quiet_chapters} ch")
                    } else {
                        format!("offstage · {quiet_chapters} ch")
                    };
                    spans.push(json!({
                        "thread": i,
                        "from": touched_to,
                        "to": last,
                        "style": style,
                        "chapters_quiet": quiet_chapters,
                        "label": label,
                    }));
                }
                spans.push(
                    json!({"thread": i, "from": last, "to": last + 0.6, "style": "continues"}),
                );
            }
        }
        // The plan's intent, for the author: a planned beat where a plan
        // node carries the thread.
        for n in nodes.iter().filter(|n| n.threads.contains(&t.id)) {
            if let Some(at) = column(n.span.0.book, n.span.0.chapter) {
                beats.push(json!({
                    "id": format!("{}:{}", t.id.as_str(), n.id.as_str()),
                    "thread": i, "at": at, "kind": "beat", "planned": true, "scene": format!("{}.{}.{}", n.span.0.book, n.span.0.chapter, n.span.0.scene),
                    "label": format!("{} is planned in {}", t.title, n.label),
                }));
            }
        }
    }
    let shared: Vec<Value> = touched
        .iter()
        .filter(|(_, ts)| ts.len() > 1)
        .filter_map(|((b, c, s), ts)| {
            let at = column(*b, *c)?;
            let names: Vec<&str> = ts
                .iter()
                .filter_map(|i| threads.get(*i).map(|t| t.title.as_str()))
                .collect();
            let title = scene_title(*b, *c, *s).unwrap_or_else(|| format!("{b}.{c}.{s}"));
            Some(json!({
                "id": format!("{b}.{c}.{s}"),
                "scene": format!("{b}.{c}.{s}"),
                "at": at,
                "threads": ts.iter().collect::<Vec<_>>(),
                "label": format!("{title} ({b}.{c}.{s}) carries {}", names.join(" and ")),
                "text": title,
            }))
        })
        .collect();
    Ok(json!({
        "columns": columns,
        "bands": bands,
        "writing_position": writing_position,
        "kit_bound": kit_bound,
        "threads": rows,
        "spans": spans,
        "beats": beats,
        "shared": shared,
    }))
}

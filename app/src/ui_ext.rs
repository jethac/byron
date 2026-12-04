//! Extended UI state synchronization and callback wiring for Byron's overhauled Slint screens.
//! Keeps `main.rs` focused on core shell lifecycle while driving Dashboard (B-09),
//! Caret-level Canon & Offers (B-14/B-15), Story Lines 3-pane workspace (B-33/B-49),
//! Master-Detail Canon & PositionScrubber (B-20..B-22), Unified Queue (B-35/B-36),
//! Story Templates & Plan ops (B-08/#71), Interchange & Obsidian (#7).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use byron_app::workspace::Workspace;
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::{
    AliasOffer, AliasRow, App, AssistItemRow, CheckerRuleRow, DashboardSummary, DiffRow,
    EarlyNameOffer, EntityCardRow, HereRow, LineDetailCard, LineIdeaRow, LineThreadRow, MapBand,
    MapBeat, MapBeatKind, MapNote, MapSharedScene, MapSpan, MapSpanStyle, MapThread, MapTone,
    NoteRow, OrphanMarkerRow, PlanContextRow, PreviewEntityChip, PreviewFactRow, QueueItemRow,
    RecentProjectRow, SceneMarkerRow, WaitingMarkerRow, with_app,
};

/// Distinct thread colors tuned for high contrast in both Dark and Light themes
/// (mirrors jethaForge `color-thread-1..8`).
pub fn thread_color(index: usize, dark: bool) -> Color {
    const DARK: [u32; 8] = [
        0x4c9aff, 0xff8f73, 0xf5cd47, 0x57d9a3, 0xb08cff, 0xf797d2, 0x39c5cf, 0xe0823d,
    ];
    const LIGHT: [u32; 8] = [
        0x0052cc, 0xc9372c, 0xa54800, 0x1f845a, 0x6e5dc6, 0xae4787, 0x1d7f8c, 0xb65c02,
    ];
    let pal = if dark { &DARK } else { &LIGHT };
    Color::from_argb_encoded(0xff00_0000 | pal[index % pal.len()])
}

/// Synchronize all extended view models after core `App::sync`.
pub fn sync_extended(app: &App, ws: &Workspace) {
    let w = &app.window;
    let dark = w.global::<crate::Theme>().get_dark();

    // ---- Recent projects on Launcher (B-02)
    let mut recents = Vec::new();
    if let Some(last) = app.prefs.borrow().last_project.as_deref()
        && std::path::Path::new(last).is_dir()
    {
        let title = std::path::Path::new(last)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| last.to_string());
        recents.push(RecentProjectRow {
            path: last.into(),
            title: title.into(),
            kind: "Last opened".into(),
        });
    }
    w.set_recent_projects(ModelRc::new(VecModel::from(recents)));

    let Some(snapshot) = ws.snapshot() else {
        w.set_header_context_badge(SharedString::default());
        w.set_active_position(SharedString::default());
        return;
    };

    // ---- Active scene position & header context badge (`Writing ch N`)
    let active_scene_obj = ws
        .desk()
        .active_scene
        .as_deref()
        .and_then(|id| snapshot.scenes.iter().find(|s| s.id.as_str() == id));
    let active_pos = active_scene_obj
        .map(|s| s.position.to_string())
        .unwrap_or_default();
    w.set_active_position(active_pos.as_str().into());

    let badge = if let Some(sc) = active_scene_obj {
        format!("Writing ch {}", sc.position.chapter)
    } else if let Some(last) = snapshot.scenes.last() {
        format!("Writing ch {}", last.position.chapter)
    } else {
        "New project".to_string()
    };
    w.set_header_context_badge(badge.into());

    // ---- Richer SceneRow metadata (has-waiting / has-draft)
    let waiting_scene_ids: BTreeSet<String> = snapshot
        .proposals
        .iter()
        .filter(|p| p.kind == "marker_reanchor")
        .filter_map(|p| p.payload["scene_id"].as_str().map(str::to_string))
        .collect();
    let draft_scene_ids: BTreeSet<String> =
        ws.drafts_waiting().into_iter().map(|(id, _)| id).collect();
    let updated_scenes: Vec<crate::SceneRow> = w
        .get_scenes()
        .iter()
        .map(|mut row| {
            row.has_waiting = waiting_scene_ids.contains(row.id.as_str());
            row.has_draft = draft_scene_ids.contains(row.id.as_str());
            row
        })
        .collect();
    w.set_scenes(ModelRc::new(VecModel::from(updated_scenes)));

    // ---- Dashboard Summary (B-09)
    sync_dashboard(app, ws, snapshot);

    // ---- Structured Plan Context on Desk (B-17)
    sync_plan_context_structured(app, ws);

    // ---- Desk Scene Markers & Cross-Scene Waiting Markers (B-16, B-31)
    sync_scene_markers(app, ws, snapshot, dark);

    // ---- Notebook structured rows (B-18)
    let note_rows: Vec<NoteRow> = ws
        .notebook()
        .notes
        .iter()
        .map(|n| NoteRow {
            id: n.id.as_str().into(),
            body: n.body.as_str().into(),
            when: "author only".into(),
        })
        .collect();
    w.set_note_rows(ModelRc::new(VecModel::from(note_rows)));

    // ---- Caret-level Canon-at-cursor & B-14/B-15 Offers
    sync_here_extended(app, ws, snapshot);

    // ---- Master-Detail Canon entities, Alias Timeline, Scrubber & Reader Chips (B-20..B-22)
    sync_canon_extended(app, ws, snapshot);

    // ---- Ledger Orphan Markers (B-30 step 3)
    sync_ledger_extended(app, ws, snapshot, dark);

    // ---- Unified Queue & Checker Rules (B-35, B-36)
    sync_queue_and_rules(app, ws);

    // ---- Assist itemized context rows (B-38)
    sync_assist_extended(app, ws);

    // ---- Kits & Checkpoints DiffBlocks + never-in-a-kit counts
    sync_kits_and_checkpoints_extended(app, ws, snapshot);

    // ---- Flagship Story Lines 3-pane workspace + MapWindow (Main.png / GofMap.png / GofGrid.png)
    sync_story_lines_extended(app, ws, snapshot, dark);
}

fn sync_dashboard(app: &App, ws: &Workspace, snapshot: &byron_studio::ProjectSnapshot) {
    let w = &app.window;
    let total_words: i32 = snapshot
        .scenes
        .iter()
        .map(|s| s.text.split_whitespace().count() as i32)
        .sum();
    let books: BTreeSet<u16> = snapshot.scenes.iter().map(|s| s.position.book).collect();
    let chapters: BTreeSet<(u16, u32)> = snapshot
        .scenes
        .iter()
        .map(|s| (s.position.book, s.position.chapter))
        .collect();
    let last_scene = ws
        .desk()
        .active_scene
        .as_deref()
        .and_then(|id| snapshot.scenes.iter().find(|s| s.id.as_str() == id))
        .or_else(|| snapshot.scenes.last());
    let ledger = ws.ledger();
    let checks = ws.checks();
    let waiting_markers = snapshot
        .proposals
        .iter()
        .filter(|p| p.kind == "marker_reanchor")
        .count() as i32;
    let pending_returns = w.get_return_pending();
    let proposed_facts = snapshot
        .facts
        .iter()
        .filter(|f| f.confidence == byron_studio::Confidence::Proposed)
        .count() as i32;
    let findings_count = checks.findings.len() as i32;
    let last_cp = ws.checkpoints().history.first();
    let queue_total = waiting_markers + pending_returns + proposed_facts + findings_count;

    w.set_dashboard(DashboardSummary {
        writing_position: last_scene
            .map(|s| s.position.to_string())
            .unwrap_or_default()
            .into(),
        writing_scene_title: last_scene
            .map(|s| s.title.as_str())
            .unwrap_or_default()
            .into(),
        writing_scene_id: last_scene.map(|s| s.id.as_str()).unwrap_or_default().into(),
        books: books.len() as i32,
        chapters: chapters.len() as i32,
        scenes: snapshot.scenes.len() as i32,
        words: total_words,
        entities: snapshot.entities.len() as i32,
        facts: snapshot.facts.len() as i32,
        threads_open: ledger.open as i32,
        threads_overdue: ledger.overdue as i32,
        threads_paid: ledger.paid as i32,
        threads_dropped: ledger.dropped as i32,
        waiting_markers,
        pending_returns,
        proposed_facts,
        continuity_findings: findings_count,
        stale_reviews: 0,
        queue_total,
        last_checkpoint_id: last_cp
            .map(|c| c.id.chars().take(8).collect::<String>())
            .unwrap_or_default()
            .into(),
        last_checkpoint_message: last_cp
            .map(|c| c.message.as_str())
            .unwrap_or_default()
            .into(),
        last_checkpoint_when: last_cp
            .map(|c| crate::utc_minute(c.timestamp))
            .unwrap_or_default()
            .into(),
    });
}

fn sync_plan_context_structured(app: &App, ws: &Workspace) {
    let w = &app.window;
    let plan = ws.plan();
    // Root-first order for B-17 breadcrumb feel.
    let mut rows: Vec<PlanContextRow> = plan
        .context
        .iter()
        .rev()
        .map(|node| PlanContextRow {
            label: node.label.as_str().into(),
            status: node.status.as_str().into(),
            summary: node.summary.as_str().into(),
        })
        .collect();
    if rows.is_empty() && !plan.context.is_empty() {
        rows.clear();
    }
    let mut establish = Vec::new();
    let mut plant = Vec::new();
    let mut threads = Vec::new();
    for node in &plan.context {
        for f in &node.facts_to_establish {
            if !establish
                .iter()
                .any(|s: &SharedString| s.as_str() == f.label)
            {
                establish.push(f.label.as_str().into());
            }
        }
        for f in &node.facts_to_plant {
            if !plant.iter().any(|s: &SharedString| s.as_str() == f.label) {
                plant.push(f.label.as_str().into());
            }
        }
        for t in &node.threads {
            if !threads.iter().any(|s: &SharedString| s.as_str() == t.label) {
                threads.push(t.label.as_str().into());
            }
        }
    }
    w.set_plan_context_rows(ModelRc::new(VecModel::from(rows)));
    w.set_plan_establish_labels(ModelRc::new(VecModel::from(establish)));
    w.set_plan_plant_labels(ModelRc::new(VecModel::from(plant)));
    w.set_plan_thread_labels(ModelRc::new(VecModel::from(threads)));
}

fn marker_kind_label(kind: &str) -> &'static str {
    match kind {
        "foreshadow" => "Foreshadow",
        "payoff" => "Payoff",
        "motif" => "Motif",
        "wordplay" => "Wordplay",
        "meaningful_name" => "Meaningful name",
        "load_bearing" => "Load-bearing",
        _ => "Note",
    }
}

fn sync_scene_markers(
    app: &App,
    ws: &Workspace,
    snapshot: &byron_studio::ProjectSnapshot,
    dark: bool,
) {
    let w = &app.window;
    let thread_color_map: BTreeMap<&str, (String, Color)> = snapshot
        .threads
        .iter()
        .filter(|t| t.opened_at.is_some())
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), (t.title.clone(), thread_color(i, dark))))
        .collect();
    let active_text = ws
        .desk()
        .active_scene
        .as_deref()
        .and_then(|id| snapshot.scenes.iter().find(|s| s.id.as_str() == id))
        .map(|s| s.text.as_str())
        .unwrap_or("");
    let active_pos = ws
        .desk()
        .active_scene
        .as_deref()
        .and_then(|id| snapshot.scenes.iter().find(|s| s.id.as_str() == id))
        .map(|s| s.position);

    let mut scene_markers = Vec::new();
    for m in &ws.markers().marks {
        let quote = active_text
            .get(m.start.min(active_text.len())..m.end.min(active_text.len()))
            .unwrap_or("")
            .trim()
            .to_string();
        let snap_marker = snapshot.markers.iter().find(|sm| sm.id.as_str() == m.id);
        let (thread_name, t_col) = snap_marker
            .and_then(|sm| sm.thread.as_ref())
            .and_then(|tid| thread_color_map.get(tid.as_str()))
            .cloned()
            .unwrap_or_else(|| (String::new(), Color::from_argb_encoded(0)));
        let fact_label = snap_marker
            .and_then(|sm| sm.fact.as_ref())
            .and_then(|fid| snapshot.facts.iter().find(|f| f.id == *fid))
            .map(|f| f.predicate.clone())
            .unwrap_or_default();
        scene_markers.push(SceneMarkerRow {
            id: m.id.as_str().into(),
            kind: m.kind.as_str().into(),
            kind_label: marker_kind_label(&m.kind).into(),
            quote: quote.into(),
            note: m.note.as_str().into(),
            thread_name: thread_name.into(),
            thread_color: t_col,
            fact_label: fact_label.into(),
        });
    }
    // Also check snapshot markers directly on this scene if marks were empty (e.g. unsaved draft)
    if scene_markers.is_empty()
        && let Some(pos) = active_pos
    {
        for sm in snapshot.markers.iter().filter(|m| m.position == pos) {
            let (thread_name, t_col) = sm
                .thread
                .as_ref()
                .and_then(|tid| thread_color_map.get(tid.as_str()))
                .cloned()
                .unwrap_or_else(|| (String::new(), Color::from_argb_encoded(0)));
            let kind_str = format!("{:?}", sm.kind).to_lowercase();
            scene_markers.push(SceneMarkerRow {
                id: sm.id.as_str().into(),
                kind: kind_str.as_str().into(),
                kind_label: marker_kind_label(&kind_str).into(),
                quote: sm.note.as_str().into(),
                note: sm.note.as_str().into(),
                thread_name: thread_name.into(),
                thread_color: t_col,
                fact_label: SharedString::default(),
            });
        }
    }
    w.set_scene_markers(ModelRc::new(VecModel::from(scene_markers)));

    // Cross-scene waiting markers (B-31 Queue tab)
    let all_waiting: Vec<WaitingMarkerRow> = snapshot
        .proposals
        .iter()
        .filter(|p| p.kind == "marker_reanchor")
        .map(|p| {
            let kind = p.payload["kind"].as_str().unwrap_or("note");
            let was_on = p.payload["selected_text"].as_str().unwrap_or("");
            let note = p.payload["note"].as_str().unwrap_or("");
            let scene_id = p.payload["scene_id"].as_str().unwrap_or("");
            let scene_title = snapshot
                .scenes
                .iter()
                .find(|s| s.id.as_str() == scene_id)
                .map(|s| format!("{} {}", s.position, s.title))
                .unwrap_or_default();
            WaitingMarkerRow {
                proposal: p.id.as_str().into(),
                summary: format!(
                    "{}, was on “{was_on}”{}",
                    marker_kind_label(kind),
                    if note.is_empty() {
                        String::new()
                    } else {
                        format!(": {note}")
                    }
                )
                .into(),
                kind: marker_kind_label(kind).into(),
                was_on: was_on.into(),
                note: note.into(),
                scene_id: scene_id.into(),
                scene_title: scene_title.into(),
            }
        })
        .collect();
    w.set_all_waiting_markers(ModelRc::new(VecModel::from(all_waiting)));
}

fn sync_here_extended(app: &App, ws: &Workspace, snapshot: &byron_studio::ProjectSnapshot) {
    let w = &app.window;
    let here = ws.here();
    let caret = app.caret_offset.get();
    let draft = ws.desk().draft.as_str();

    // Try calling caret-aware `canon_here` action to get exact `at_caret` & `alias_candidates`!
    let mut focused_entity_id = String::new();
    let mut alias_offer = AliasOffer::default();
    if !here.at.is_empty()
        && let Ok(val) = ws.studio().author_action(
            "canon_here",
            &serde_json::json!({ "at": here.at, "text": draft, "caret": caret }),
        )
    {
        focused_entity_id = val["focused_entity"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if let Some(cands) = val["alias_candidates"].as_array() {
            // Prefer candidate directly at caret, otherwise first candidate when entities exist
            let chosen = cands
                .iter()
                .find(|c| c["at_caret"].as_bool() == Some(true))
                .or_else(|| cands.first());
            if let Some(cand) = chosen
                && let Some(text) = cand["text"].as_str()
                && let Some(first_ent) = cand["suggested_entities"]
                    .as_array()
                    .and_then(|arr| arr.first())
            {
                alias_offer = AliasOffer {
                    visible: true,
                    text: text.into(),
                    entity_id: first_ent["id"].as_str().unwrap_or_default().into(),
                    entity_name: first_ent["name"].as_str().unwrap_or_default().into(),
                };
            }
        }
    }
    w.set_alias_offer(alias_offer);

    // Build rich B-14 HereRow cards (preserving expired aliases, later counts, open threads, at-caret ring)
    let mut rows: Vec<HereRow> = here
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
            let open_threads: Vec<&str> = snapshot
                .threads
                .iter()
                .filter(|t| {
                    t.status == byron_studio::ThreadStatus::Open
                        && t.entities.iter().any(|eid| eid.as_str() == e.id)
                })
                .map(|t| t.title.as_str())
                .collect();
            let at_caret = !focused_entity_id.is_empty() && focused_entity_id == e.id;
            HereRow {
                id: e.id.as_str().into(),
                name: e.name.as_str().into(),
                known: known.into(),
                current_aliases: e.known_as.join(" · ").into(),
                expired_aliases: e.no_longer_known_as.join(" · ").into(),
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
                later_count: e.later.len() as i32,
                at_caret,
                threads: open_threads.join(" · ").into(),
            }
        })
        .collect();
    rows.sort_by_key(|r| !r.at_caret);
    w.set_here_rows(ModelRc::new(VecModel::from(rows)));

    // Build B-15 Early-Reveal quick-fix offer
    let mut early_offer = EarlyNameOffer::default();
    if let Some(first_early) = here
        .early
        .iter()
        .find(|en| caret >= en.byte_start && caret <= en.byte_end)
        .or_else(|| here.early.first())
    {
        // Find entity and active alias at `here.at` for one-click replacement
        let matched_entity = snapshot.entities.iter().find(|ent| {
            ent.canonical == first_early.name
                || snapshot
                    .aliases
                    .iter()
                    .any(|a| a.entity == ent.id && a.name == first_early.name)
        });
        let replacement = matched_entity
            .and_then(|ent| {
                here.entities
                    .iter()
                    .find(|he| he.id == ent.id.as_str())
                    .and_then(|he| he.known_as.first().cloned())
            })
            .unwrap_or_default();
        early_offer = EarlyNameOffer {
            visible: true,
            used_name: first_early.name.as_str().into(),
            reason: first_early.reason.as_str().into(),
            replacement: replacement.into(),
            byte_start: first_early.byte_start as i32,
            byte_end: first_early.byte_end as i32,
            entity_id: matched_entity
                .map(|e| e.id.as_str())
                .unwrap_or_default()
                .into(),
        };
    }
    w.set_early_name_offer(early_offer);
}

fn sync_canon_extended(app: &App, ws: &Workspace, snapshot: &byron_studio::ProjectSnapshot) {
    let w = &app.window;
    let entity_cards: Vec<EntityCardRow> = snapshot
        .entities
        .iter()
        .map(|ent| {
            let aliases: Vec<&str> = snapshot
                .aliases
                .iter()
                .filter(|a| a.entity == ent.id)
                .map(|a| a.name.as_str())
                .collect();
            let fact_count = snapshot
                .facts
                .iter()
                .filter(|f| f.subject == ent.id)
                .count() as i32;
            EntityCardRow {
                id: ent.id.as_str().into(),
                name: ent.canonical.as_str().into(),
                kind: crate::byron_app_kind_word(ent.kind).into(),
                aliases_summary: aliases.join(", ").into(),
                fact_count,
                notes: ent.notes.as_str().into(),
            }
        })
        .collect();
    w.set_entity_cards(ModelRc::new(VecModel::from(entity_cards)));

    // Card import destination options (default: create new character from card)
    let mut card_targets = vec![crate::SelectOption {
        value: "__new__".into(),
        label: "Create new character from card".into(),
        enabled: true,
    }];
    for opt in w.get_entity_options().iter() {
        card_targets.push(opt);
    }
    w.set_card_target_options(ModelRc::new(VecModel::from(card_targets)));

    // Enrich FactRow with provenance_badge & confidence
    let enriched_facts: Vec<crate::FactRow> = snapshot
        .facts
        .iter()
        .zip(w.get_facts().iter())
        .map(|(fact, mut row)| {
            row.subject_id = fact.subject.as_str().into();
            row.provenance_badge = match &fact.provenance {
                byron_studio::Provenance::Author => "Authored".into(),
                byron_studio::Provenance::Imported { source } => {
                    format!("Imported · {source}").into()
                }
                byron_studio::Provenance::Extracted { model, .. } => {
                    format!("Extracted · {model}").into()
                }
            };
            row.confidence = match fact.confidence {
                byron_studio::Confidence::Asserted => "asserted",
                byron_studio::Confidence::Proposed => "proposed",
                byron_studio::Confidence::Disputed => "disputed",
            }
            .into();
            row
        })
        .collect();
    w.set_facts(ModelRc::new(VecModel::from(enriched_facts)));

    // Alias timeline rows (B-21 step 3)
    let max_ch = snapshot
        .scenes
        .iter()
        .map(|s| s.position.chapter)
        .chain(snapshot.aliases.iter().map(|a| a.known_from.chapter))
        .chain(
            snapshot
                .aliases
                .iter()
                .filter_map(|a| a.known_until.map(|u| u.chapter)),
        )
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let alias_rows: Vec<AliasRow> = snapshot
        .aliases
        .iter()
        .enumerate()
        .map(|(idx, alias)| {
            let owner = snapshot
                .entities
                .iter()
                .find(|e| e.id == alias.entity)
                .map(|e| e.canonical.as_str())
                .unwrap_or("?");
            let start =
                ((alias.known_from.chapter.saturating_sub(1)) as f32 / max_ch).clamp(0.0, 0.95);
            let end = alias
                .known_until
                .map(|u| (u.chapter as f32 / max_ch).clamp(start + 0.05, 1.0))
                .unwrap_or(1.0);
            AliasRow {
                index: idx as i32,
                entity_id: alias.entity.as_str().into(),
                entity_name: owner.into(),
                name: alias.name.as_str().into(),
                known_from: alias.known_from.to_string().into(),
                known_until: alias
                    .known_until
                    .map(|u| u.to_string())
                    .unwrap_or_default()
                    .into(),
                register: alias.register.as_deref().unwrap_or_default().into(),
                bar_start: start,
                bar_end: end,
            }
        })
        .collect();
    w.set_alias_rows(ModelRc::new(VecModel::from(alias_rows)));

    // Scrubber positions for B-22 Reader Preview
    let mut positions: Vec<SharedString> = snapshot
        .scenes
        .iter()
        .map(|s| s.position.to_string().into())
        .collect();
    if positions.is_empty() {
        positions.push("1.1.1".into());
    }
    let range_label = if positions.len() > 1 {
        format!(
            "{} – {}",
            positions.first().unwrap(),
            positions.last().unwrap()
        )
    } else {
        positions.first().map(|s| s.to_string()).unwrap_or_default()
    };
    w.set_scrubber_range_label(range_label.into());
    let names = ws.names();
    let preview_at = names.previewed_at.as_str();
    if !preview_at.is_empty() {
        if let Some(idx) = positions.iter().position(|p| p.as_str() == preview_at) {
            w.set_scrubber_index(idx as i32);
        }
        if w.get_preview_position().as_str() != preview_at {
            w.set_preview_position(preview_at.into());
        }
    }
    w.set_scrubber_positions(ModelRc::new(VecModel::from(positions)));

    // Reader-friendly entity chips & facts at `preview_at` (B-22 step 3):
    // show the reader's active alias(es) rather than raw `[unrevealed character]`,
    // falling back to "a stranger" / "an unnamed <kind>" only when no alias is known yet.
    let parse_pos = |s: &str| -> Option<(u16, u32, u16, u32)> {
        let mut parts = s.trim().split('.');
        let b: u16 = parts.next()?.parse().ok()?;
        let c: u32 = parts.next()?.parse().ok()?;
        let sc: u16 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(1);
        let para: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        Some((b, c, sc, para))
    };
    let pos_tuple = |p: &byron_studio::Position| (p.book, p.chapter, p.scene, p.para.unwrap_or(0));
    let parsed_at = parse_pos(preview_at);
    let reader_name_for = |entity_id: &byron_studio::EntityId| -> (String, bool) {
        let Some(pos) = parsed_at else {
            return ("a stranger".to_string(), false);
        };
        let mut active: Vec<(&str, bool)> = snapshot
            .aliases
            .iter()
            .filter(|a| {
                &a.entity == entity_id
                    && pos_tuple(&a.known_from) <= pos
                    && a.known_until.is_none_or(|u| pos < pos_tuple(&u))
            })
            .map(|a| (a.name.as_str(), pos_tuple(&a.known_from) == pos))
            .collect();
        if !active.is_empty() {
            let is_new = active.iter().any(|(_, n)| *n);
            let primary = active.remove(0).0;
            let display = if active.is_empty() {
                primary.to_string()
            } else {
                let rest: Vec<&str> = active.into_iter().map(|(n, _)| n).collect();
                format!("{primary} ({})", rest.join(", "))
            };
            return (display, is_new);
        }
        let kind = snapshot
            .entities
            .iter()
            .find(|e| &e.id == entity_id)
            .map(|e| e.kind);
        let fallback = match kind {
            Some(byron_studio::EntityKind::Character) => "a stranger".to_string(),
            Some(k) => format!("an unnamed {}", crate::byron_app_kind_word(k)),
            None => "unknown".to_string(),
        };
        (fallback, false)
    };

    let chips: Vec<PreviewEntityChip> = if parsed_at.is_some() {
        snapshot
            .entities
            .iter()
            .map(|ent| {
                let (display, is_new) = reader_name_for(&ent.id);
                let kind_word = crate::byron_app_kind_word(ent.kind);
                let label =
                    if display.starts_with("a stranger") || display.starts_with("an unnamed") {
                        display
                    } else {
                        format!("{display} · {kind_word}")
                    };
                PreviewEntityChip {
                    name: label.into(),
                    is_new,
                }
            })
            .collect()
    } else {
        names
            .known_entities
            .iter()
            .map(|line| PreviewEntityChip {
                name: line.as_str().into(),
                is_new: false,
            })
            .collect()
    };
    w.set_preview_entity_chips(ModelRc::new(VecModel::from(chips)));

    let fact_rows: Vec<PreviewFactRow> = if let Some(pos) = parsed_at {
        snapshot
            .facts
            .iter()
            .filter(|f| {
                pos_tuple(&f.revealed_at) <= pos
                    && f.confidence != byron_studio::Confidence::Proposed
            })
            .map(|f| {
                let (subj, _) = reader_name_for(&f.subject);
                let obj = match &f.object {
                    byron_studio::FactObject::Literal(s) => s.clone(),
                    byron_studio::FactObject::Entity(eid) => reader_name_for(eid).0,
                };
                let is_new = pos_tuple(&f.revealed_at) == pos;
                PreviewFactRow {
                    statement: format!("{subj} · {} · {obj}", f.predicate).into(),
                    revealed_at: f.revealed_at.to_string().into(),
                    is_new,
                }
            })
            .collect()
    } else {
        names
            .known_facts
            .iter()
            .map(|line| PreviewFactRow {
                statement: line.as_str().into(),
                revealed_at: SharedString::default(),
                is_new: false,
            })
            .collect()
    };
    w.set_preview_fact_rows(ModelRc::new(VecModel::from(fact_rows)));
}

fn sync_ledger_extended(
    app: &App,
    ws: &Workspace,
    snapshot: &byron_studio::ProjectSnapshot,
    dark: bool,
) {
    let w = &app.window;
    let ledger = ws.ledger();
    let mut color_idx = 0usize;
    let enriched: Vec<crate::LedgerRow> = ledger
        .threads
        .iter()
        .zip(w.get_ledger_rows().iter())
        .map(|(t, mut row)| {
            row.load_bearing = t.load_bearing;
            if t.opened_at.is_some() {
                row.color = thread_color(color_idx, dark);
                color_idx += 1;
            } else {
                row.color = Color::from_argb_encoded(0);
            }
            row
        })
        .collect();
    w.set_ledger_rows(ModelRc::new(VecModel::from(enriched)));

    // Orphan markers (markers with no linked thread, B-30 step 3)
    let orphans: Vec<OrphanMarkerRow> = snapshot
        .markers
        .iter()
        .filter(|m| m.thread.is_none())
        .map(|m| {
            let scene_title = snapshot
                .scenes
                .iter()
                .find(|s| s.position == m.position)
                .map(|s| s.title.as_str())
                .unwrap_or("");
            let kind_str = format!("{:?}", m.kind).to_lowercase();
            OrphanMarkerRow {
                id: m.id.as_str().into(),
                kind: marker_kind_label(&kind_str).into(),
                position: m.position.to_string().into(),
                scene_title: scene_title.into(),
                quote: m.note.as_str().into(),
                note: m.note.as_str().into(),
            }
        })
        .collect();
    w.set_orphan_markers(ModelRc::new(VecModel::from(orphans)));
}

fn studio_conflict_value_summary(kind: &str, value: &serde_json::Value) -> String {
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
    let object = |value: &serde_json::Value| {
        value
            .get("literal")
            .and_then(|value| value.as_str())
            .or_else(|| value.get("entity").and_then(|value| value.as_str()))
            .map(str::to_string)
            .unwrap_or_else(|| value.to_string())
    };
    let summary = match kind {
        "fact" => {
            let predicate = text(&value["predicate"]);
            let object = object(&value["object"]);
            match (predicate.is_empty(), object.is_empty()) {
                (false, false) => format!("{predicate} {object}"),
                (false, true) => predicate,
                _ => object,
            }
        }
        "entity" => text(&value["canonical"]),
        "alias" => text(&value["name"]),
        "thread" => text(&value["title"]),
        "plan_node" => {
            let mut label = text(&value["label"]);
            if label.is_empty() {
                label = text(&value["parent_label"]);
            }
            let mut from = text(&value["span_from"]);
            if from.is_empty() {
                from = text(&value["parent_span_from"]);
            }
            let mut until = text(&value["span_until"]);
            if until.is_empty() {
                until = text(&value["parent_span_until"]);
            }
            match (label.is_empty(), from.is_empty()) {
                (false, false) if !until.is_empty() => format!("{label} ({from}..{until})"),
                (false, false) => format!("{label} ({from})"),
                (false, true) => label,
                (true, false) if !until.is_empty() => format!("{from}..{until}"),
                (true, false) => from,
                _ => String::new(),
            }
        }
        "voice_phase" => text(&value["label"]),
        "marker" => {
            let kind = text(&value["kind"]);
            let position = text(&value["position"]);
            let note = text(&value["note"]);
            let head = match (kind.is_empty(), position.is_empty()) {
                (false, false) => format!("{kind} at {position}"),
                (false, true) => kind,
                (true, false) => position,
                _ => String::new(),
            };
            match (head.is_empty(), note.is_empty()) {
                (false, false) => format!("{head}: {note}"),
                (false, true) => head,
                _ => note,
            }
        }
        _ => String::new(),
    };
    if !summary.is_empty() {
        return summary;
    }
    match value {
        serde_json::Value::Null => "none".to_string(),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Object(map) => {
            for key in ["canonical", "name", "title", "label", "note", "predicate"] {
                if let Some(value) = map.get(key).and_then(|value| value.as_str())
                    && !value.is_empty()
                {
                    return value.to_string();
                }
            }
            value.to_string()
        }
        _ => value.to_string(),
    }
}

fn sync_queue_and_rules(app: &App, ws: &Workspace) {
    let w = &app.window;
    // Enrich FindingView with rule, position, fixable
    let enriched_findings: Vec<crate::FindingView> = ws
        .checks()
        .findings
        .iter()
        .zip(w.get_findings().iter())
        .map(|(f, mut row)| {
            row.rule = f.rule.as_str().into();
            row.position = f.position.as_deref().unwrap_or_default().into();
            row.fixable = f.fix.is_some()
                || matches!(
                    f.rule.as_str(),
                    "early_reveal" | "contradiction" | "glossary_drift"
                );
            row
        })
        .collect();
    w.set_findings(ModelRc::new(VecModel::from(enriched_findings)));

    // Enrich ReturnNoteRow with status_kind
    let enriched_returns: Vec<crate::ReturnNoteRow> = ws
        .translator_returns()
        .notes
        .iter()
        .zip(w.get_return_notes().iter())
        .map(|(note, mut row)| {
            use byron_studio::translator_returns::TranslatorTargetStatus as S;
            row.status_kind = match note.target_status {
                S::Verified => "verified",
                S::Edited => "edited",
                S::Missing => "missing",
                S::Unverified => "unverified",
            }
            .into();
            row.target_kind = note.target.kind.as_str().into();
            row.target_id = note.target.id.as_str().into();
            row
        })
        .collect();
    w.set_return_notes(ModelRc::new(VecModel::from(enriched_returns)));

    // Unified queue items via `queue_list`
    let mut queue_rows = Vec::new();
    let mut total = 0i32;
    if let Ok(val) = ws
        .studio()
        .author_action("queue_list", &serde_json::json!({ "kind": "all" }))
    {
        total = val["counts"]["total"].as_u64().unwrap_or(0) as i32;
        if let Some(items) = val["items"].as_array() {
            for item in items {
                let kind = item["kind"].as_str().unwrap_or_default();
                let (kind_label, p_act, p_lbl, s_act, s_lbl) = match kind {
                    "continuity" => {
                        let has_fix = item["actions"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("apply_fix")));
                        (
                            "Continuity",
                            if has_fix { "apply_fix" } else { "" },
                            if has_fix { "Apply fix" } else { "" },
                            "",
                            "",
                        )
                    }
                    "extraction" => ("Proposed fact", "assert", "Assert", "reject", "Reject"),
                    "marker_reanchor" => ("Waiting marker", "", "", "reject", "Let go"),
                    "translator_return" => {
                        ("Return note", "resolve", "Resolve", "reject", "Reject")
                    }
                    "stale_review" => ("Stale review", "dismiss", "Mark reviewed", "", ""),
                    "studio_conflict" => {
                        let conflict_kind = item["detail"]["kind"].as_str().unwrap_or("record");
                        if conflict_kind == "fact" {
                            (
                                "Studio conflict",
                                "accept",
                                "Accept incoming",
                                "dismiss",
                                "Dismiss",
                            )
                        } else {
                            ("Studio conflict", "", "", "dismiss", "Dismiss")
                        }
                    }
                    _ => ("Item", "", "", "", ""),
                };
                let (title, subtitle) = if kind == "studio_conflict" {
                    let detail = &item["detail"];
                    let conflict_kind = detail["kind"].as_str().unwrap_or("record");
                    let record_id = detail["id"].as_str().unwrap_or_default();
                    let local = studio_conflict_value_summary(conflict_kind, &detail["local"]);
                    let incoming =
                        studio_conflict_value_summary(conflict_kind, &detail["incoming"]);
                    (
                        format!("Studio {conflict_kind}: {record_id}"),
                        format!("Local: {local} · Incoming: {incoming}"),
                    )
                } else {
                    (
                        item["title"].as_str().unwrap_or_default().to_string(),
                        item["fix"]
                            .as_str()
                            .or_else(|| item["target_status"].as_str())
                            .unwrap_or_default()
                            .to_string(),
                    )
                };
                queue_rows.push(QueueItemRow {
                    id: item["id"].as_str().unwrap_or_default().into(),
                    kind: kind.into(),
                    kind_label: kind_label.into(),
                    severity: item["severity"].as_str().unwrap_or("info").into(),
                    title: title.into(),
                    subtitle: subtitle.into(),
                    position: item["position"].as_str().unwrap_or_default().into(),
                    primary_action: p_act.into(),
                    primary_label: p_lbl.into(),
                    secondary_action: s_act.into(),
                    secondary_label: s_lbl.into(),
                });
            }
        }
    }
    w.set_queue_total(total);
    w.set_queue_items(ModelRc::new(VecModel::from(queue_rows)));

    // Checker rules toggle list (B-35 step 5)
    let mut rules = Vec::new();
    if let Ok(val) = ws
        .studio()
        .author_action("checker_rules", &serde_json::json!({}))
        && let Some(arr) = val["rules"].as_array()
    {
        for r in arr {
            rules.push(CheckerRuleRow {
                id: r["id"].as_str().unwrap_or_default().into(),
                title: r["title"].as_str().unwrap_or_default().into(),
                description: r["description"].as_str().unwrap_or_default().into(),
                enabled: r["enabled"].as_bool().unwrap_or(true),
            });
        }
    }
    w.set_checker_rules(ModelRc::new(VecModel::from(rules)));
}

/// Build exact arguments for an Assist preview/re-preview call (shared by
/// `on_assist_preview` and `on_assist_toggle_exclude` so Rewrite selection,
/// instruction, and `exclude_items` stay strictly in sync).
pub fn build_assist_args(
    app: &App,
    operation: &str,
    question: &str,
    at: &str,
    excluded_ids: &[String],
) -> serde_json::Value {
    let mut args = match operation {
        "ask" => serde_json::json!({ "question": question, "at": at }),
        "continue" => {
            let scene = app
                .workspace
                .borrow()
                .desk()
                .active_scene
                .clone()
                .unwrap_or_default();
            serde_json::json!({ "scene": scene, "instruction": question })
        }
        "rewrite" => {
            let scene = app
                .workspace
                .borrow()
                .desk()
                .active_scene
                .clone()
                .unwrap_or_default();
            let selection = app.window.get_assist_selection();
            serde_json::json!({
                "scene": scene,
                "selection": selection.as_str(),
                "instruction": question,
            })
        }
        _ => {
            let scene = app
                .workspace
                .borrow()
                .desk()
                .active_scene
                .clone()
                .unwrap_or_default();
            serde_json::json!({ "scene": scene })
        }
    };
    if !excluded_ids.is_empty() {
        args["exclude_items"] = serde_json::json!(excluded_ids.join(","));
    }
    args
}

fn sync_assist_extended(app: &App, ws: &Workspace) {
    let w = &app.window;
    let excluded = app.assist_excluded.borrow();
    let mut active_rows = Vec::new();
    if let Some(preview) = ws.assist().preview.as_ref().map(|p| &p["preview"])
        && let Some(items) = preview["items"].as_array()
    {
        for (i, item) in items.iter().enumerate() {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            let chars = item["characters"].as_u64().unwrap_or(0) as i32;
            let tokens = item["estimated_tokens"]
                .as_u64()
                .map(|t| t as i32)
                .unwrap_or_else(|| (chars / 4).max(1));
            active_rows.push(AssistItemRow {
                id: id.as_str().into(),
                index: i as i32,
                label: item["label"].as_str().unwrap_or_default().into(),
                characters: chars,
                tokens,
                preview: item["text"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect::<String>()
                    .into(),
                removable: item["removable"].as_bool().unwrap_or(true),
                excluded: false,
            });
        }
    }
    // Keep the initial full item snapshot so excluded items stay visible
    // (dimmed, with a `+` button to re-include) even after the backend drops
    // them from `preview.items` and `messages`.
    let mut snapshot = app.assist_all_items.borrow_mut();
    if excluded.is_empty() || snapshot.is_empty() {
        *snapshot = active_rows.clone();
    }
    let rows: Vec<AssistItemRow> = if snapshot.is_empty() {
        active_rows
    } else {
        snapshot
            .iter()
            .map(|item| {
                let mut row = item.clone();
                row.excluded = excluded.iter().any(|id| id == row.id.as_str());
                row
            })
            .collect()
    };
    w.set_assist_item_rows(ModelRc::new(VecModel::from(rows)));
}

fn sync_kits_and_checkpoints_extended(
    app: &App,
    ws: &Workspace,
    snapshot: &byron_studio::ProjectSnapshot,
) {
    let w = &app.window;
    w.set_kit_notebook_count(ws.notebook().notes.len() as i32);
    let bunnies = snapshot
        .threads
        .iter()
        .filter(|t| t.opened_at.is_none())
        .count() as i32;
    w.set_kit_bunny_count(bunnies);

    // Kit compare DiffRows
    let kit_diff_rows: Vec<DiffRow> = ws
        .kits()
        .diff
        .iter()
        .flatten()
        .map(|e| {
            let is_removed = e.change.eq_ignore_ascii_case("removed");
            let is_added = e.change.eq_ignore_ascii_case("added");
            DiffRow {
                field: format!("{} · {}", e.table, e.id).into(),
                before: if is_added {
                    SharedString::default()
                } else {
                    format!("{} ({})", e.id, e.change).into()
                },
                after: if is_removed {
                    SharedString::default()
                } else {
                    format!("{} ({})", e.id, e.change).into()
                },
                unchanged: false,
            }
        })
        .collect();
    w.set_diff_rows(ModelRc::new(VecModel::from(kit_diff_rows)));

    // Checkpoint pending changes parsed into DiffRows
    let mut pending_rows = Vec::new();
    if let Some(patch) = ws.checkpoints().pending.as_deref() {
        let mut current_file = String::new();
        let mut before_buf = Vec::new();
        let mut after_buf = Vec::new();
        let flush = |file: &str,
                     before: &mut Vec<String>,
                     after: &mut Vec<String>,
                     out: &mut Vec<DiffRow>| {
            if !before.is_empty() || !after.is_empty() {
                out.push(DiffRow {
                    field: if file.is_empty() {
                        "Working changes".into()
                    } else {
                        file.into()
                    },
                    before: before.join("\n").into(),
                    after: after.join("\n").into(),
                    unchanged: false,
                });
                before.clear();
                after.clear();
            }
        };
        for line in patch.lines() {
            if let Some(rest) = line.strip_prefix("diff --git ") {
                flush(
                    &current_file,
                    &mut before_buf,
                    &mut after_buf,
                    &mut pending_rows,
                );
                current_file = rest.split_whitespace().last().unwrap_or(rest).to_string();
            } else if line.starts_with("---") || line.starts_with("+++") || line.starts_with("@@") {
                continue;
            } else if let Some(rem) = line.strip_prefix('-') {
                before_buf.push(rem.to_string());
            } else if let Some(add) = line.strip_prefix('+') {
                after_buf.push(add.to_string());
            }
        }
        flush(
            &current_file,
            &mut before_buf,
            &mut after_buf,
            &mut pending_rows,
        );
    }
    w.set_pending_diff_rows(ModelRc::new(VecModel::from(pending_rows)));
}

/// Synchronize the flagship 3-pane Story Lines workspace (`Main.png`, `GofMap.png`, `GofGrid.png`)
/// and the second-screen `MapWindow`.
pub fn sync_story_lines_extended(
    app: &App,
    ws: &Workspace,
    snapshot: &byron_studio::ProjectSnapshot,
    dark: bool,
) {
    let w = &app.window;
    let lines = ws.story_lines();
    let show_planned = app.lines_show_planned.get();
    let show_offstage = app.lines_show_offstage.get();
    let scope_mode = w.get_lines_scope_mode();

    // Update thread colors to use our calibrated high-contrast palette
    let threads: Vec<MapThread> = lines
        .threads
        .iter()
        .enumerate()
        .map(|(i, t)| MapThread {
            id: t.id.as_str().into(),
            label: t.title.as_str().into(),
            color: thread_color(i, dark),
            summary: format!("{}, {}", t.title, t.status).into(),
        })
        .collect();

    // Top-level plan bands (Part I / Part II / Part III)
    let bands: Vec<MapBand> = lines
        .bands
        .iter()
        .enumerate()
        .map(|(i, b)| MapBand {
            from: b.from,
            to: b.to,
            label: b.label.as_str().into(),
            shaded: i % 2 == 0,
        })
        .collect();

    // Column chapter titles for ThreadGrid (`GofGrid.png`)
    let col_titles: Vec<SharedString> = lines
        .columns
        .iter()
        .map(|col| {
            let parts: Vec<&str> = col.chapter.split('.').collect();
            if parts.len() == 2
                && let (Ok(b), Ok(c)) = (parts[0].parse::<u16>(), parts[1].parse::<u32>())
            {
                snapshot
                    .scenes
                    .iter()
                    .find(|s| s.position.book == b && s.position.chapter == c)
                    .map(|s| s.title.as_str())
                    .unwrap_or("")
                    .into()
            } else {
                SharedString::default()
            }
        })
        .collect();

    // Writing position & kit bound
    let writing_at = lines
        .writing_position
        .as_ref()
        .map(|p| p.at)
        .unwrap_or(-1.0);
    let writing_label = lines
        .writing_position
        .as_ref()
        .map(|p| {
            let ch = p.chapter.split('.').nth(1).unwrap_or(&p.chapter);
            format!("Writing ch {ch}")
        })
        .unwrap_or_default();

    let (kit_bound, kit_bound_label, kit_after_label) = if scope_mode == "translator" {
        let bound_col = if lines.columns.len() > 2 {
            (lines.columns.len() * 2 / 3) as f32
        } else {
            writing_at.max(0.0)
        };
        let bound_ch = lines
            .columns
            .get(bound_col as usize)
            .map(|c| c.label.as_str())
            .unwrap_or("bound");
        (
            bound_col,
            format!("Kit ends after {bound_ch}"),
            "Later chapters not in this kit".to_string(),
        )
    } else if scope_mode == "reader" {
        let bound_col = writing_at;
        (
            bound_col,
            if writing_label.is_empty() {
                "Reader bound".to_string()
            } else {
                format!("Reader · {writing_label}")
            },
            "Planned chapters hidden from reader".to_string(),
        )
    } else {
        (-1.0, String::new(), String::new())
    };

    // Filter spans & beats according to show_planned / show_offstage / scope
    let max_visible_col = if kit_bound >= 0.0 {
        kit_bound
    } else {
        f32::MAX
    };
    let spans: Vec<MapSpan> = lines
        .spans
        .iter()
        .filter(|s| show_planned || s.style != "planned")
        .filter(|s| show_offstage || s.style != "offstage")
        .filter(|s| scope_mode == "author" || (s.style != "planned" && s.from <= max_visible_col))
        .map(|s| MapSpan {
            thread: s.thread as i32,
            from: s.from,
            to: s.to.min(max_visible_col + 0.6),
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
        .filter(|b| show_planned || !b.planned)
        .filter(|b| scope_mode == "author" || (!b.planned && b.at <= max_visible_col))
        .map(|b| {
            let short_text = match b.kind.as_str() {
                "raised" => "Opens here".to_string(),
                "paid" => "Paid off".to_string(),
                "dropped" => "Dropped".to_string(),
                _ if b.planned => b
                    .label
                    .split(" is planned in ")
                    .nth(1)
                    .map(|s| format!("Planned · {s}"))
                    .unwrap_or_else(|| "Planned beat".to_string()),
                _ => {
                    if let Some(s) = lines
                        .shared
                        .iter()
                        .find(|s| (s.at - b.at).abs() < 0.01 && s.threads.contains(&b.thread))
                    {
                        format!("Shared · {} threads", s.threads.len())
                    } else {
                        b.label
                            .split(" in ")
                            .nth(1)
                            .map(|s| s.split(" (").next().unwrap_or(s).to_string())
                            .unwrap_or_else(|| b.label.clone())
                    }
                }
            };
            MapBeat {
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
                text: short_text.into(),
            }
        })
        .collect();

    let shared: Vec<MapSharedScene> = lines
        .shared
        .iter()
        .filter(|s| scope_mode == "author" || s.at <= max_visible_col)
        .map(|s| {
            let short_text = if s.text.trim() == s.label.trim() || s.text.trim().is_empty() {
                format!("Shared · {} threads", s.threads.len())
            } else {
                s.text.clone()
            };
            MapSharedScene {
                id: s.id.as_str().into(),
                at: s.at,
                threads: ModelRc::new(VecModel::from(
                    s.threads.iter().map(|t| *t as i32).collect::<Vec<_>>(),
                )),
                label: s.label.as_str().into(),
                text: short_text.into(),
            }
        })
        .collect();

    // Rich map notes: place overdue/offstage pills cleanly ABOVE each span
    // (matching `Main.png` / `GofMap.png`) and "Paid · ch N" cleanly BELOW its
    // green line to the left of the writing-position rule so nothing collides.
    let mut notes = Vec::new();
    if scope_mode == "author" {
        let safe_max_at = if writing_at >= 0.0 {
            (writing_at - 1.5).max(0.5)
        } else {
            (lines.columns.len().saturating_sub(2)) as f32
        };
        let place_pill = |from: f32, to: f32, offset: f32| -> f32 {
            let raw = (from + to) / 2.0 - offset;
            let lo = from + 0.4;
            if safe_max_at >= lo {
                raw.clamp(lo, safe_max_at)
            } else {
                raw.max(lo)
            }
        };
        for s in &lines.spans {
            let span_width = s.to - s.from;
            if s.style == "overdue"
                && span_width >= 2.5
                && let Some(q) = s.chapters_quiet
                && q >= 3
            {
                let mid = place_pill(s.from, s.to, 0.5);
                notes.push(MapNote {
                    at: mid,
                    lane: s.thread as f32 - 0.34,
                    text: format!("{q} chapters, no beat").into(),
                    tone: MapTone::Warning,
                    pill: true,
                });
            } else if s.style == "offstage"
                && show_offstage
                && span_width >= 3.0
                && let Some(q) = s.chapters_quiet
                && q >= 4
            {
                let mid = place_pill(s.from, s.to, 0.4);
                notes.push(MapNote {
                    at: mid,
                    lane: s.thread as f32 - 0.34,
                    text: format!("Offstage · {q} ch").into(),
                    tone: MapTone::Purple,
                    pill: true,
                });
            }
        }
        for (i, t) in lines.threads.iter().enumerate() {
            if t.status == "paid"
                && let Some(b) = lines
                    .beats
                    .iter()
                    .find(|b| b.thread == i && b.kind == "paid")
            {
                let ch_lbl = lines
                    .columns
                    .get(b.at as usize)
                    .map(|c| c.label.as_str())
                    .unwrap_or("");
                notes.push(MapNote {
                    at: (b.at - 1.1).max(0.0),
                    lane: i as f32 + 0.34,
                    text: format!("Paid · {ch_lbl}").into(),
                    tone: MapTone::Success,
                    pill: false,
                });
            } else if t.status == "dropped"
                && let Some(b) = lines
                    .beats
                    .iter()
                    .find(|b| b.thread == i && b.kind == "dropped")
            {
                let ch_lbl = lines
                    .columns
                    .get(b.at as usize)
                    .map(|c| c.label.as_str())
                    .unwrap_or("");
                notes.push(MapNote {
                    at: (b.at - 0.6).max(0.0),
                    lane: i as f32 + 0.34,
                    text: format!("Dropped after {ch_lbl}").into(),
                    tone: MapTone::Danger,
                    pill: false,
                });
            }
        }
    }

    // Left rail thread rows (`Main.png`, `GofMap.png`)
    let thread_rows: Vec<LineThreadRow> = lines
        .threads
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let has_offstage = lines.spans.iter().any(|s| {
                s.thread == i && s.style == "offstage" && s.chapters_quiet.unwrap_or(0) >= 3
            });
            let subtitle = if t.status == "overdue" {
                t.overdue_warnings
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Overdue · needs a beat".to_string())
            } else if has_offstage && t.status == "open" {
                "Offstage · running quietly".to_string()
            } else if t.status == "paid" {
                "Paid off".to_string()
            } else if t.status == "dropped" {
                "Dropped".to_string()
            } else if t.load_bearing {
                "Open · load-bearing".to_string()
            } else {
                "Open".to_string()
            };
            LineThreadRow {
                id: t.id.as_str().into(),
                title: t.title.as_str().into(),
                status: t.status.as_str().into(),
                subtitle: subtitle.into(),
                color: thread_color(i, dark),
                overdue: t.status == "overdue",
                offstage: has_offstage && t.status == "open",
                load_bearing: t.load_bearing,
            }
        })
        .collect();

    // Unplaced ideas (bunnies) in left rail
    let unplaced: Vec<LineIdeaRow> = snapshot
        .threads
        .iter()
        .filter(|t| t.opened_at.is_none())
        .map(|t| LineIdeaRow {
            id: t.id.as_str().into(),
            title: t.title.as_str().into(),
            notes: t.notes.as_str().into(),
        })
        .collect();

    let reader_lbl = if writing_label.is_empty() {
        "Reader at current chapter".to_string()
    } else {
        format!("Reader · {}", writing_label.replace("Writing ", "at "))
    };
    let trans_lbl = if kit_bound_label.is_empty() {
        "Translator kit preview".to_string()
    } else {
        format!(
            "Translator kit · {}",
            kit_bound_label.replace("Kit ends ", "")
        )
    };

    let threads_rc = ModelRc::new(VecModel::from(threads));
    let bands_rc = ModelRc::new(VecModel::from(bands));
    let col_titles_rc = ModelRc::new(VecModel::from(col_titles));
    let spans_rc = ModelRc::new(VecModel::from(spans));
    let beats_rc = ModelRc::new(VecModel::from(beats));
    let shared_rc = ModelRc::new(VecModel::from(shared));
    let notes_rc = ModelRc::new(VecModel::from(notes));

    w.set_lines_threads(threads_rc.clone());
    w.set_lines_bands(bands_rc.clone());
    w.set_lines_column_titles(col_titles_rc.clone());
    w.set_lines_spans(spans_rc.clone());
    w.set_lines_beats(beats_rc.clone());
    w.set_lines_shared(shared_rc.clone());
    w.set_lines_notes(notes_rc.clone());
    w.set_lines_writing_position(writing_at);
    w.set_lines_writing_position_label(writing_label.as_str().into());
    w.set_lines_kit_bound(kit_bound);
    w.set_lines_kit_bound_label(kit_bound_label.into());
    w.set_lines_kit_after_label(kit_after_label.into());
    w.set_lines_thread_rows(ModelRc::new(VecModel::from(thread_rows)));
    w.set_lines_unplaced_ideas(ModelRc::new(VecModel::from(unplaced)));
    w.set_lines_reader_scope_label(reader_lbl.into());
    w.set_lines_translator_scope_label(trans_lbl.into());

    // Push enriched data into second-screen MapWindow too!
    if let Some(other) = app.lines_window.borrow().as_ref() {
        other.set_threads(threads_rc);
        other.set_bands(bands_rc);
        other.set_column_titles(col_titles_rc);
        other.set_spans(spans_rc);
        other.set_beats(beats_rc);
        other.set_shared(shared_rc);
        other.set_notes(notes_rc);
        other.set_writing_position(writing_at);
        other.set_writing_position_label(writing_label.into());
    }

    // Populate Right Inspector Rail for selected shared scene, beat, or thread
    sync_lines_inspector(app, ws, snapshot, dark);
}

pub fn sync_lines_inspector(
    app: &App,
    ws: &Workspace,
    snapshot: &byron_studio::ProjectSnapshot,
    dark: bool,
) {
    let w = &app.window;
    let lines = ws.story_lines();
    let sel_id = w.get_lines_selected();
    let sel_thread_id = w.get_lines_selected_thread();

    // Default to first shared scene or first beat so the inspector looks rich immediately!
    let effective_sel = if !sel_id.is_empty() {
        sel_id.to_string()
    } else if let Some(sh) = lines.shared.first() {
        sh.id.clone()
    } else if let Some(bt) = lines.beats.first() {
        bt.id.clone()
    } else {
        String::new()
    };

    let mut kicker = String::new();
    let mut title = String::new();
    let mut subtitle = String::new();
    let mut cards: Vec<LineDetailCard> = Vec::new();
    let mut notebook = String::new();
    let mut checker_title = String::new();
    let mut checker_body = String::new();
    let mut checker_tone = "warning";

    if let Some(sh) = lines.shared.iter().find(|s| s.id == effective_sel) {
        let ch_lbl = lines
            .columns
            .get(sh.at as usize)
            .map(|c| c.label.as_str())
            .unwrap_or("");
        kicker = format!("Shared scene · {ch_lbl}");
        title = if sh.text.is_empty() {
            sh.scene.clone()
        } else {
            sh.text.clone()
        };
        subtitle = format!("{} threads in one scene", sh.threads.len());
        for &tidx in &sh.threads {
            if let Some(tr) = lines.threads.get(tidx) {
                cards.push(LineDetailCard {
                    thread_id: tr.id.as_str().into(),
                    thread_title: tr.title.as_str().into(),
                    thread_color: thread_color(tidx, dark),
                    summary: if tr.notes.is_empty() {
                        format!("Active in {title} ({})", sh.scene)
                    } else {
                        tr.notes.clone()
                    }
                    .into(),
                    meta: format!("Status: {}", tr.status).into(),
                });
            }
        }
    } else if let Some(bt) = lines.beats.iter().find(|b| b.id == effective_sel) {
        let ch_lbl = lines
            .columns
            .get(bt.at as usize)
            .map(|c| c.label.as_str())
            .unwrap_or("");
        kicker = format!("Beat · {ch_lbl}");
        title = bt.label.clone();
        if let Some(tr) = lines.threads.get(bt.thread) {
            subtitle = tr.title.clone();
            cards.push(LineDetailCard {
                thread_id: tr.id.as_str().into(),
                thread_title: tr.title.as_str().into(),
                thread_color: thread_color(bt.thread, dark),
                summary: bt.label.as_str().into(),
                meta: if bt.planned {
                    "Planned beat · not written yet".into()
                } else {
                    format!("Status: {}", tr.status).into()
                },
            });
            if !tr.notes.is_empty() {
                notebook = tr.notes.clone();
            }
            if let Some(warn) = tr.overdue_warnings.first() {
                checker_title = "CHECKER · OVERDUE".to_string();
                checker_body = warn.clone();
                checker_tone = "warning";
            }
        }
    } else if let Some((tidx, tr)) = lines
        .threads
        .iter()
        .enumerate()
        .find(|(_, t)| t.id.as_str() == sel_thread_id.as_str())
    {
        kicker = "Thread".to_string();
        title = tr.title.clone();
        subtitle = format!("Status: {}", tr.status);
        cards.push(LineDetailCard {
            thread_id: tr.id.as_str().into(),
            thread_title: tr.title.as_str().into(),
            thread_color: thread_color(tidx, dark),
            summary: if tr.notes.is_empty() {
                "No author notes yet.".to_string()
            } else {
                tr.notes.clone()
            }
            .into(),
            meta: if tr.load_bearing {
                "Load-bearing thread".into()
            } else {
                SharedString::default()
            },
        });
        if let Some(warn) = tr.overdue_warnings.first() {
            checker_title = "CHECKER".to_string();
            checker_body = warn.clone();
            checker_tone = "warning";
        }
    }

    // If an overdue thread exists and we haven't shown a checker callout yet, surface it in `ALSO IN THIS CHAPTER`
    if checker_body.is_empty() {
        if let Some(overdue_t) = lines.threads.iter().find(|t| t.status == "overdue") {
            checker_title = "CHECKER · ATTENTION".to_string();
            checker_body = overdue_t
                .overdue_warnings
                .first()
                .cloned()
                .unwrap_or_else(|| format!("{} has gone quiet and needs a beat.", overdue_t.title));
            checker_tone = "warning";
        } else if let Some(off_span) = lines
            .spans
            .iter()
            .find(|s| s.style == "offstage" && s.chapters_quiet.unwrap_or(0) >= 3)
            && let Some(tr) = lines.threads.get(off_span.thread)
        {
            checker_title = "OFFSTAGE THREAD".to_string();
            checker_body = format!(
                "{} is running quietly offstage for {} chapters.",
                tr.title,
                off_span.chapters_quiet.unwrap_or(0)
            );
            checker_tone = "purple";
        }
    }

    if notebook.is_empty()
        && let Some(first_note) = ws.notebook().notes.first()
    {
        notebook = first_note.body.clone();
    }
    let _ = snapshot;

    w.set_lines_inspector_kicker(kicker.into());
    w.set_lines_inspector_title(title.into());
    w.set_lines_inspector_subtitle(subtitle.into());
    w.set_lines_inspector_cards(ModelRc::new(VecModel::from(cards)));
    w.set_lines_inspector_notebook(notebook.into());
    w.set_lines_inspector_checker_title(checker_title.into());
    w.set_lines_inspector_checker_body(checker_body.into());
    w.set_lines_inspector_checker_tone(checker_tone.into());
}

/// Helper: push a toast without returning its String id so match arms stay `()`.
fn toast_ok(app: &App, msg: impl Into<String>) {
    let _ = app.toasts.success(msg);
}
fn toast_info(app: &App, msg: impl Into<String>) {
    let _ = app.toasts.info(msg);
}
fn toast_err(app: &App, msg: impl Into<String>) {
    let _ = app.toasts.error(msg);
}

/// Wire all new callbacks for the overhauled Byron views.
pub fn wire_extended(app: &Rc<App>) {
    let w = &app.window;

    w.on_navigate_view(|view| {
        with_app(|app| {
            match view.as_str() {
                "checkpoints" => app.act(|ws| ws.refresh_checkpoints()),
                "returns" => {
                    app.window.set_queue_tab("returns".into());
                    app.act(|ws| ws.refresh_translator_notes());
                }
                "check" => {
                    app.act(|ws| ws.refresh_translator_notes());
                }
                "ledger" => app.act(|ws| ws.refresh_ledger()),
                "map" => app.act(|ws| ws.refresh_plan()),
                "lines" => app.act(|ws| ws.refresh_story_lines()),
                "voices" => app.act(|ws| ws.refresh_voices()),
                "notebook" => app.act(|ws| ws.refresh_notebook()),
                "assist" => app.prefill_assist(),
                "settings" => {
                    app.settings.borrow_mut().refresh();
                    app.sync();
                }
                _ => {}
            }
            app.show_view(&view);
        })
    });

    // B-11: New chapter in one action
    w.on_new_chapter(|| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("chapter_new", &serde_json::json!({}));
            match res {
                Ok(val) => {
                    app.act(|ws| ws.refresh_plan());
                    if let Some(sid) = val["scene"]
                        .as_str()
                        .or_else(|| val["scene"]["id"].as_str())
                    {
                        app.select_scene(sid);
                    }
                    app.show_view("desk");
                    app.window.invoke_focus_editor();
                    toast_ok(
                        app,
                        format!("Started chapter {}", val["chapter"].as_u64().unwrap_or(1)),
                    );
                }
                Err(err) => toast_err(app, format!("{} {}", err.message, err.next)),
            }
        })
    });

    // B-19: Finish chapter
    w.on_finish_chapter(|| {
        with_app(|app| {
            let active_ch = {
                let ws = app.workspace.borrow();
                ws.desk()
                    .active_scene
                    .as_deref()
                    .and_then(|id| ws.scenes().into_iter().find(|s| s.id == id))
                    .map(|s| (s.position.book, s.position.chapter))
            };
            let Some((book, chapter)) = active_ch else {
                toast_info(app, "Open a scene first to finish its chapter.");
                return;
            };
            let res = app.workspace.borrow_mut().run_action(
                "chapter_finish",
                &serde_json::json!({ "book": book, "chapter": chapter }),
            );
            match res {
                Ok(val) => {
                    let findings = val["continuity"]["count"].as_u64().unwrap_or(0);
                    let waiting = val["waiting_markers"].as_array().map(Vec::len).unwrap_or(0);
                    if findings == 0 && waiting == 0 {
                        toast_ok(
                            app,
                            format!("Chapter {chapter} is clear and ready to checkpoint!"),
                        );
                        app.window
                            .set_checkpoint_message(format!("Finished chapter {chapter}").into());
                        app.act(|ws| ws.refresh_checkpoints());
                        app.show_view("checkpoints");
                    } else {
                        toast_info(
                            app,
                            format!(
                                "Chapter {chapter}: {findings} findings, {waiting} waiting markers."
                            ),
                        );
                        app.window.set_queue_tab("all".into());
                        app.show_view("check");
                    }
                }
                Err(err) => toast_err(app, format!("{} {}", err.message, err.next)),
            }
        })
    });

    w.on_record_quick_checkpoint(|| {
        with_app(|app| {
            let msg = format!("Checkpoint — {}", app.window.get_active_title());
            let res = app.workspace.borrow_mut().checkpoint(&msg);
            match res {
                Ok(()) => toast_ok(app, "Checkpoint recorded."),
                Err(e) => toast_err(app, e),
            }
            app.sync();
        })
    });

    // B-13: Discard recovered draft on another scene
    w.on_discard_waiting_draft(|id| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().discard_waiting_draft(&id);
            match res {
                Ok(_) => toast_info(app, "Discarded recovered draft."),
                Err(e) => toast_err(app, e),
            }
            app.sync();
        })
    });

    // B-14: Caret moved in editor -> refresh caret-level canon & offers
    w.on_caret_moved(|offset| {
        with_app(|app| {
            let off = offset.max(0) as usize;
            if app.caret_offset.replace(off) != off {
                let ws = app.workspace.borrow();
                if let Some(snap) = ws.snapshot() {
                    sync_here_extended(app, &ws, snap);
                }
            }
        })
    });

    w.on_accept_alias_offer(|name, entity_id| {
        with_app(|app| {
            let at = app.window.get_here_at();
            let res = app.workspace.borrow_mut().run_action(
                "alias_link",
                &serde_json::json!({
                    "entity": entity_id.as_str(),
                    "name": name.as_str(),
                    "known_from": at.as_str(),
                }),
            );
            match res {
                Ok(_) => toast_ok(app, format!("Linked alias “{name}”.")),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });

    w.on_ignore_alias_offer(|name| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "alias_ignore",
                &serde_json::json!({ "name": name.as_str() }),
            );
            match res {
                Ok(_) => toast_info(app, format!("Ignored “{name}”.")),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });

    // B-15: One-click undoable early-reveal fix
    w.on_apply_early_name_fix(|start, end, replacement| {
        with_app(|app| {
            app.window
                .invoke_replace_editor_range(start, end, replacement.clone());
            toast_ok(
                app,
                format!("Replaced with “{replacement}” (Ctrl+Z to undo)."),
            );
        })
    });

    w.on_open_alias_in_canon(|entity_id| {
        with_app(|app| {
            app.window.set_canon_mode("author".into());
            app.window.set_canon_tab("aliases".into());
            if !entity_id.is_empty() {
                app.window.set_alias_entity(entity_id);
            }
            app.show_view("canon");
        })
    });

    // B-16 / B-18 delete marker / note
    w.on_delete_marker(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("marker_delete", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => toast_info(app, "Marker removed."),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });

    w.on_delete_note(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("note_delete", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_notebook());
                    toast_info(app, "Note removed.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // B-17 quick intention -> create leaf plan node covering active scene
    w.on_save_quick_intention(|text| {
        with_app(|app| {
            let pos = app.window.get_active_position();
            let title = app.window.get_active_title();
            let res = app.workspace.borrow_mut().run_action(
                "plan_record",
                &serde_json::json!({
                    "label": if title.is_empty() { pos.as_str() } else { title.as_str() },
                    "from": pos.as_str(),
                    "until": pos.as_str(),
                    "summary": text.as_str(),
                    "status": "drafted",
                }),
            );
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_ok(app, "Added plan intention for this scene.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Story Lines interactive controls
    w.on_lines_thread_selected(|_id| {
        with_app(|app| {
            let ws = app.workspace.borrow();
            if let Some(snap) = ws.snapshot() {
                let dark = app.window.global::<crate::Theme>().get_dark();
                sync_lines_inspector(app, &ws, snap, dark);
            }
        })
    });
    w.on_lines_scope_changed(|_mode| with_app(App::sync));
    w.on_lines_arrange_changed(|_mode| with_app(App::sync));
    w.on_lines_filters_changed(|show_planned, show_offstage| {
        with_app(|app| {
            app.lines_show_planned.set(show_planned);
            app.lines_show_offstage.set(show_offstage);
            app.sync();
        })
    });
    w.on_lines_place_idea(|idea_id, column| {
        with_app(|app| {
            let pos = {
                let ws = app.workspace.borrow();
                ws.story_lines()
                    .columns
                    .get(column.max(0) as usize)
                    .map(|c| format!("{}.1", c.chapter))
                    .unwrap_or_else(|| "1.1.1".to_string())
            };
            let res = app
                .workspace
                .borrow_mut()
                .promote_thread(&idea_id, &pos, "");
            match res {
                Ok(()) => {
                    app.act(|ws| {
                        ws.refresh_ledger();
                        ws.refresh_story_lines();
                    });
                    toast_ok(app, format!("Opened idea as a thread at {pos}."));
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Canon extended actions
    w.on_delete_entity(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("entity_delete", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => {
                    app.window.set_entity_edit_id(SharedString::default());
                    toast_info(app, "Entity deleted.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });
    w.on_delete_fact(|id| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "canon_delete_fact",
                &serde_json::json!({ "id": id.as_str() }),
            );
            match res {
                Ok(_) => toast_info(app, "Fact removed."),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });
    w.on_mark_fact_authored(|id| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "canon_set_provenance",
                &serde_json::json!({ "fact": id.as_str(), "provenance": "author", "confidence": "asserted" }),
            );
            match res {
                Ok(_) => toast_ok(app, "Fact asserted as authored canon."),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });
    w.on_delete_alias(|index| {
        with_app(|app| {
            let target = app
                .workspace
                .borrow()
                .snapshot()
                .and_then(|s| s.aliases.get(index.max(0) as usize).cloned());
            let Some(al) = target else { return };
            let res = app.workspace.borrow_mut().run_action(
                "alias_delete",
                &serde_json::json!({ "entity": al.entity.as_str(), "name": al.name.as_str() }),
            );
            match res {
                Ok(_) => toast_info(app, format!("Removed alias “{}”.", al.name)),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
            app.sync();
        })
    });
    w.on_scrub_position(|idx| {
        with_app(|app| {
            let positions = app.window.get_scrubber_positions();
            if let Some(pos) = positions.row_data(idx.max(0) as usize) {
                app.window.set_preview_position(pos.clone());
                let _ = app.workspace.borrow_mut().preview_reader_at(&pos);
                app.sync();
            }
        })
    });
    w.on_open_bound_in_kits(|pos| {
        with_app(|app| {
            app.window.set_kit_bound_mode("exact".into());
            app.window.set_kit_upto(format!("{pos}.0").into());
            app.window.set_kits_tab("export".into());
            app.sync();
            app.show_view("kits");
        })
    });
    w.on_open_kit_bound_in_canon(|| {
        with_app(|app| {
            let pos = match app.window.get_kit_bound_mode().as_str() {
                "chapter" => format!("1.{}.1", app.window.get_kit_bound_chapter().trim()),
                "exact" => app
                    .window
                    .get_kit_upto()
                    .split('.')
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("."),
                _ => {
                    let sid = app.window.get_kit_bound_scene();
                    app.workspace
                        .borrow()
                        .scenes()
                        .into_iter()
                        .find(|s| s.id == sid.as_str())
                        .map(|s| s.position.to_string())
                        .unwrap_or_else(|| "1.1.1".to_string())
                }
            };
            app.window.set_canon_mode("reader".into());
            app.window.set_preview_position(pos.as_str().into());
            let _ = app.workspace.borrow_mut().preview_reader_at(&pos);
            app.sync();
            app.show_view("canon");
        })
    });

    // B-25 Backfill
    w.on_run_backfill_plan(|| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("backfill_plan", &serde_json::json!({}));
            match res {
                Ok(val) => {
                    app.window.set_backfill_status(
                        serde_json::to_string_pretty(&val)
                            .unwrap_or_default()
                            .into(),
                    );
                }
                Err(e) => app
                    .window
                    .set_backfill_status(format!("{} {}", e.message, e.next).into()),
            }
        })
    });
    w.on_run_backfill_step(|start, max_ch| {
        with_app(|app| {
            let s = start.trim().parse::<u64>().unwrap_or(1);
            let m = max_ch.trim().parse::<u64>().unwrap_or(1);
            let res = app.workspace.borrow_mut().run_action(
                "backfill_step",
                &serde_json::json!({ "start_chapter": s, "max_chapters": m }),
            );
            match res {
                Ok(val) => {
                    app.window.set_backfill_status(
                        serde_json::to_string_pretty(&val)
                            .unwrap_or_default()
                            .into(),
                    );
                    app.sync();
                }
                Err(e) => app
                    .window
                    .set_backfill_status(format!("{} {}", e.message, e.next).into()),
            }
        })
    });

    // Ledger orphan marker linking
    w.on_link_orphan_marker(|mid, tid| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "marker_edit",
                &serde_json::json!({ "id": mid.as_str(), "thread": tid.as_str() }),
            );
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_ledger());
                    toast_ok(app, "Linked marker to thread.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Map / Plan Tree actions (B-08, #71)
    w.on_delete_plan_node(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("plan_delete", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_info(app, "Plan node deleted.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_open_plan_on_desk(|id| {
        with_app(|app| {
            let scene_id = {
                let ws = app.workspace.borrow();
                ws.plan()
                    .nodes
                    .iter()
                    .find(|n| n.id == id.as_str())
                    .and_then(|n| {
                        ws.scenes()
                            .into_iter()
                            .find(|s| s.position.to_string() == n.from)
                            .map(|s| s.id.clone())
                    })
            };
            match scene_id {
                Some(sid) => app.select_scene(&sid),
                None => toast_info(
                    app,
                    "No scene exists at that plan node's starting position yet.",
                ),
            }
        })
    });
    w.on_expand_plan_node(|id| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "plan_expand",
                &serde_json::json!({ "id": id.as_str(), "parts": 3 }),
            );
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_ok(app, "Expanded plan node into child beats.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_collapse_plan_node(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("plan_collapse", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_info(app, "Collapsed child beats into parent summary.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_synopsise_plan_node(|id| {
        with_app(|app| {
            let res = app
                .workspace
                .borrow_mut()
                .run_action("plan_synopsise", &serde_json::json!({ "id": id.as_str() }));
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_ok(app, "Generated reveal-gated reader synopsis.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_apply_plan_template(|template, chapters| {
        with_app(|app| {
            let ch = chapters.trim().parse::<u64>().unwrap_or(12);
            let res = app.workspace.borrow_mut().run_action(
                "plan_apply_template",
                &serde_json::json!({ "template": template.as_str(), "chapters": ch }),
            );
            match res {
                Ok(_) => {
                    app.act(|ws| ws.refresh_plan());
                    toast_ok(app, "Applied story-method template to Map.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Queue & Checker Rules (B-35, B-36)
    w.on_apply_finding_fix(|id| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "checker_apply_fix",
                &serde_json::json!({ "finding": id.as_str() }),
            );
            match res {
                Ok(_) => {
                    let _ = app.workspace.borrow_mut().run_check();
                    app.sync();
                    toast_ok(app, "Applied suggested fix.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_open_position(|pos| {
        with_app(|app| {
            let sid = app
                .workspace
                .borrow()
                .scenes()
                .into_iter()
                .find(|s| s.position.to_string() == pos.as_str())
                .map(|s| s.id.clone());
            match sid {
                Some(id) => app.select_scene(&id),
                None => toast_info(app, format!("No scene at {pos}.")),
            }
        })
    });
    w.on_toggle_checker_rule(|rule_id, enabled| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "checker_set_rule",
                &serde_json::json!({ "rule": rule_id.as_str(), "enabled": enabled }),
            );
            if let Err(e) = res {
                toast_err(app, format!("{} {}", e.message, e.next));
            }
            app.sync();
        })
    });
    w.on_act_on_queue(|kind, id, action| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "queue_act",
                &serde_json::json!({
                    "kind": kind.as_str(),
                    "id": id.as_str(),
                    "action": action.as_str(),
                }),
            );
            match res {
                Ok(_) => {
                    app.act(|ws| {
                        let _ = ws.run_check();
                        ws.refresh_translator_notes();
                    });
                    toast_ok(app, "Queue item updated.");
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Voice Phases SillyTavern Card Import / Export (B-07)
    w.on_browse_card_import(|| {
        with_app(|app| {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Choose a SillyTavern character card")
                .add_filter("Character Card", &["png", "json"])
                .pick_file()
            {
                app.window
                    .set_card_import_path(file.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_browse_card_export(|| {
        with_app(|app| {
            if let Some(file) = rfd::FileDialog::new()
                .set_title("Export SillyTavern character card")
                .add_filter("Character Card", &["json", "png"])
                .save_file()
            {
                app.window
                    .set_card_export_path(file.to_string_lossy().as_ref().into());
            }
        })
    });
    w.on_import_voice_card(|path, entity, from| {
        with_app(|app| {
            let trimmed = path.trim();
            let mut args = serde_json::json!({ "path": trimmed });
            if !entity.is_empty() {
                args["entity"] = serde_json::json!(entity.as_str());
                // Distinct label per imported card file so two cards imported
                // for the same character at the same start do not collide on
                // the default label and overwrite each other.
                if let Some(stem) = std::path::Path::new(trimmed)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    args["label"] = serde_json::json!(stem);
                }
            }
            if !from.is_empty() {
                args["from"] = serde_json::json!(from.as_str());
            }
            let res = app
                .workspace
                .borrow_mut()
                .run_action("voice_phase_import_card", &args);
            match res {
                Ok(_) => {
                    app.window
                        .set_card_message("Character card imported.".into());
                    app.act(|ws| ws.refresh_voices());
                }
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });
    w.on_export_voice_card(|phase_id, out_path| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "card_export",
                &serde_json::json!({ "phase": phase_id.as_str(), "out": out_path.trim() }),
            );
            match res {
                Ok(_) => app
                    .window
                    .set_card_message(format!("Exported card to {}.", out_path.trim()).into()),
                Err(e) => toast_err(app, format!("{} {}", e.message, e.next)),
            }
        })
    });

    // Assist per-item exclude toggle (B-38) — passes stable item IDs as a
    // comma-separated string so `apply_exclusions` drops them from both preview
    // and the approved request payload sent to the model.
    w.on_assist_toggle_exclude(|item_id| {
        with_app(|app| {
            let id = item_id.to_string();
            if id.is_empty() {
                return;
            }
            {
                let mut ex = app.assist_excluded.borrow_mut();
                if let Some(pos) = ex.iter().position(|x| x == &id) {
                    ex.remove(pos);
                } else {
                    ex.push(id);
                }
            }
            let op = app.window.get_assist_operation();
            let q = app.window.get_assist_question();
            let at = app.window.get_assist_at();
            let excl: Vec<String> = app.assist_excluded.borrow().clone();
            let args = build_assist_args(app, &op, &q, &at, &excl);
            if let Err(err) = app.workspace.borrow_mut().assist_preview(&op, args) {
                toast_err(app, format!("{} {}", err.message, err.next));
            }
            app.sync();
        })
    });

    // Interchange formats (Scrivener, DOCX, Fountain, yWriter, Plottr, Manuskript, Lorebook)
    w.on_import_format(|kind, path, dry_run| {
        with_app(|app| {
            let action_name = match kind.as_str() {
                "scrivener" => "scrivener_import",
                "docx" => "docx_import",
                "fountain" => "fountain_import",
                "ywriter" => "ywriter_import",
                "plottr" => "plottr_import",
                "manuskript" => "manuskript_import",
                "lorebook" => "lorebook_import",
                _ => return,
            };
            let res = app.workspace.borrow_mut().run_action(
                action_name,
                &serde_json::json!({ "path": path.trim(), "dry_run": dry_run }),
            );
            match res {
                Ok(val) => {
                    let prefix = if dry_run { "Preview" } else { "Imported" };
                    app.window
                        .set_kit_message(format!("{prefix} ({kind}): {}", val["changed"]).into());
                    app.window.set_kit_error(SharedString::default());
                    app.sync();
                }
                Err(e) => {
                    app.window
                        .set_kit_error(format!("{} {}", e.message, e.next).into());
                }
            }
        })
    });

    // Obsidian Interop (#7)
    w.on_obsidian_export(|scope, upto, out, dry_run| {
        with_app(|app| {
            let mut args = serde_json::json!({
                "out": out.trim(),
                "scope": scope.as_str(),
                "dry_run": dry_run,
            });
            if scope != "author" && !upto.trim().is_empty() {
                args["upto"] = serde_json::json!(upto.trim());
            }
            let res = app
                .workspace
                .borrow_mut()
                .run_action("obsidian_export", &args);
            match res {
                Ok(val) => {
                    let prefix = if dry_run {
                        "Preview"
                    } else {
                        "Exported Obsidian vault"
                    };
                    app.window.set_kit_message(
                        format!("{prefix} to {} ({})", out.trim(), val["changed"]).into(),
                    );
                    app.window.set_kit_error(SharedString::default());
                }
                Err(e) => app
                    .window
                    .set_kit_error(format!("{} {}", e.message, e.next).into()),
            }
        })
    });
    w.on_obsidian_import(|path, dry_run| {
        with_app(|app| {
            let res = app.workspace.borrow_mut().run_action(
                "obsidian_import",
                &serde_json::json!({ "path": path.trim(), "dry_run": dry_run }),
            );
            match res {
                Ok(val) => {
                    let prefix = if dry_run {
                        "Preview"
                    } else {
                        "Imported Obsidian vault"
                    };
                    app.window.set_kit_message(
                        format!("{prefix} from {} ({})", path.trim(), val["changed"]).into(),
                    );
                    app.window.set_kit_error(SharedString::default());
                    app.sync();
                }
                Err(e) => app
                    .window
                    .set_kit_error(format!("{} {}", e.message, e.next).into()),
            }
        })
    });

    // Editor font size setting
    w.on_choose_editor_font_size(|size| {
        with_app(|app| {
            if let Ok(px) = size.trim().parse::<f32>() {
                app.window.set_editor_font_size(px.clamp(12.0, 24.0));
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::studio_conflict_value_summary;
    use serde_json::json;

    #[test]
    fn studio_conflict_values_are_readable() {
        let fact = json!({"predicate": "knows", "object": {"literal": "the tide"}});
        assert_eq!(
            studio_conflict_value_summary("fact", &fact),
            "knows the tide"
        );
        let entity = json!({"canonical": "Mira", "notes": ""});
        assert_eq!(studio_conflict_value_summary("entity", &entity), "Mira");
        let marker = json!({"kind": "foreshadow", "note": null});
        assert_eq!(
            studio_conflict_value_summary("marker", &marker),
            "foreshadow"
        );
    }
}

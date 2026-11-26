//! `--screenshots <out-dir>`: deterministic visual verification harness.
//!
//! Creates a rich isolated synthetic project ("The Drowned Bell") inside
//! `<out-dir>/_scratch`, NEVER touching real user data, and renders crisp PNGs
//! at 1440×900 (Dark + Light) and 1024×700 (Narrow) across every Byron screen.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, LogicalSize, Timer, TimerMode};
use tools_frontend_slint::{ShellWindow, ThemeName};

use crate::App;

struct Shot {
    name: &'static str,
    dark: bool,
    width: f32,
    height: f32,
    setup: fn(&App),
}

fn seed_drowned_bell(app: &App, scratch_dir: &Path) -> Result<(), String> {
    let proj = scratch_dir.join("drowned-bell.byron");
    if proj.exists() {
        let _ = std::fs::remove_dir_all(&proj);
    }
    let mut ws = app.workspace.borrow_mut();
    ws.create_project(&proj.to_string_lossy(), "The Drowned Bell", "original")?;

    // Entities matching `Main.png` & `B-14..B-35`
    let mara = ws.save_entity(
        None,
        byron_studio::EntityKind::Character,
        "Mara Venn",
        "Harbour inspector",
    )?;
    let ilse = ws.save_entity(
        None,
        byron_studio::EntityKind::Character,
        "Ilse Marr",
        "Salt Office clerk",
    )?;
    let hale = ws.save_entity(
        None,
        byron_studio::EntityKind::Character,
        "Teodor Hale",
        "Former pilot of the Corran",
    )?;
    let corran = ws.save_entity(
        None,
        byron_studio::EntityKind::Object,
        "The Corran",
        "Sunken salvage schooner",
    )?;

    // Scenes across chapters 1..16 (12 chapters so Part I/II/III bands have generous room!)
    let scenes: &[(u32, u16, &str, &str)] = &[
        (
            1,
            1,
            "Harbour Fog",
            "Mara Venn watched the tide turn beyond the breakwater while the harbour bell sat silent.",
        ),
        (
            2,
            1,
            "Low Tide Watch",
            "By the stone pier, Mara logged the evening vessels arriving through the mist.",
        ),
        (
            3,
            1,
            "The Tide Clock",
            "In the upper hall, the tide clock hands had stopped at a quarter past. The old pilot stood by the rail.",
        ),
        (
            5,
            1,
            "Drydock Ledger",
            "Three pages had been torn from the winter salvage ledger before the clerk arrived.",
        ),
        (
            6,
            1,
            "Salt and Manifest",
            "Ilse Marr copied the cargo lists while Mara checked the harbour vote rolls.",
        ),
        (
            8,
            1,
            "Gull Reef Chart",
            "Soundings off Gull Reef showed a hull resting ten fathoms below the buoy.",
        ),
        (
            9,
            2,
            "The Manifest Name",
            "Ilse read the name off the salvage manifest: Teodor Hale, once master of the Corran.",
        ),
        (
            11,
            1,
            "Bell Tower Steps",
            "Cold iron echoed underfoot as Mara climbed to inspect the striker chain.",
        ),
        (
            12,
            1,
            "The Salt Office",
            "Mara ran a finger down the salvage ledger until she found the Corran's hull number. Ilse covered for her in front of the harbourmaster.",
        ),
        (
            14,
            1,
            "Night Ferry",
            "Lanterns swung across the sound while the yard council argued behind closed doors.",
        ),
        (
            15,
            1,
            "Harbour Vote",
            "Ilse cast the deciding vote to close the yard. After the vote, she dropped Miss Venn and called her Mara.",
        ),
        (
            16,
            2,
            "Low Water at the Bell Loft",
            "Mara climbed the bell loft at low water, the ledger key cold in her pocket. Ilse was already there.\n\n\"You voted to close the yard,\" Mara said. \"Hale never would have.\"\n\nThe harbourmaster's clerk did not look up from the tide chart.",
        ),
    ];
    for &(ch, sc, title, text) in scenes {
        ws.create_scene(title, ch, sc)?;
        let sid = ws
            .scenes()
            .into_iter()
            .find(|s| s.title == title)
            .map(|s| s.id.clone())
            .ok_or_else(|| format!("missing scene {title}"))?;
        ws.open_scene(&sid);
        ws.edit(text);
        ws.save();
    }

    // Aliases (B-14, B-21) including expired alias "the old pilot" until 1.9.2!
    let _ = ws.record_alias_until(&mara, "Mara", "1.1.1", "", "first name");
    let _ = ws.record_alias_until(&ilse, "Ilse", "1.1.1", "", "first name");
    let _ = ws.record_alias_until(&ilse, "Miss Marr", "1.1.1", "", "formal");
    let _ = ws.record_alias_until(&hale, "the old pilot", "1.3.1", "1.9.2", "epithet");
    let _ = ws.record_alias_until(&hale, "Hale", "1.9.2", "", "surname");
    let _ = ws.record_alias_until(&hale, "Captain Hale", "1.9.2", "", "title, formal");

    // Facts (B-20, B-14 true-here + later spoilers!)
    let fact_corran = ws.save_fact(&byron_app::workspace::FactInput {
        id: None,
        subject: hale.clone(),
        predicate: "captained".into(),
        object: corran.clone(),
        object_is_entity: true,
        true_from: "1.1.1".into(),
        true_until: String::new(),
        revealed_at: "1.9.2".into(),
        note: "Ch 9 sc 2: his name on the salvage manifest".into(),
        imported_from: Some("The Drowned Bell, book 1".into()),
        confidence: "asserted".into(),
        known_by: Some(vec![ilse.clone(), hale.clone()]),
        when: Some("the flood year".into()),
    })?;
    let _ = ws.save_fact(&byron_app::workspace::FactInput {
        id: None,
        subject: ilse.clone(),
        predicate: "works at".into(),
        object: "the Salt Office".into(),
        object_is_entity: false,
        true_from: "1.1.1".into(),
        true_until: String::new(),
        revealed_at: "1.6.1".into(),
        note: String::new(),
        imported_from: None,
        confidence: "asserted".into(),
        known_by: Some(vec![mara.clone()]),
        when: None,
    });
    let fact_sank = ws.save_fact(&byron_app::workspace::FactInput {
        id: None,
        subject: ilse.clone(),
        predicate: "sank".into(),
        object: corran.clone(),
        object_is_entity: true,
        true_from: "1.1.1".into(),
        true_until: String::new(),
        revealed_at: "1.22.1".into(),
        note: "Late reveal — withheld from kits through ch 16".into(),
        imported_from: None,
        confidence: "asserted".into(),
        known_by: Some(vec![ilse.clone()]),
        when: None,
    })?;
    let _ = ws.save_fact(&byron_app::workspace::FactInput {
        id: None,
        subject: ilse.clone(),
        predicate: "kept".into(),
        object: "a second ledger".into(),
        object_is_entity: false,
        true_from: "1.1.1".into(),
        true_until: String::new(),
        revealed_at: "1.21.1".into(),
        note: String::new(),
        imported_from: None,
        confidence: "proposed".into(),
        known_by: None,
        when: None,
    });

    // Threads & Unplaced Ideas (`Main.png`, B-29, B-30)
    let _ = ws.catch_idea(
        "Who sank the Corran",
        "Mara finds the Corran's hull number in the salvage ledger.",
    );
    let _ = ws.catch_idea(
        "Mara & Ilse",
        "Ilse covers for Mara in front of the harbourmaster.",
    );
    let _ = ws.catch_idea("The tide clock", "Stopped the hour the Corran sank.");
    let _ = ws.catch_idea("Harbour vote", "Decides whether the old shipyard closes.");
    let _ = ws.catch_idea(
        "The ledger key",
        "Cold in Mara's pocket; opens the Salt Office strongbox.",
    );
    let _ = ws.catch_idea(
        "The bell rings on its own",
        "What if the bell rings on its own the night of the vote?",
    );
    let _ = ws.catch_idea("A second ledger in Ilse's hand", "Who kept it, and why?");
    ws.refresh_ledger();

    let find_thread = |ws: &byron_app::workspace::Workspace, title: &str| {
        ws.ledger()
            .threads
            .iter()
            .find(|t| t.title == title)
            .map(|t| t.id.clone())
    };
    let t_corran = find_thread(&ws, "Who sank the Corran").unwrap_or_default();
    let t_mara = find_thread(&ws, "Mara & Ilse").unwrap_or_default();
    let t_clock = find_thread(&ws, "The tide clock").unwrap_or_default();
    let t_vote = find_thread(&ws, "Harbour vote").unwrap_or_default();
    let t_key = find_thread(&ws, "The ledger key").unwrap_or_default();

    let _ = ws.promote_thread(&t_corran, "1.1.1", "8");
    let _ = ws.promote_thread(&t_mara, "1.1.1", "8");
    let _ = ws.promote_thread(&t_clock, "1.3.1", "4");
    let _ = ws.promote_thread(&t_vote, "1.6.1", "8");
    let _ = ws.promote_thread(&t_key, "1.12.1", "6");
    let _ = ws.pay_thread(&t_vote, "1.15.1");

    // Link entities to threads & mark load-bearing
    let _ = ws.edit_thread(
        &t_corran,
        &byron_app::workspace::ThreadEdit {
            title: "Who sank the Corran".into(),
            notes: "Mara finds the Corran's hull number in the salvage ledger.".into(),
            opened_at: "1.1.1".into(),
            max_gap: "8".into(),
            load_bearing: true,
            entities: vec![mara.clone(), hale.clone(), corran.clone()],
        },
    );
    let _ = ws.edit_thread(
        &t_mara,
        &byron_app::workspace::ThreadEdit {
            title: "Mara & Ilse".into(),
            notes: "Ilse covers for her in front of the harbourmaster.".into(),
            opened_at: "1.1.1".into(),
            max_gap: "8".into(),
            load_bearing: true,
            entities: vec![mara.clone(), ilse.clone()],
        },
    );

    // Markers creating a Shared Scene at ch 12 ("The Salt Office") + marker at ch 16
    if let Some(s12) = ws
        .scenes()
        .into_iter()
        .find(|s| s.title == "The Salt Office")
        .map(|s| s.id.clone())
    {
        ws.open_scene(&s12);
        let _ = ws.mark_selection_linked(
            0,
            48,
            "foreshadow",
            "Corran's hull number in ledger",
            Some(&t_corran),
            Some(&fact_corran),
        );
        let _ = ws.mark_selection_linked(
            60,
            108,
            "payoff",
            "Ilse covers for Mara",
            Some(&t_mara),
            None,
        );
    }
    if let Some(s16) = ws
        .scenes()
        .into_iter()
        .find(|s| s.title == "Low Water at the Bell Loft")
        .map(|s| s.id.clone())
    {
        ws.open_scene(&s16);
        let _ = ws.mark_selection_linked(
            42,
            74,
            "foreshadow",
            "She does not know yet what it opens.",
            Some(&t_key),
            None,
        );
    }

    // Plan tree with Parts I–III + Ch 16 leaf covering 1.16.2 (`Main.png`, `B-17`, `B-32`)
    let _part1 = ws
        .save_plan_node(&byron_app::workspace::PlanInput {
            id: None,
            label: "Part I · The Drowned Bell".into(),
            parent: String::new(),
            from: "1.1.1".into(),
            until: "1.9.1".into(),
            summary: "Mara finds the Corran's hull number and learns Hale's name.".into(),
            synopsis: String::new(),
            status: "written".into(),
            threads: vec![t_corran.clone()],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
        })
        .unwrap_or_default();
    let part2 = ws
        .save_plan_node(&byron_app::workspace::PlanInput {
            id: None,
            label: "Part II · Salt and Paper".into(),
            parent: String::new(),
            from: "1.9.2".into(),
            until: "1.17.0".into(),
            summary: "Mara learns the shipyard vote was never the point.".into(),
            synopsis: String::new(),
            status: "drafted".into(),
            threads: vec![t_mara.clone(), t_corran.clone()],
            facts_to_establish: vec![fact_corran.clone()],
            facts_to_plant: vec![],
        })
        .unwrap_or_default();
    let _ = ws.save_plan_node(&byron_app::workspace::PlanInput {
        id: None,
        label: "16.2 · Bell Loft".into(),
        parent: part2,
        from: "1.16.1".into(),
        until: "1.16.9".into(),
        summary: "Mara confronts Ilse about the harbour vote; Ilse deflects to Hale.".into(),
        synopsis: String::new(),
        status: "drafted".into(),
        threads: vec![t_mara.clone(), t_key.clone()],
        facts_to_establish: vec![fact_corran],
        facts_to_plant: vec![fact_sank],
    });
    let _ = ws.save_plan_node(&byron_app::workspace::PlanInput {
        id: None,
        label: "Part III · Planned".into(),
        parent: String::new(),
        from: "1.17.1".into(),
        until: String::new(),
        summary: "The strongbox, the second ledger, and the truth about Ilse.".into(),
        synopsis: String::new(),
        status: "planned".into(),
        threads: vec![t_key],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
    });

    // Voice Phases (B-34)
    let _ = ws.save_voice_phase(&byron_app::workspace::PhaseInput {
        id: None,
        entity: ilse.clone(),
        label: "Clerk's deference".into(),
        from: "1.1.1".into(),
        until: "1.15.1".into(),
        description: "Salt Office clerk, measured and formal.".into(),
        personality: "Defers to Mara as Miss Venn; careful with official records.".into(),
        scenario: String::new(),
        mes_example: String::new(),
        examples_from_prose: false,
    });
    let _ = ws.save_voice_phase(&byron_app::workspace::PhaseInput {
        id: None,
        entity: ilse,
        label: "After the vote".into(),
        from: "1.15.1".into(),
        until: String::new(),
        description: "Salt Office clerk, 30s. Sure of the vote, unsure of everything else.".into(),
        personality: "Clipped. Answers with questions. Drops Miss Venn for Mara.".into(),
        scenario: String::new(),
        mes_example: "\"I voted the way the harbour needed.\"".into(),
        examples_from_prose: true,
    });

    // Notebook entries (B-18)
    let _ = ws.jot_note("Ilse writes left-handed in the second ledger.");
    let _ = ws.jot_note("What if the bell rings on its own the night of the vote?");

    // Checkpoint & continuity check
    let _ = ws.checkpoint("Drafted through chapter 16 — the bell loft");
    let _ = ws.run_check();
    let _ = ws.preview_reader_at("1.9.2");
    ws.refresh_plan();
    if let Some(s16) = ws
        .scenes()
        .into_iter()
        .find(|s| s.title == "Low Water at the Bell Loft")
        .map(|s| s.id.clone())
    {
        ws.open_scene(&s16);
    }
    ws.refresh_story_lines();
    ws.refresh_voices();
    ws.refresh_ledger();
    ws.refresh_notebook();
    ws.refresh_checkpoints();

    Ok(())
}

fn save_png(app: &App, path: &Path) -> Result<(), String> {
    let buffer = app
        .window
        .window()
        .take_snapshot()
        .map_err(|e| format!("snapshot failed: {e}"))?;
    let file =
        std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(file, buffer.width(), buffer.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("png header: {e}"))?;
    writer
        .write_image_data(buffer.as_bytes())
        .map_err(|e| format!("png write: {e}"))?;
    Ok(())
}

pub fn run(app: Rc<App>, out_dir: String, outcome: Rc<RefCell<Option<bool>>>) {
    let out = PathBuf::from(&out_dir);
    let scratch = out.join("_scratch");
    let _ = std::fs::create_dir_all(&scratch);

    let shots: Vec<Shot> = vec![
        Shot {
            name: "desk-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("desk".into());
                app.sync();
            },
        },
        Shot {
            name: "desk-light-1440",
            dark: false,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("desk".into());
                app.sync();
            },
        },
        Shot {
            name: "desk-dark-1024",
            dark: true,
            width: 1024.0,
            height: 700.0,
            setup: |app| {
                app.window.set_view("desk".into());
                app.sync();
            },
        },
        Shot {
            name: "dashboard-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("dashboard".into());
                app.sync();
            },
        },
        Shot {
            name: "storylines-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_lines_table(false);
                app.window.set_view("lines".into());
                app.sync();
            },
        },
        Shot {
            name: "storylines-light-1440",
            dark: false,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_lines_table(false);
                app.window.set_view("lines".into());
                app.sync();
            },
        },
        Shot {
            name: "storylines-dark-1024",
            dark: true,
            width: 1024.0,
            height: 700.0,
            setup: |app| {
                app.window.set_lines_table(false);
                app.window.set_view("lines".into());
                app.sync();
            },
        },
        Shot {
            name: "storylines-grid-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_lines_table(true);
                app.window.set_view("lines".into());
                app.sync();
            },
        },
        Shot {
            name: "canon-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_canon_mode("author".into());
                app.window.set_canon_tab("facts".into());
                app.window.set_view("canon".into());
                app.sync();
            },
        },
        Shot {
            name: "canon-reader-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_canon_mode("reader".into());
                app.window.set_view("canon".into());
                app.sync();
            },
        },
        Shot {
            name: "ledger-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("ledger".into());
                app.sync();
            },
        },
        Shot {
            name: "map-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("map".into());
                app.sync();
            },
        },
        Shot {
            name: "queue-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_queue_tab("findings".into());
                app.window.set_view("check".into());
                app.sync();
            },
        },
        Shot {
            name: "assist-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("assist".into());
                app.sync();
            },
        },
        Shot {
            name: "kits-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_kits_tab("export".into());
                app.window.set_view("kits".into());
                app.sync();
            },
        },
        Shot {
            name: "kits-obsidian-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_kits_tab("obsidian".into());
                app.window.set_view("kits".into());
                app.sync();
            },
        },
        Shot {
            name: "voices-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("voices".into());
                app.sync();
            },
        },
        Shot {
            name: "checkpoints-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("checkpoints".into());
                app.sync();
            },
        },
        Shot {
            name: "settings-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                app.window.set_view("settings".into());
                app.sync();
            },
        },
        Shot {
            name: "launcher-dark-1440",
            dark: true,
            width: 1440.0,
            height: 900.0,
            setup: |app| {
                let _ = app.workspace.borrow_mut().close_project();
                app.sync();
            },
        },
    ];

    if let Err(err) = seed_drowned_bell(&app, &scratch) {
        eprintln!("screenshots seed failed: {err}");
        *outcome.borrow_mut() = Some(false);
        let _ = slint::quit_event_loop();
        return;
    }
    app.sync();

    let shots = Rc::new(shots);
    let idx = Rc::new(RefCell::new(0usize));
    let phase_capture = Rc::new(RefCell::new(false));
    let timer = Rc::new(Timer::default());
    let timer_ref = timer.clone();

    timer.start(TimerMode::Repeated, Duration::from_millis(160), move || {
        let current = *idx.borrow();
        if current >= shots.len() {
            timer_ref.stop();
            *outcome.borrow_mut() = Some(true);
            let _ = app.window.hide();
            let _ = slint::quit_event_loop();
            return;
        }
        let shot = &shots[current];
        if !*phase_capture.borrow() {
            app.window.set_theme(if shot.dark {
                ThemeName::Dark
            } else {
                ThemeName::Light
            });
            app.window
                .set_theme_choice(if shot.dark { "dark" } else { "light" }.into());
            app.window
                .window()
                .set_size(LogicalSize::new(shot.width, shot.height));
            (shot.setup)(&app);
            *phase_capture.borrow_mut() = true;
        } else {
            let path = out.join(format!("{}.png", shot.name));
            if let Err(e) = save_png(&app, &path) {
                eprintln!("failed {}: {e}", shot.name);
                *outcome.borrow_mut() = Some(false);
            } else {
                eprintln!("saved {}", path.display());
            }
            *phase_capture.borrow_mut() = false;
            *idx.borrow_mut() = current + 1;
        }
    });
}

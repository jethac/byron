//! Round-trip and strict scope-leak tests for Byron ↔ Obsidian vault
//! export and import (`obsidian_export`, `obsidian_import`).

use byron_core::chunker;
use byron_core::ids::{AliasId, EntityId, FactId, NodeId, SceneId, ThreadId};
use byron_core::model::{
    Alias, Confidence, Entity, EntityKind, Fact, FactObject, NodeStatus, PlanNode, Provenance,
    Scene, SceneStatus, Thread, ThreadStatus,
};
use byron_core::{Position, Scope, Store};
use byron_formats::{export_obsidian, import_obsidian, ObsidianImportOptions};

fn seeded_series() -> Store {
    let store = Store::open_memory().unwrap();

    // Heroine whose real name is revealed in chapter 5; before that she is "the stranger".
    let heroine = EntityId::from_string("ent_heroine");
    let harbour = EntityId::from_string("ent_harbour");
    store
        .upsert_entity(&Entity {
            id: heroine.clone(),
            kind: EntityKind::Character,
            canonical: "Truename Vesper".into(),
            notes: "AUTHOR-ONLY heroine biography".into(),
        })
        .unwrap();
    store.set_generic(&heroine, "the stranger").unwrap();
    store
        .upsert_entity(&Entity {
            id: harbour.clone(),
            kind: EntityKind::Place,
            canonical: "Highgate Harbour".into(),
            notes: "AUTHOR-ONLY harbour layout".into(),
        })
        .unwrap();

    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_1"),
            entity: heroine.clone(),
            name: "The Courier".into(),
            known_from: Position::new(1, 1, 1),
            known_until: None,
            register: Some("title".into()),
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_5"),
            entity: heroine.clone(),
            name: "Truename Vesper".into(),
            known_from: Position::new(1, 5, 1),
            known_until: None,
            register: None,
        })
        .unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_h1"),
            entity: harbour.clone(),
            name: "Highgate Harbour".into(),
            known_from: Position::new(1, 1, 1),
            known_until: None,
            register: None,
        })
        .unwrap();

    // Chapter 1 revealed fact (Asserted)
    store
        .insert_fact(&Fact {
            id: FactId::from_string("fact_ch1"),
            subject: heroine.clone(),
            predicate: "stationed_at".into(),
            object: FactObject::Entity(harbour.clone()),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: "AUTHOR-ONLY citation ch1".into(),
            when: None,
        })
        .unwrap();

    // Chapter 6 secret fact (Asserted, future reveal)
    store
        .insert_fact(&Fact {
            id: FactId::from_string("fact_ch6"),
            subject: heroine.clone(),
            predicate: "true_allegiance".into(),
            object: FactObject::Literal("SECRET-CH6-CONSPIRACY".into()),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, 6, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: "AUTHOR-ONLY citation ch6".into(),
            when: None,
        })
        .unwrap();

    // Unasserted Proposed fact at ch 1 (must NEVER leak to Reader/Translator!)
    store
        .insert_fact(&Fact {
            id: FactId::from_string("fact_proposed"),
            subject: heroine.clone(),
            predicate: "rumour".into(),
            object: FactObject::Literal("UNASSERTED-PROPOSED-SECRET".into()),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, 1, 1),
            known_by: vec![],
            provenance: Provenance::Imported {
                source: "notes.md".into(),
            },
            confidence: Confidence::Proposed,
            note: "AUTHOR-ONLY proposed note".into(),
            when: None,
        })
        .unwrap();

    // Open thread paid in chapter 7 + Author-only Bunny idea
    store
        .upsert_thread(&Thread {
            id: ThreadId::from_string("thr_seal"),
            title: "The Forged Seal".into(),
            status: ThreadStatus::Paid,
            opened_at: Some(Position::new(1, 1, 1)),
            paid_at: Some(Position::new(1, 7, 1)),
            max_gap: Some(3),
            load_bearing: true,
            entities: vec![heroine.clone()],
            notes: "AUTHOR-ONLY thread ending note".into(),
        })
        .unwrap();
    store
        .upsert_thread(&Thread::new_bunny(
            "SECRET-BUNNY-IDEA",
            "AUTHOR-ONLY bunny note",
        ))
        .unwrap();

    // Plan node with both reader-safe synopsis and author-only summary
    store
        .insert_node(&PlanNode {
            id: NodeId::from_string("node_ch1"),
            parent: None,
            order: 0,
            label: "Chapter One Plan".into(),
            span: (Position::new(1, 1, 1), Some(Position::new(1, 2, 1))),
            summary: "AUTHOR-ONLY hindsight summary".into(),
            synopsis: Some("Reader-safe opening synopsis.".into()),
            synopsis_provenance: None,
            threads: vec![ThreadId::from_string("thr_seal")],
            facts_to_establish: vec![FactId::from_string("fact_ch1")],
            facts_to_plant: vec![],
            status: NodeStatus::Written,
        })
        .unwrap();

    // Scenes in ch 1 and ch 6
    let sc1 = Scene {
        id: SceneId::from_string("sc_ch1"),
        position: Position::new(1, 1, 1),
        title: "Harbour Fog".into(),
        text: "The Courier stepped onto the wet timber pier.\n\nLanterns glowed through the mist."
            .into(),
        status: SceneStatus::Written,
    };
    let sc6 = Scene {
        id: SceneId::from_string("sc_ch6"),
        position: Position::new(1, 6, 1),
        title: "The Unmasking".into(),
        text: "FUTURE-PROSE-CH6 Truename Vesper revealed the charter.".into(),
        status: SceneStatus::Written,
    };
    for sc in [&sc1, &sc6] {
        store.upsert_scene(sc).unwrap();
        chunker::rechunk_scene(&store, sc).unwrap();
    }

    store.capture_note("AUTHOR-ONLY notebook secret").unwrap();
    store
}

fn collect_all_vault_text(dir: &std::path::Path) -> String {
    let mut out = String::new();
    fn walk(dir: &std::path::Path, out: &mut String) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            out.push_str(&p.to_string_lossy());
            out.push('\n');
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push_str(&std::fs::read_to_string(&p).unwrap());
                out.push('\n');
            }
        }
    }
    walk(dir, &mut out);
    out
}

#[test]
fn obsidian_scoped_export_leaks_zero_future_canon_unrevealed_names_or_private_notes() {
    let store = seeded_series();
    let dir = tempfile::tempdir().unwrap();

    // Reader at chapter 2 (before name reveal at ch 5, before ch 6 secret, before ch 7 payoff).
    let reader_dir = dir.path().join("vault_reader_ch2");
    let reader_scope = Scope::Reader {
        upto: Position::end_of_chapter(1, 2),
    };
    let rep = export_obsidian(&store, &reader_scope, &reader_dir, "Harbour Series").unwrap();
    assert_eq!(rep.scenes, 1);
    assert_eq!(rep.notebook, 0);
    assert!(!reader_dir.join("Notebook").exists());

    let everything = collect_all_vault_text(&reader_dir);
    for forbidden in [
        "Truename Vesper",
        "SECRET-CH6-CONSPIRACY",
        "UNASSERTED-PROPOSED-SECRET",
        "SECRET-BUNNY-IDEA",
        "AUTHOR-ONLY",
        "FUTURE-PROSE-CH6",
        "1.7.1",
        "1.6.1",
    ] {
        assert!(
            !everything.contains(forbidden),
            "Reader(ch2) Obsidian vault leaked `{forbidden}`!"
        );
    }

    // What IS in scope is present, with wikilinks and reader-safe display names.
    assert!(everything.contains("The Courier"));
    assert!(everything.contains("Highgate Harbour"));
    assert!(everything.contains("Reader-safe opening synopsis."));
    assert!(everything.contains("[["));

    // Translator at chapter 2 has identical zero-leak guarantee.
    let trans_dir = dir.path().join("vault_translator_ch2");
    let trans_scope = Scope::Translator {
        upto: Position::end_of_chapter(1, 2),
        redact: Default::default(),
    };
    export_obsidian(&store, &trans_scope, &trans_dir, "Harbour Series").unwrap();
    let trans_all = collect_all_vault_text(&trans_dir);
    for forbidden in [
        "Truename Vesper",
        "SECRET-CH6-CONSPIRACY",
        "UNASSERTED-PROPOSED-SECRET",
        "SECRET-BUNNY-IDEA",
        "AUTHOR-ONLY",
        "FUTURE-PROSE-CH6",
    ] {
        assert!(
            !trans_all.contains(forbidden),
            "Translator(ch2) Obsidian vault leaked `{forbidden}`!"
        );
    }
}

#[test]
fn obsidian_author_export_and_import_roundtrip_and_human_vault_import() {
    let src = seeded_series();
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("author_vault");

    let exp = export_obsidian(&src, &Scope::Author, &vault, "Harbour Series").unwrap();
    assert_eq!(exp.scenes, 2);
    assert_eq!(exp.entities, 2);
    assert_eq!(exp.notebook, 1);
    assert!(vault.join("Index.md").is_file());
    assert!(vault.join("Notebook").is_dir());

    // Round-trip into a fresh store.
    let dst = Store::open_memory().unwrap();
    let imp = import_obsidian(&dst, &vault, &ObsidianImportOptions::default()).unwrap();
    assert_eq!(imp.scenes, 2);
    assert_eq!(imp.entities, 2);
    assert_eq!(imp.threads, 2);
    assert_eq!(imp.plan_nodes, 1);
    assert_eq!(imp.notebook, 1);
    assert!(imp.proposed_facts >= 2);

    // Every imported fact MUST be Proposed (never auto-asserted!).
    let dst_facts = dst.facts(&Scope::Author, None, None).unwrap();
    assert!(dst_facts
        .iter()
        .all(|f| f.confidence == Confidence::Proposed));
    assert!(dst
        .facts(
            &Scope::Reader {
                upto: Position::end_of_chapter(1, 99)
            },
            None,
            None
        )
        .unwrap()
        .is_empty());

    // Exact scene prose round-trips without the generated links footer polluting prose.
    let mut scenes = dst.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.position);
    assert_eq!(
        scenes[0].text,
        "The Courier stepped onto the wet timber pier.\n\nLanterns glowed through the mist."
    );

    // Human-authored Obsidian vault with YAML aliases, [[wikilinks]], and #tags.
    let human_vault = dir.path().join("human_vault");
    std::fs::create_dir_all(human_vault.join("Characters")).unwrap();
    std::fs::create_dir_all(human_vault.join("Places")).unwrap();
    std::fs::create_dir_all(human_vault.join("Notes")).unwrap();
    std::fs::create_dir_all(human_vault.join(".obsidian")).unwrap();
    std::fs::write(
        human_vault.join(".obsidian").join("config.md"),
        "ignored hidden config",
    )
    .unwrap();
    std::fs::write(
        human_vault.join("Places").join("Lighthouse.md"),
        "---\naliases:\n  - North Beacon\ntags: [place, coastal]\n---\n\n# Lighthouse\n\nStands above the reef.\n",
    )
    .unwrap();
    std::fs::write(
        human_vault.join("Characters").join("Alden.md"),
        "---\naliases: [Keeper Alden, Old Salt]\ntags: [character, guild/watch]\n---\n\n# Alden\n\n- **role**: Keeper of [[Lighthouse]]\n\nWatches the tide from [[Lighthouse|North Beacon]]. #suspicious\n",
    )
    .unwrap();
    std::fs::write(
        human_vault.join("Notes").join("Scratch.md"),
        "Check if the foghorn sounds before midnight.\n",
    )
    .unwrap();

    let human_store = Store::open_memory().unwrap();
    let hrep = import_obsidian(
        &human_store,
        &human_vault,
        &ObsidianImportOptions {
            request_key: Some("human-v1".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hrep.entities, 2);
    assert_eq!(hrep.aliases, 3);
    assert_eq!(hrep.notebook, 1);
    assert!(hrep.proposed_facts >= 3);

    // Re-importing the human vault is idempotent and does not duplicate notebook notes or facts.
    let hrep2 = import_obsidian(
        &human_store,
        &human_vault,
        &ObsidianImportOptions {
            request_key: Some("human-v1".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hrep2.proposed_facts, 0);
    assert_eq!(hrep2.notebook, 0);
    assert_eq!(human_store.notebook(&Scope::Author).unwrap().len(), 1);
}

//! A small deterministic series for cross-repo kit tests.
//!
//! Byron's own tests and Housecat's kit-import tests both build their kits
//! from this one seed, so neither repo carries a copied kit tree that can
//! drift from the exporter. Ids are fixed strings: two runs produce the same
//! kit bytes, chunk ids included.
//!
//! The series, exported at [`fixture_scope`] (Translator, through chapter 2):
//!
//! * scenes `1.1.1` (English), `1.2.1` (Japanese dialogue) — and `1.3.1`,
//!   which lies beyond the bound and must never appear in the kit;
//! * Mira, a character with two voice phases whose boundary (`1.2.1`) falls
//!   inside the kit, plus a ship and a concept entity;
//! * aliases with registers, one of them Japanese;
//! * three visible facts, one with an entity object, and one fact revealed
//!   only in chapter 3 (never in the kit).
//!
//! [`revise_fixture_store`] then edits one visible fact and rewrites one
//! visible scene, which is what a kit-diff test needs.

use anyhow::Result;
use std::path::Path;

use byron_core::ids::{AliasId, EntityId, FactId, PhaseId, SceneId};
use byron_core::model::{
    Alias, CharacterCardData, Confidence, Entity, EntityKind, Fact, FactObject, Provenance, Scene,
    SceneStatus, VoicePhase,
};
use byron_core::{Position, Scope, Store};

use crate::export::export_series;

pub const MIRA: &str = "ent_mira";
pub const SHIP: &str = "ent_halcyon";
pub const ACCORD: &str = "ent_accord";
pub const FACT_RANK: &str = "fact_rank";
pub const FACT_SHIP: &str = "fact_serves_on";
pub const FACT_COMMAND: &str = "fact_command";
/// Revealed in chapter 3: must never be in the fixture kit.
pub const FACT_HIDDEN: &str = "fact_hidden_lineage";
pub const PHASE_CADET: &str = "phase_cadet";
pub const PHASE_CAPTAIN: &str = "phase_captain";
pub const SCENE_1: &str = "scene_departure";
pub const SCENE_2: &str = "scene_bridge";
/// Beyond the kit bound: must never be in the fixture kit.
pub const SCENE_3: &str = "scene_reveal";

pub const SCENE_1_TEXT: &str = "Mira stepped aboard the Halcyon before dawn.\n\n\
    The cadet saluted nobody in particular. The Accord was still only a rumour.";
pub const SCENE_2_TEXT: &str = "「ミラ艦長、ブリッジへ」と通信が入った。\n\n\
    Mira did not answer at once. The Halcyon hummed under her boots.";
pub const SCENE_2_REVISED_TEXT: &str = "「ミラ艦長、至急ブリッジへ」と通信が入った。\n\n\
    Mira did not answer at once. The Halcyon hummed under her boots.";
pub const SCENE_3_TEXT: &str = "Mira Kanzaki was the admiral's daughter all along.";

fn p(b: u16, c: u32, s: u16) -> Position {
    Position::new(b, c, s)
}

/// The scope the fixture kit is exported under: Translator, everything up
/// to the end of book 1 chapter 2, default redaction.
pub fn fixture_scope() -> Scope {
    Scope::Translator {
        upto: Position::end_of_chapter(1, 2),
        redact: Default::default(),
    }
}

fn card(name: &str, description: &str, first_mes: &str) -> CharacterCardData {
    let mut card = CharacterCardData::new();
    card.insert("name".into(), serde_json::json!(name));
    card.insert("description".into(), serde_json::json!(description));
    card.insert("first_mes".into(), serde_json::json!(first_mes));
    // An unknown key: consumers must carry it through untouched.
    card.insert(
        "x_fixture".into(),
        serde_json::json!({"keep": ["me", 1, null]}),
    );
    card
}

/// Seed the fixture series into an in-memory author store.
pub fn seed_fixture_store() -> Result<Store> {
    let store = Store::open_memory()?;
    let mira = EntityId::from_string(MIRA);
    let ship = EntityId::from_string(SHIP);
    let accord = EntityId::from_string(ACCORD);

    for (id, kind, canonical, notes) in [
        (
            &mira,
            EntityKind::Character,
            "Mira Kanzaki",
            "author-only: admiral's daughter",
        ),
        (&ship, EntityKind::Object, "Halcyon", ""),
        (&accord, EntityKind::Concept, "the Accord", ""),
    ] {
        store.upsert_entity(&Entity {
            id: id.clone(),
            kind,
            canonical: canonical.into(),
            notes: notes.into(),
        })?;
    }
    // The surname is a spoiler until chapter 3; readers get a generic name.
    store.set_generic(&mira, "the cadet")?;

    for (id, entity, name, from, register) in [
        ("alias_mira", &mira, "Mira", p(1, 1, 1), Some("familiar")),
        ("alias_mira_ja", &mira, "ミラ", p(1, 2, 1), Some("formal")),
        (
            "alias_mira_full",
            &mira,
            "Mira Kanzaki",
            p(1, 3, 1),
            Some("formal"),
        ),
        ("alias_ship", &ship, "Halcyon", p(1, 1, 1), None),
        ("alias_accord", &accord, "Accord", p(1, 1, 1), None),
    ] {
        store.upsert_alias(&Alias {
            id: AliasId::from_string(id),
            entity: entity.clone(),
            name: name.into(),
            known_from: from,
            known_until: None,
            register: register.map(str::to_string),
        })?;
    }

    for (id, predicate, object, true_from, true_until, revealed_at, note) in [
        (
            FACT_RANK,
            "rank",
            FactObject::Literal("cadet".into()),
            p(1, 1, 1),
            Some(p(1, 2, 1)),
            p(1, 1, 1),
            "author-only note: never leaves",
        ),
        (
            FACT_SHIP,
            "serves_on",
            FactObject::Entity(ship.clone()),
            p(1, 1, 1),
            None,
            p(1, 1, 1),
            "",
        ),
        (
            FACT_COMMAND,
            "rank",
            FactObject::Literal("captain".into()),
            p(1, 2, 1),
            None,
            p(1, 2, 1),
            "",
        ),
        (
            FACT_HIDDEN,
            "parent",
            FactObject::Literal("Admiral Kanzaki".into()),
            p(1, 1, 1),
            None,
            p(1, 3, 1),
            "",
        ),
    ] {
        store.insert_fact(&Fact {
            id: FactId::from_string(id),
            subject: mira.clone(),
            predicate: predicate.into(),
            object,
            true_from,
            true_until,
            revealed_at,
            known_by: vec![mira.clone()],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: note.into(),
            when: None,
        })?;
    }

    for (id, label, from, until, description, first_mes) in [
        (
            PHASE_CADET,
            "cadet",
            p(1, 1, 1),
            Some(p(1, 2, 1)),
            "Clipped, eager, over-formal.",
            "Reporting as ordered.",
        ),
        (
            PHASE_CAPTAIN,
            "captain",
            p(1, 2, 1),
            None,
            "Measured; says less than she knows.",
            "Bridge, this is the captain.",
        ),
    ] {
        store.upsert_phase(&VoicePhase {
            id: PhaseId::from_string(id),
            entity: mira.clone(),
            label: label.into(),
            from,
            until,
            card: card("Mira", description, first_mes),
            examples_from_prose: false,
        })?;
    }

    for (id, position, title, text) in [
        (SCENE_1, p(1, 1, 1), "Departure", SCENE_1_TEXT),
        (SCENE_2, p(1, 2, 1), "Bridge", SCENE_2_TEXT),
        (SCENE_3, p(1, 3, 1), "Reveal", SCENE_3_TEXT),
    ] {
        write_scene(&store, id, position, title, text)?;
    }
    Ok(store)
}

fn write_scene(store: &Store, id: &str, position: Position, title: &str, text: &str) -> Result<()> {
    let id = SceneId::from_string(id);
    store.upsert_scene(&Scene {
        id: id.clone(),
        position,
        title: title.into(),
        text: text.into(),
        status: SceneStatus::Written,
    })?;
    store.save_scene_text(&id, text)?;
    Ok(())
}

/// The author's second pass: [`FACT_RANK`] changes its object (`cadet` to
/// `ensign`) and [`SCENE_2`] is rewritten ([`SCENE_2_REVISED_TEXT`]: its
/// first chunk changes, so that chunk id is replaced). Everything else is
/// untouched.
pub fn revise_fixture_store(store: &Store) -> Result<()> {
    let mut fact = store
        .facts(&Scope::Author, None, None)?
        .into_iter()
        .find(|f| f.id.as_str() == FACT_RANK)
        .ok_or_else(|| anyhow::anyhow!("fixture fact {FACT_RANK} is missing"))?;
    fact.object = FactObject::Literal("ensign".into());
    store.insert_fact(&fact)?;
    write_scene(store, SCENE_2, p(1, 2, 1), "Bridge", SCENE_2_REVISED_TEXT)
}

/// Seed the fixture and export its kit into `dir` (which must not exist or
/// be empty). Returns the author store, for assertions against it.
pub fn export_fixture_kit(dir: &Path) -> Result<Store> {
    let store = seed_fixture_store()?;
    export_series(&store, &fixture_scope(), dir)?;
    Ok(store)
}

/// Export the fixture kit into `old_dir`, apply [`revise_fixture_store`],
/// and export again into `new_dir`: the pair a kit-diff test compares.
pub fn export_fixture_kit_pair(old_dir: &Path, new_dir: &Path) -> Result<Store> {
    let store = export_fixture_kit(old_dir)?;
    revise_fixture_store(&store)?;
    export_series(&store, &fixture_scope(), new_dir)?;
    Ok(store)
}

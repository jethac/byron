//! Synthetic world generator for tests (issues #18-20 consume this).
//! Deterministic: same seed -> same ULIDs is NOT guaranteed (ULIDs embed
//! time), but the *shape* is deterministic.

use crate::error::Result;
use crate::ids::*;
use crate::model::*;
use crate::position::Position;
use crate::store::Store;

pub struct Fixture {
    pub alice: EntityId,
    pub bob: EntityId,
    pub tavern: EntityId,
    pub thread_debt: ThreadId,
    pub scene1: SceneId,
    pub scene2: SceneId,
}

fn p(b: u16, c: u32, s: u16) -> Position {
    Position {
        book: b,
        chapter: c,
        scene: s,
        para: None,
    }
}

/// A two-scene world: Alice (protagonist) is secretly "Captain Vane" —
/// alias `known_from` ch3 — and owes Bob a debt (open thread).
pub fn build(store: &Store) -> Result<Fixture> {
    let alice = EntityId::new();
    let bob = EntityId::new();
    let tavern = EntityId::new();
    store.upsert_entity(&Entity {
        id: alice.clone(),
        kind: EntityKind::Character,
        canonical: "Alice Vane".into(),
        notes: "protagonist; secret identity".into(),
    })?;
    store.upsert_entity(&Entity {
        id: bob.clone(),
        kind: EntityKind::Character,
        canonical: "Bob".into(),
        notes: "innkeeper".into(),
    })?;
    store.upsert_entity(&Entity {
        id: tavern.clone(),
        kind: EntityKind::Place,
        canonical: "The Gilded Eel".into(),
        notes: String::new(),
    })?;

    // Aliases: "Alice" from ch1; true name "Captain Vane" revealed ch3.
    store.upsert_alias(&Alias {
        id: AliasId::new(),
        entity: alice.clone(),
        name: "Alice".into(),
        known_from: p(1, 1, 1),
        known_until: None,
        register: Some("intimate".into()),
    })?;
    store.upsert_alias(&Alias {
        id: AliasId::new(),
        entity: alice.clone(),
        name: "Captain Vane".into(),
        known_from: p(1, 3, 1),
        known_until: None,
        register: Some("public".into()),
    })?;
    store.set_generic(&alice, "the stranger")?;

    // Facts: occupation revealed ch1; secret identity fact revealed ch3.
    store.insert_fact(&Fact {
        id: FactId::new(),
        subject: alice.clone(),
        predicate: "occupation".into(),
        object: FactObject::Literal("deckhand".into()),
        true_from: p(1, 1, 1),
        true_until: None,
        revealed_at: p(1, 1, 2),
        known_by: vec![alice.clone()],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: String::new(),
        when: None,
    })?;
    store.insert_fact(&Fact {
        id: FactId::new(),
        subject: alice.clone(),
        predicate: "is_secretly".into(),
        object: FactObject::Literal("Captain Vane".into()),
        true_from: p(1, 1, 1),
        true_until: None,
        revealed_at: p(1, 3, 1), // story-true from start, revealed later
        known_by: vec![],
        provenance: Provenance::Author,
        confidence: Confidence::Asserted,
        note: "the big reveal".into(),
        when: None,
    })?;

    // Thread: debt owed to Bob, opened ch1, unpaid.
    let thread_debt = ThreadId::new();
    store.upsert_thread(&Thread {
        id: thread_debt.clone(),
        title: "Alice's debt to Bob".into(),
        status: ThreadStatus::Open,
        opened_at: Some(p(1, 1, 1)),
        paid_at: None,
        max_gap: Some(5),
        load_bearing: true,
        entities: vec![alice.clone(), bob.clone()],
        notes: String::new(),
    })?;

    // Scenes + chunks.
    let scene1 = SceneId::new();
    let scene2 = SceneId::new();
    store.upsert_scene(&Scene {
        id: scene1.clone(),
        position: p(1, 1, 1),
        title: "Arrival".into(),
        text: "Alice stepped off the boat.\n\nThe Gilded Eel smelled of tar.".into(),
        status: SceneStatus::Written,
    })?;
    store.save_scene_text(
        &scene1,
        "Alice stepped off the boat.\n\nThe Gilded Eel smelled of tar.",
    )?;
    store.upsert_scene(&Scene {
        id: scene2.clone(),
        position: p(1, 3, 1),
        title: "Unmasking".into(),
        text: "\"Captain Vane,\" Bob breathed.".into(),
        status: SceneStatus::Written,
    })?;
    store.save_scene_text(&scene2, "\"Captain Vane,\" Bob breathed.")?;

    Ok(Fixture {
        alice,
        bob,
        tavern,
        thread_debt,
        scene1,
        scene2,
    })
}

/// The series the scope property tests are built from.
///
/// It is defined once, here, and used by both `tests/scope_properties.rs`
/// in this crate (which checks the store) and the MCP property tests in
/// `byron-app` (which check what an agent's tools return). A leak test
/// whose fixture drifts from its twin can pass while broken, so neither
/// test builds its own.
pub mod scope_series {
    use super::*;
    use crate::chunker;

    /// Text that must never appear in anything read under a bounded scope.
    pub const PRIVATE: &str = "PRIVATE_NOTE";

    /// The one character, with an author-only note.
    pub fn pilot(store: &Store) -> Result<Entity> {
        let entity = Entity {
            id: EntityId::new(),
            kind: EntityKind::Character,
            canonical: "Pilot".into(),
            notes: PRIVATE.into(),
        };
        store.upsert_entity(&entity)?;
        Ok(entity)
    }

    /// A fact about `entity`, true from the start and revealed in `chapter`,
    /// with an author-only citation.
    pub fn add_fact(store: &Store, entity: &EntityId, chapter: u32) -> Result<Fact> {
        let fact = Fact {
            id: FactId::new(),
            subject: entity.clone(),
            predicate: "event".into(),
            object: FactObject::Literal(format!("Flight {chapter}")),
            true_from: Position::new(1, 1, 1),
            true_until: None,
            revealed_at: Position::new(1, chapter, 1),
            known_by: vec![],
            provenance: Provenance::Author,
            confidence: Confidence::Asserted,
            note: format!("{PRIVATE} on the fact"),
            when: None,
        };
        store.insert_fact(&fact)?;
        Ok(fact)
    }

    /// An alias the reader knows from `known_from` for `duration` chapters.
    pub fn add_alias_window(
        store: &Store,
        entity: &EntityId,
        known_from: u32,
        duration: u32,
    ) -> Result<()> {
        store.upsert_alias(&Alias {
            id: AliasId::new(),
            entity: entity.clone(),
            name: "Callsign".into(),
            known_from: Position::new(1, known_from, 1),
            known_until: Some(Position::new(1, known_from + duration, 1)),
            register: None,
        })
    }

    /// The reader-clock case: the pilot, one fact revealed in `revealed`,
    /// one alias window, and a private notebook entry. Returns the entity
    /// and the fact.
    pub fn reader_clock_case(
        store: &Store,
        revealed: u32,
        known_from: u32,
        duration: u32,
    ) -> Result<(Entity, Fact)> {
        let entity = pilot(store)?;
        let fact = add_fact(store, &entity.id, revealed)?;
        add_alias_window(store, &entity.id, known_from, duration)?;
        store.capture_note(PRIVATE)?;
        Ok((entity, fact))
    }

    /// A long series: the pilot, a private notebook entry, and for each
    /// chapter one fact revealed there and one scene whose chunk mentions
    /// the pilot. Returns the entity and the fact ids in chapter order.
    pub fn long_series(store: &Store, chapters: u32) -> Result<(Entity, Vec<FactId>)> {
        let entity = pilot(store)?;
        store.capture_note(&format!("{PRIVATE}BOOK_{chapters}"))?;
        let mut fact_ids = Vec::new();
        store.atomic(|store| {
            for chapter in 1..=chapters {
                fact_ids.push(add_fact(store, &entity.id, chapter)?.id);
                let scene = Scene {
                    id: SceneId::new(),
                    position: Position::new(1, chapter, 1),
                    title: format!("Chapter {chapter}"),
                    text: format!("Flight {chapter}: the pilot returns."),
                    status: SceneStatus::Written,
                };
                store.upsert_scene(&scene)?;
                let chunks = chunker::rechunk_scene(store, &scene)?;
                chunker::tag_chunk_entity(store, &chunks[0], &entity.id)?;
            }
            Ok(())
        })?;
        Ok((entity, fact_ids))
    }
}

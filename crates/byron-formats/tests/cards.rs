//! Tests for B-07 SillyTavern V2/V3 JSON & PNG character cards (#74, #82)
//! and SillyTavern / Agnai lorebook import (#74).

use byron_core::ids::{AliasId, EntityId, PhaseId};
use byron_core::model::{Alias, Confidence, Entity, EntityKind, Provenance};
use byron_core::{Position, Scope, Store};
use byron_formats::{
    embed_card_in_png, export_card_json_bytes, export_card_png_bytes, export_phase_card,
    export_series, import_card_file, import_lorebook_file, parse_card_json, parse_card_png,
    CardImportOptions, CardVersion, LorebookImportOptions,
};
use serde_json::{json, Value};

#[test]
fn v2_json_card_roundtrip_preserves_unknown_fields_and_extensions_verbatim() {
    let store = Store::open_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let card_path = dir.path().join("mira_v2.json");

    let original = json!({
        "spec": "chara_card_v2",
        "spec_version": "2.0",
        "custom_top_level": { "origin": "tavern-x", "rev": 7 },
        "data": {
            "name": "Mira Kael",
            "description": "An archivist with an ink-stained cuff.",
            "personality": "Dry, precise, refuses to guess.",
            "scenario": "Cataloguing sealed charters in the harbour vault.",
            "first_mes": "Mind the wax seals.",
            "mes_example": "<START>\n{{user}}: Is this forged?\n{{char}}: Look at the watermark.",
            "creator_notes": "Keep her sentences crisp.",
            "system_prompt": "AUTHOR-ONLY system direction.",
            "post_history_instructions": "Never break voice.",
            "alternate_greetings": ["Morning.", "Leave your lantern by the door."],
            "tags": ["archivist", "harbour"],
            "creator": "jethac",
            "character_version": "1.2",
            "unknown_data_field": [1, "two", { "three": true }],
            "extensions": {
                "depth_prompt": { "prompt": "stay grounded", "depth": 4 },
                "custom_plugin": { "enabled": true, "weight": 0.75 }
            }
        }
    });
    std::fs::write(&card_path, serde_json::to_vec_pretty(&original).unwrap()).unwrap();

    let report = import_card_file(&store, &card_path, &CardImportOptions::default()).unwrap();
    assert!(report.entity_created);
    assert!(report.phase_created);
    assert_eq!(report.entity_name, "Mira Kael");
    assert_eq!(report.spec, "chara_card_v2");
    assert_eq!(report.spec_version, "2.0");
    assert_eq!(report.lorebook_facts, 0);

    // Export back as JSON with CardVersion::Auto and assert 100% lossless equality.
    let phase_id = PhaseId::from_string(&report.phase_id);
    let exported_bytes =
        export_card_json_bytes(&store, &Scope::Author, &phase_id, CardVersion::Auto).unwrap();
    let exported: Value = serde_json::from_slice(&exported_bytes).unwrap();
    assert_eq!(
        exported, original,
        "V2 JSON import -> export must preserve every known and unknown field verbatim"
    );

    // Re-importing the exact same card is idempotent (updates in place, no duplicates).
    let report2 = import_card_file(&store, &card_path, &CardImportOptions::default()).unwrap();
    assert!(!report2.entity_created);
    assert!(!report2.phase_created);
    assert_eq!(report2.entity_id, report.entity_id);
    assert_eq!(report2.phase_id, report.phase_id);
    assert_eq!(store.entities(&Scope::Author, None).unwrap().len(), 1);
    assert_eq!(store.phases(&Scope::Author, None).unwrap().len(), 1);
}

#[test]
fn v3_json_and_png_ccv3_roundtrip_preserves_unknown_fields_and_base_png() {
    let store = Store::open_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();

    let v3_card = json!({
        "spec": "chara_card_v3",
        "spec_version": "3.0",
        "extra_root_flag": "keep-me",
        "data": {
            "name": "Captain Vane",
            "nickname": "Old Salt",
            "description": "Weather-beaten captain of the Cormorant.",
            "personality": "Guarded and laconic.",
            "scenario": "Anchored outside the breakwater.",
            "first_mes": "Tide turns in ten minutes.",
            "mes_example": "<START>\n{{char}}: Keep your head down.",
            "system_prompt": "SECRET V3 direction.",
            "group_only_greetings": ["All hands on deck."],
            "assets": [
                { "type": "icon", "uri": "ccdefault:", "name": "main", "ext": "png" }
            ],
            "creation_date": 1730000000,
            "modification_date": 1730000100,
            "v3_unknown_vendor_blob": { "nested": [42, "ok"] }
        }
    });

    // Embed into a PNG with `ccv3` tEXt chunk.
    let raw_json = serde_json::to_vec(&v3_card).unwrap();
    let png_in = embed_card_in_png(None, "ccv3", &raw_json).unwrap();
    let png_path = dir.path().join("vane_v3.png");
    std::fs::write(&png_path, &png_in).unwrap();

    // Parse directly from PNG and verify spec + fields.
    let parsed = parse_card_png(&png_in).unwrap();
    assert!(parsed.is_v3());
    assert_eq!(parsed.to_json_value(CardVersion::Auto), v3_card);

    // Import PNG card into Byron store.
    let report = import_card_file(&store, &png_path, &CardImportOptions::default()).unwrap();
    assert_eq!(report.spec, "chara_card_v3");
    assert_eq!(report.spec_version, "3.0");
    assert_eq!(report.entity_name, "Captain Vane");

    // Export back as PNG (preserving base PNG image chunks + writing ccv3).
    let phase_id = PhaseId::from_string(&report.phase_id);
    let png_out = export_card_png_bytes(
        &store,
        &Scope::Author,
        &phase_id,
        CardVersion::Auto,
        Some(&png_in),
    )
    .unwrap();
    let reparsed = parse_card_png(&png_out).unwrap();
    assert_eq!(
        reparsed.to_json_value(CardVersion::Auto),
        v3_card,
        "V3 PNG ccv3 import -> export must be lossless"
    );

    // Export forced to V2 PNG (`chara` chunk) also works cleanly.
    let png_v2 =
        export_card_png_bytes(&store, &Scope::Author, &phase_id, CardVersion::V2, None).unwrap();
    assert!(
        png_v2.windows(5).any(|w| w == b"chara"),
        "V2 PNG export must write a `chara` tEXt chunk"
    );
    let parsed_v2 = parse_card_png(&png_v2).unwrap();
    assert_eq!(parsed_v2.spec, "chara_card_v2");
    assert_eq!(
        parsed_v2.data["v3_unknown_vendor_blob"],
        json!({ "nested": [42, "ok"] })
    );
}

#[test]
fn png_prefers_ccv3_over_chara_when_both_chunks_exist() {
    let v2 = json!({
        "spec": "chara_card_v2",
        "spec_version": "2.0",
        "data": { "name": "Old V2 Name" }
    });
    let v3 = json!({
        "spec": "chara_card_v3",
        "spec_version": "3.0",
        "data": { "name": "New V3 Name", "nickname": "V3" }
    });
    let with_v2 = embed_card_in_png(None, "chara", &serde_json::to_vec(&v2).unwrap()).unwrap();
    let with_both =
        embed_card_in_png(Some(&with_v2), "ccv3", &serde_json::to_vec(&v3).unwrap()).unwrap();

    let parsed = parse_card_png(&with_both).unwrap();
    assert_eq!(parsed.name(), "New V3 Name");
    assert_eq!(parsed.spec, "chara_card_v3");
}

#[test]
fn embedded_character_book_and_standalone_lorebook_import_as_proposed_facts_invisible_to_reader() {
    let store = Store::open_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();

    // 1. Character card with embedded character_book (V2 array entries).
    let card_with_book = json!({
        "spec": "chara_card_v2",
        "spec_version": "2.0",
        "data": {
            "name": "Sera",
            "description": "Courier.",
            "character_book": {
                "name": "Sera's World",
                "entries": [
                    {
                        "id": 10,
                        "name": "Courier Guild",
                        "keys": ["guild", "dispatch"],
                        "secondary_keys": ["harbour"],
                        "content": "The Courier Guild maintains relay towers along the coast.",
                        "enabled": true,
                        "constant": false,
                        "insertion_order": 100
                    },
                    {
                        "id": 11,
                        "comment": "Sealed Pouch",
                        "keys": ["pouch"],
                        "content": "Never open a red-waxed pouch before reaching Highgate.",
                        "enabled": false,
                        "constant": true
                    }
                ]
            }
        }
    });
    let card_path = dir.path().join("sera.json");
    std::fs::write(&card_path, serde_json::to_vec(&card_with_book).unwrap()).unwrap();

    let card_report = import_card_file(&store, &card_path, &CardImportOptions::default()).unwrap();
    assert_eq!(card_report.lorebook_facts, 2);

    // 2. Standalone SillyTavern World Info JSON (object map entries).
    let world_info = json!({
        "name": "Harbour Lore",
        "entries": {
            "0": {
                "uid": 0,
                "key": ["beacon", "lighthouse"],
                "keysecondary": ["fog"],
                "comment": "North Beacon",
                "content": "Burns blue oil harvested from deep kelp.",
                "disable": false,
                "constant": false
            },
            "1": {
                "uid": 1,
                "key": ["tidewall"],
                "comment": "Tidewall Gate",
                "content": "Shuts automatically at spring flood.",
                "disable": true,
                "constant": false
            }
        }
    });
    let lb_path = dir.path().join("harbour_world_info.json");
    std::fs::write(&lb_path, serde_json::to_vec(&world_info).unwrap()).unwrap();

    let lb_report =
        import_lorebook_file(&store, &lb_path, &LorebookImportOptions::default()).unwrap();
    assert_eq!(lb_report.facts_imported, 2);
    assert_eq!(lb_report.subject_name, "Harbour Lore");
    assert!(lb_report.subject_created);

    // Verify ALL 4 imported lorebook facts in Author scope:
    let author_facts = store.facts(&Scope::Author, None, None).unwrap();
    assert_eq!(author_facts.len(), 4);
    for f in &author_facts {
        assert_eq!(
            f.confidence,
            Confidence::Proposed,
            "lorebook facts MUST NEVER be auto-asserted"
        );
        assert_eq!(f.true_from, Position::new(1, 1, 1));
        assert_eq!(f.revealed_at, Position::new(1, 1, 1));
        assert!(
            matches!(f.provenance, Provenance::Imported { .. }),
            "expected Imported provenance, got {:?}",
            f.provenance
        );
    }

    // Verify keyword triggers are preserved in `note`.
    let guild_fact = author_facts
        .iter()
        .find(|f| f.predicate == "Courier Guild")
        .unwrap();
    assert!(guild_fact.note.contains("keys: guild, dispatch"));
    assert!(guild_fact.note.contains("secondary_keys: harbour"));
    assert_eq!(
        guild_fact.provenance,
        Provenance::Imported {
            source: "sera.json".to_string()
        }
    );

    let beacon_fact = author_facts
        .iter()
        .find(|f| f.predicate == "North Beacon")
        .unwrap();
    assert!(beacon_fact.note.contains("keys: beacon, lighthouse"));
    assert!(beacon_fact.note.contains("secondary_keys: fog"));

    // CRITICAL INVARIANT (#74): Imported Proposed facts are INVISIBLE to the
    // reveal gate (Reader, Translator, and exported kits) until asserted!
    let reader_scope = Scope::Reader {
        upto: Position::end_of_chapter(1, 99),
    };
    let translator_scope = Scope::Translator {
        upto: Position::end_of_chapter(1, 99),
        redact: Default::default(),
    };
    assert!(
        store.facts(&reader_scope, None, None).unwrap().is_empty(),
        "Proposed lorebook facts must be invisible to Reader scope"
    );
    assert!(
        store
            .facts(&translator_scope, None, None)
            .unwrap()
            .is_empty(),
        "Proposed lorebook facts must be invisible to Translator scope"
    );

    let kit_dir = dir.path().join("kit_reader");
    export_series(&store, &reader_scope, &kit_dir).unwrap();
    let exported_facts = std::fs::read_to_string(kit_dir.join("facts.jsonl")).unwrap();
    assert!(
        exported_facts.trim().is_empty(),
        "kit export must not include Proposed lorebook facts"
    );

    // Once the author explicitly asserts one fact, it becomes visible to Reader scope.
    let mut asserted = beacon_fact.clone();
    asserted.confidence = Confidence::Asserted;
    store.insert_fact(&asserted).unwrap();
    let visible = store.facts(&reader_scope, None, None).unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, asserted.id);
}

#[test]
fn scoped_card_export_gates_canonical_name_and_strips_author_direction() {
    let store = Store::open_memory().unwrap();
    let eid = EntityId::from_string("ent_spy");
    store
        .upsert_entity(&Entity {
            id: eid.clone(),
            kind: EntityKind::Character,
            canonical: "Truename Kestrel".into(),
            notes: "SECRET author note".into(),
        })
        .unwrap();
    store.set_generic(&eid, "the hooded courier").unwrap();
    store
        .upsert_alias(&Alias {
            id: AliasId::from_string("al_1"),
            entity: eid.clone(),
            name: "Truename Kestrel".into(),
            known_from: Position::new(1, 5, 1),
            known_until: None,
            register: None,
        })
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let card_path = dir.path().join("kestrel.json");
    std::fs::write(
        &card_path,
        serde_json::to_vec(&json!({
            "spec": "chara_card_v2",
            "spec_version": "2.0",
            "data": {
                "name": "Truename Kestrel",
                "description": "Sharp-eyed messenger.",
                "system_prompt": "AUTHOR-ONLY secret prompt",
                "post_history_instructions": "AUTHOR-ONLY post history",
                "character_book": { "entries": [{ "keys": ["x"], "content": "SECRET LORE" }] }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let rep = import_card_file(
        &store,
        &card_path,
        &CardImportOptions {
            entity: Some(eid.clone()),
            from: Some(Position::new(1, 1, 1)),
            ..Default::default()
        },
    )
    .unwrap();
    let pid = PhaseId::from_string(&rep.phase_id);

    // At ch 2 (before name reveal at ch 5): canonical name and author prompts MUST NOT leak.
    let scope_ch2 = Scope::Reader {
        upto: Position::end_of_chapter(1, 2),
    };
    let (_card, val_ch2) = export_phase_card(&store, &scope_ch2, &pid, CardVersion::Auto).unwrap();
    let serialized = val_ch2.to_string();
    assert!(!serialized.contains("Truename Kestrel"), "canonical leaked");
    assert!(!serialized.contains("AUTHOR-ONLY"), "author prompt leaked");
    assert!(!serialized.contains("SECRET LORE"), "character_book leaked");
    assert_eq!(val_ch2["data"]["name"], "the hooded courier");

    // At ch 6 (after reveal): known name is allowed, author prompts still stripped.
    let scope_ch6 = Scope::Reader {
        upto: Position::end_of_chapter(1, 6),
    };
    let (_card6, val_ch6) = export_phase_card(&store, &scope_ch6, &pid, CardVersion::Auto).unwrap();
    assert_eq!(val_ch6["data"]["name"], "Truename Kestrel");
    assert!(val_ch6["data"].get("system_prompt").is_none());
    assert!(val_ch6["data"].get("post_history_instructions").is_none());
}

#[test]
fn malformed_json_and_png_are_rejected_cleanly() {
    assert!(parse_card_json(b"not json").is_err());
    assert!(parse_card_json(br#"{"no_data_or_name": 1}"#).is_err());
    assert!(parse_card_png(b"not a png").is_err());

    // Valid PNG with corrupted CRC is rejected.
    let mut good = embed_card_in_png(
        None,
        "chara",
        br#"{"spec":"chara_card_v2","spec_version":"2.0","data":{"name":"Test"}}"#,
    )
    .unwrap();
    let last = good.len() - 1;
    good[last] ^= 0xff;
    assert!(parse_card_png(&good).is_err());
}

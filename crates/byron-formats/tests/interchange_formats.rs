//! Fixture and round-trip tests for B-05 Scrivener `.scriv` (#80) and B-06
//! multi-format interchange (#75 DOCX, #76 Fountain, #77 yWriter .yw7,
//! #78 Plottr .pltr, #79 Manuskript).

use byron_core::ids::{NodeId, SceneId};
use byron_core::model::{Confidence, EntityKind, NodeStatus, PlanNode, Scene, SceneStatus};
use byron_core::{Position, Scope, Store};
use byron_formats::{
    import_docx, import_docx_bytes, import_fountain, import_fountain_str, import_manuskript,
    import_plottr, import_plottr_value, import_scrivener, import_ywriter, import_ywriter_xml,
    publish_docx, render_fountain, render_plottr_json, render_ywriter_xml, rtf_to_text,
};
use serde_json::json;

// --------------------------------------------------------------- #75 DOCX --

#[test]
fn docx_publish_and_import_roundtrip_preserves_positions_titles_and_prose() {
    let src = Store::open_memory().unwrap();
    let samples = [
        (
            "1.1.1",
            "Harbour Dawn",
            "Fog clung to the moorings.\nSoft break inside paragraph.\n\nSecond paragraph\twith tab and — em-dash & <xml>.",
        ),
        (
            "1.1.2",
            "Ledger Room",
            "# Literal hash stays prose.\n\n東京 café — Zoë arrived.",
        ),
        ("1.2.1", "Tide Turn", "Bells tolled across the breakwater."),
    ];
    for (pos, title, text) in samples {
        src.upsert_scene(&Scene {
            id: SceneId::new(),
            position: Position::parse(pos).unwrap(),
            title: title.into(),
            text: text.into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    }

    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("pub_docx");
    publish_docx(&src, &out_dir).unwrap();
    let docx_path = out_dir.join("manuscript.docx");

    let dst = Store::open_memory().unwrap();
    let report = import_docx(&dst, &docx_path).unwrap();
    assert_eq!(report.scenes, 3);
    assert_eq!(report.chapters, 2);

    let mut imported = dst.scenes(&Scope::Author).unwrap();
    imported.sort_by_key(|s| s.position);
    for ((pos, title, text), got) in samples.iter().zip(imported.iter()) {
        assert_eq!(got.position.to_string(), *pos);
        assert_eq!(got.title, *title);
        assert_eq!(got.text, *text);
    }
    assert!(
        !dst.chunks(&Scope::Author, None).unwrap().is_empty(),
        "imported DOCX scenes must be chunked"
    );
}

#[test]
fn docx_import_handles_general_heading_styled_chapters_and_scenes() {
    // Build a general Word document with Heading1 (chapter) and Heading2 (scene).
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Morning Fog</w:t></w:r></w:p>
    <w:p><w:r><w:t>Harbour bells rang.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Noon Watch</w:t></w:r></w:p>
    <w:p><w:r><w:t>The mist lifted.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
    <w:p><w:r><w:t>Night fell across the pier.</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

    // Package as a stored ZIP and import via import_docx_bytes.
    let dir = tempfile::tempdir().unwrap();
    let src = Store::open_memory().unwrap();
    src.upsert_scene(&Scene {
        id: SceneId::new(),
        position: Position::new(1, 1, 1),
        title: "Dummy".into(),
        text: "x".into(),
        status: SceneStatus::Written,
    })
    .unwrap();
    let pub_dir = dir.path().join("base");
    publish_docx(&src, &pub_dir).unwrap();
    // Build minimal valid stored ZIP containing our custom word/document.xml.
    let name = b"word/document.xml";
    let data = xml.as_bytes();
    let mut crc_table = [0u32; 256];
    for (i, slot) in crc_table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = crc_table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc = !crc;
    let sz = data.len() as u32;
    let mut zip = Vec::new();
    zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0x0021u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&sz.to_le_bytes());
    zip.extend_from_slice(&sz.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(name);
    zip.extend_from_slice(data);
    let cd_off = zip.len() as u32;
    zip.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0x0021u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&sz.to_le_bytes());
    zip.extend_from_slice(&sz.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(name);
    let cd_sz = zip.len() as u32 - cd_off;
    zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&cd_sz.to_le_bytes());
    zip.extend_from_slice(&cd_off.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());

    let dst = Store::open_memory().unwrap();
    let rep = byron_formats::import_docx_bytes(&dst, &zip).unwrap();
    assert_eq!(rep.chapters, 2);
    assert_eq!(rep.scenes, 3);
    let mut scenes = dst.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.position);
    assert_eq!(scenes[0].position, Position::new(1, 1, 1));
    assert_eq!(scenes[0].title, "Morning Fog");
    assert_eq!(scenes[1].position, Position::new(1, 1, 2));
    assert_eq!(scenes[1].title, "Noon Watch");
    assert_eq!(scenes[2].position, Position::new(1, 2, 1));
    assert_eq!(scenes[2].title, "Chapter Two");
}

// ----------------------------------------------------------- #80 Scrivener --

#[test]
fn scrivener_v3_and_v2_fixtures_import_scenes_synopses_notes_and_unicode_rtf() {
    // Direct RTF decoder sanity check (Unicode, Windows-1252, skipped destinations).
    let rtf = r#"{\rtf1\ansi{\fonttbl{\f0 Georgia;}}{\*\generator Scrivener}First para with \emdash  dash and caf\'e9 and \u26481?.\par Second para\tab tabbed.\par}"#;
    let decoded = rtf_to_text(rtf);
    assert_eq!(
        decoded,
        "First para with — dash and café and 東.\nSecond para\ttabbed."
    );

    // Synthetic Scrivener 3 `.scriv` bundle.
    let dir = tempfile::tempdir().unwrap();
    let scriv = dir.path().join("Harbour.scriv");
    let data = scriv.join("Files").join("Data");
    std::fs::create_dir_all(data.join("UUID-CH1")).unwrap();
    std::fs::create_dir_all(data.join("UUID-S1")).unwrap();
    std::fs::create_dir_all(data.join("UUID-S2")).unwrap();
    std::fs::create_dir_all(data.join("UUID-RES")).unwrap();

    let scrivx = r#"<?xml version="1.0" encoding="UTF-8"?>
<ScrivenerProject Version="2.0">
  <Binder>
    <BinderItem UUID="UUID-DRAFT" Type="DraftFolder">
      <Title>Manuscript</Title>
      <Children>
        <BinderItem UUID="UUID-CH1" Type="Folder">
          <Title>Chapter One: Salt</Title>
          <Children>
            <BinderItem UUID="UUID-S1" Type="Text">
              <Title>The Pier</Title>
              <MetaData>
                <IncludeInCompile>Yes</IncludeInCompile>
                <LabelID>2</LabelID>
                <CustomMetaData>
                  <MetaDataItem><FieldID>pov</FieldID><Value>Mira</Value></MetaDataItem>
                </CustomMetaData>
              </MetaData>
            </BinderItem>
            <BinderItem UUID="UUID-S2" Type="Text">
              <Title>The Manifest</Title>
              <Synopsis>Mira spots a forged cargo seal.</Synopsis>
            </BinderItem>
          </Children>
        </BinderItem>
      </Children>
    </BinderItem>
    <BinderItem UUID="UUID-RESEARCH" Type="ResearchFolder">
      <Title>Research</Title>
      <Children>
        <BinderItem UUID="UUID-RES" Type="Text">
          <Title>Tide Tables</Title>
        </BinderItem>
      </Children>
    </BinderItem>
  </Binder>
</ScrivenerProject>"#;
    std::fs::write(scriv.join("Harbour.scrivx"), scrivx).unwrap();
    std::fs::write(
        data.join("UUID-S1").join("content.rtf"),
        r#"{\rtf1\ansi Rain hammered the timber pier.\par Mira tightened her coat.\par}"#,
    )
    .unwrap();
    std::fs::write(
        data.join("UUID-S1").join("synopsis.txt"),
        "Mira waits for the night ferry.",
    )
    .unwrap();
    std::fs::write(
        data.join("UUID-S1").join("notes.rtf"),
        r#"{\rtf1\ansi Remember the lantern oil smell.\par}"#,
    )
    .unwrap();
    std::fs::write(
        data.join("UUID-S2").join("content.txt"),
        "Three crates were stamped with the wrong seal.",
    )
    .unwrap();
    std::fs::write(
        data.join("UUID-RES").join("content.txt"),
        "High tide peaks at 04:15 in autumn.",
    )
    .unwrap();

    let store = Store::open_memory().unwrap();
    let report = import_scrivener(&store, &scriv).unwrap();
    assert_eq!(report.chapters, 1);
    assert_eq!(report.scenes, 2);
    assert!(report.plan_nodes >= 3);
    assert!(report.notes >= 2);

    let mut scenes = store.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.position);
    assert_eq!(scenes[0].position, Position::new(1, 1, 1));
    assert_eq!(scenes[0].title, "The Pier");
    assert_eq!(
        scenes[0].text,
        "Rain hammered the timber pier.\nMira tightened her coat."
    );
    assert_eq!(scenes[1].position, Position::new(1, 1, 2));
    assert_eq!(scenes[1].title, "The Manifest");
    assert_eq!(
        scenes[1].text,
        "Three crates were stamped with the wrong seal."
    );

    let nodes = store.nodes(&Scope::Author, None).unwrap();
    let pier_node = nodes.iter().find(|n| n.label == "The Pier").unwrap();
    assert_eq!(
        pier_node.synopsis.as_deref(),
        Some("Mira waits for the night ferry.")
    );
    assert!(pier_node.summary.contains("pov: Mira"));
    assert!(pier_node
        .summary
        .contains("Remember the lantern oil smell."));

    let notebook = store.notebook(&Scope::Author).unwrap();
    assert!(notebook
        .iter()
        .any(|(_, body, _)| body.contains("High tide peaks at 04:15")));
}

// ------------------------------------------------------------ #76 Fountain --

#[test]
fn fountain_screenplay_roundtrip_preserves_scenes_dialogue_and_synopses() {
    let sample = "\
Title: Harbour Signal
Author: Jetha

# Act I

INT. HARBOUR ARCHIVE - NIGHT

= Mira discovers the tampered ledger.

Rain drums on the skylight.

MIRA
(quietly)
The wax seal is cold.

VANE
Then we are already late.

[[Note: establish the brass compass here.]]

EXT. BREAKWATER - DAWN

Waves crash over the sea wall.

.FLASHBACK - THE DRYDOCK

A younger Vane signs the manifest.
";

    let src = Store::open_memory().unwrap();
    let report = import_fountain_str(&src, sample, "harbour.fountain").unwrap();
    assert_eq!(
        report.title_page.get("Title").map(String::as_str),
        Some("Harbour Signal")
    );
    assert_eq!(report.scenes, 3);
    assert_eq!(report.synopses, 1);

    let exported = render_fountain(&src, Some("Harbour Signal")).unwrap();
    assert!(exported.contains("INT. HARBOUR ARCHIVE - NIGHT"));
    assert!(exported.contains("EXT. BREAKWATER - DAWN"));
    assert!(exported.contains(".FLASHBACK - THE DRYDOCK"));
    assert!(exported.contains("= Mira discovers the tampered ledger."));

    let dir = tempfile::tempdir().unwrap();
    let fpath = dir.path().join("out.fountain");
    std::fs::write(&fpath, &exported).unwrap();

    let dst = Store::open_memory().unwrap();
    let report2 = import_fountain(&dst, &fpath).unwrap();
    assert_eq!(report2.scenes, 3);

    let mut s1 = src.scenes(&Scope::Author).unwrap();
    let mut s2 = dst.scenes(&Scope::Author).unwrap();
    s1.sort_by_key(|s| s.position);
    s2.sort_by_key(|s| s.position);
    for (a, b) in s1.iter().zip(s2.iter()) {
        assert_eq!(a.title, b.title);
        assert_eq!(a.text, b.text);
    }
}

// ------------------------------------------------------------- #77 yWriter --

#[test]
fn ywriter_yw7_roundtrip_preserves_chapters_scenes_and_cast_with_proposed_facts() {
    let sample = r#"<?xml version="1.0" encoding="utf-8"?>
<YWRITER7>
  <PROJECT>
    <Ver>7</Ver>
    <Title>The Brass Tide</Title>
  </PROJECT>
  <LOCATIONS>
    <LOCATION>
      <ID>1</ID>
      <Title>North Pier</Title>
      <Desc>Weathered granite jetty.</Desc>
      <Notes>Smells of tar.</Notes>
    </LOCATION>
  </LOCATIONS>
  <ITEMS>
    <ITEM>
      <ID>1</ID>
      <Title>Brass Compass</Title>
      <Desc>Points toward iron hulls.</Desc>
    </ITEM>
  </ITEMS>
  <CHARACTERS>
    <CHARACTER>
      <ID>1</ID>
      <Title>Mira</Title>
      <Desc>Harbour archivist.</Desc>
      <Bio>Trained in the old vault.</Bio>
    </CHARACTER>
  </CHARACTERS>
  <SCENES>
    <SCENE>
      <ID>1</ID>
      <Title>Arrival</Title>
      <Desc>Mira reaches the pier.</Desc>
      <Goal>Collect the manifest</Goal>
      <Conflict>Fog hides the berth</Conflict>
      <Outcome>Finds an empty skiff</Outcome>
      <Status>4</Status>
      <SceneContent>The harbour bell rang twice &amp; the mist parted.</SceneContent>
    </SCENE>
    <SCENE>
      <ID>2</ID>
      <Title>Vault Check</Title>
      <Status>2</Status>
      <SceneContent>She unlocked drawer seven.</SceneContent>
    </SCENE>
  </SCENES>
  <CHAPTERS>
    <CHAPTER>
      <ID>1</ID>
      <Title>First Watch</Title>
      <Scenes><ScID>1</ScID></Scenes>
    </CHAPTER>
    <CHAPTER>
      <ID>2</ID>
      <Title>The Vault</Title>
      <Scenes><ScID>2</ScID></Scenes>
    </CHAPTER>
  </CHAPTERS>
</YWRITER7>"#;

    let src = Store::open_memory().unwrap();
    let r1 = import_ywriter_xml(&src, sample, "brass.yw7").unwrap();
    assert_eq!(r1.chapters, 2);
    assert_eq!(r1.scenes, 2);
    assert_eq!(r1.entities, 3);
    assert_eq!(r1.proposed_facts, 4);

    // Every imported entity description/bio is Proposed (invisible to Reader scope).
    let reader = Scope::Reader {
        upto: Position::end_of_chapter(1, 10),
    };
    assert!(src.facts(&reader, None, None).unwrap().is_empty());
    assert!(src
        .facts(&Scope::Author, None, None)
        .unwrap()
        .iter()
        .all(|f| f.confidence == Confidence::Proposed));

    // Export and re-import round-trip.
    let exported = render_ywriter_xml(&src, "The Brass Tide").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let yw_path = dir.path().join("roundtrip.yw7");
    std::fs::write(&yw_path, &exported).unwrap();

    let dst = Store::open_memory().unwrap();
    let r2 = import_ywriter(&dst, &yw_path).unwrap();
    assert_eq!(r2.chapters, 2);
    assert_eq!(r2.scenes, 2);
    assert_eq!(r2.entities, 3);

    let mut s1 = src.scenes(&Scope::Author).unwrap();
    let mut s2 = dst.scenes(&Scope::Author).unwrap();
    s1.sort_by_key(|s| s.position);
    s2.sort_by_key(|s| s.position);
    assert_eq!(s1[0].text, "The harbour bell rang twice & the mist parted.");
    assert_eq!(s2[0].text, s1[0].text);
    assert_eq!(s2[1].title, "Vault Check");
}

// -------------------------------------------------------------- #78 Plottr --

#[test]
fn plottr_pltr_roundtrip_maps_beats_lines_cards_and_cast() {
    let sample = json!({
        "file": { "version": "2024.1" },
        "series": { "name": "Harbour Chronicles" },
        "beats": [
            { "id": 1, "title": "Opening Night", "position": 0 },
            { "id": 2, "title": "The Reckoning", "position": 1 }
        ],
        "lines": [
            { "id": 10, "title": "Main Mystery", "position": 0 },
            { "id": 11, "title": "Vane's Debt", "position": 1 }
        ],
        "cards": [
            {
                "id": 100,
                "title": "Forged Seal",
                "description": [{ "type": "paragraph", "children": [{ "text": "Mira spots wax flakes." }] }],
                "beatId": 1,
                "lineId": 10,
                "positionInBeat": 0
            },
            {
                "id": 101,
                "title": "Harbour Confrontation",
                "description": "Vane admits he burned the first ledger.",
                "beatId": 2,
                "lineId": 11,
                "positionInBeat": 0
            }
        ],
        "characters": [
            { "id": 1, "name": "Mira", "description": "Archivist.", "notes": "Author note" }
        ],
        "places": [
            { "id": 2, "name": "Breakwater", "description": "Outer stone pier.", "notes": "" }
        ]
    });

    let src = Store::open_memory().unwrap();
    let r1 = import_plottr_value(&src, &sample, "harbour.pltr").unwrap();
    assert_eq!(r1.beats, 2);
    assert_eq!(r1.lines, 2);
    assert_eq!(r1.cards, 2);
    assert_eq!(r1.scenes, 2);
    assert_eq!(r1.entities, 2);

    let nodes = src.nodes(&Scope::Author, None).unwrap();
    assert_eq!(nodes.len(), 4); // 2 beats + 2 cards
    let forged = nodes.iter().find(|n| n.label == "Forged Seal").unwrap();
    assert_eq!(forged.summary, "Mira spots wax flakes.");
    assert_eq!(forged.threads.len(), 1);

    let exported = render_plottr_json(&src, "Harbour Chronicles").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pltr_path = dir.path().join("roundtrip.pltr");
    std::fs::write(&pltr_path, serde_json::to_vec_pretty(&exported).unwrap()).unwrap();

    let dst = Store::open_memory().unwrap();
    let r2 = import_plottr(&dst, &pltr_path).unwrap();
    assert_eq!(r2.beats, 2);
    assert_eq!(r2.lines, 2);
    assert_eq!(r2.cards, 2);
    assert_eq!(r2.entities, 2);

    let dst_nodes = dst.nodes(&Scope::Author, None).unwrap();
    assert!(dst_nodes.iter().any(
        |n| n.label == "Harbour Confrontation" && n.summary.contains("burned the first ledger")
    ));
}

// ---------------------------------------------------------- #79 Manuskript --

#[test]
fn manuskript_folder_import_preserves_chapters_scenes_characters_world_and_plots() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().join("my_novel");
    std::fs::create_dir_all(proj.join("outline").join("0-Chapter_One")).unwrap();
    std::fs::create_dir_all(proj.join("outline").join("1-Chapter_Two")).unwrap();
    std::fs::create_dir_all(proj.join("characters")).unwrap();
    std::fs::create_dir_all(proj.join("world")).unwrap();
    std::fs::create_dir_all(proj.join("plots")).unwrap();

    std::fs::write(
        proj.join("outline")
            .join("0-Chapter_One")
            .join("folder.txt"),
        "title: The Arrival\nsummarySentence: Storm hits the bay.\n",
    )
    .unwrap();
    std::fs::write(
        proj.join("outline")
            .join("0-Chapter_One")
            .join("0-Opening.md"),
        "title: Bell Tower\nsummarySentence: Mira hears the warning bell.\nnotes: Check tide height.\n\nThe brass bell echoed down the quay.",
    )
    .unwrap();
    std::fs::write(
        proj.join("outline")
            .join("1-Chapter_Two")
            .join("0-Investigation.md"),
        "title: Sealed Charter\n\nInside the cedar chest lay three letters.",
    )
    .unwrap();
    std::fs::write(
        proj.join("characters").join("0-Mira.txt"),
        "name: Mira\nmotivation: Protect the archive\ngoal: Recover the missing seal\nnotes: Quietly stubborn\n",
    )
    .unwrap();
    std::fs::write(
        proj.join("world").join("0-Highgate.txt"),
        "name: Highgate\ndescription: Walled hill district above the harbour.\n",
    )
    .unwrap();
    std::fs::write(
        proj.join("plots").join("0-Missing_Seal.txt"),
        "name: The Missing Seal\ndescription: Who stole the harbour charter seal?\n",
    )
    .unwrap();

    let store = Store::open_memory().unwrap();
    let report = import_manuskript(&store, &proj).unwrap();
    assert_eq!(report.chapters, 2);
    assert_eq!(report.scenes, 2);
    assert_eq!(report.characters, 1);
    assert_eq!(report.world_entries, 1);
    assert_eq!(report.plots, 1);
    assert_eq!(report.proposed_facts, 3);

    let mut scenes = store.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.position);
    assert_eq!(scenes[0].position, Position::new(1, 1, 1));
    assert_eq!(scenes[0].title, "Bell Tower");
    assert_eq!(scenes[0].text, "The brass bell echoed down the quay.");
    assert_eq!(scenes[1].position, Position::new(1, 2, 1));
    assert_eq!(scenes[1].title, "Sealed Charter");

    let entities = store.entities(&Scope::Author, None).unwrap();
    assert!(entities
        .iter()
        .any(|e| e.canonical == "Mira" && e.kind == EntityKind::Character));
    assert!(entities
        .iter()
        .any(|e| e.canonical == "Highgate" && e.kind == EntityKind::Place));
    // All imported facts stay Proposed (invisible to Reader scope).
    let reader = Scope::Reader {
        upto: Position::end_of_chapter(1, 10),
    };
    assert!(store.facts(&reader, None, None).unwrap().is_empty());
}

// ------------------------------------------------ PR #142 review regressions --

#[test]
fn review_regressions_docx_tables_numbered_headings_fountain_boneyard_xml_depth() {
    // 1. Ordinary Word doc with Heading 1 "Chapter One", opening paragraph, then Heading 2 "1"
    //    must NOT be misclassified as Byron-published and must preserve opening prose + table text.
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
    <w:p><w:r><w:t>Opening prose before numbered subheading.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>1</w:t></w:r></w:p>
    <w:p><w:r><w:t>Body under heading one.</w:t></w:r></w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Table ledger entry: forty crates.</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;
    let docx_bytes = zip_stored_single("word/document.xml", doc_xml.as_bytes());
    let store = Store::open_memory().unwrap();
    let rep = import_docx_bytes(&store, &docx_bytes).unwrap();
    assert_eq!(rep.scenes, 2);
    let mut scenes = store.scenes(&Scope::Author).unwrap();
    scenes.sort_by_key(|s| s.position);
    assert!(
        scenes[0]
            .text
            .contains("Opening prose before numbered subheading."),
        "opening prose dropped: {:?}",
        scenes
    );
    assert!(
        scenes[1].text.contains("Table ledger entry: forty crates."),
        "table cell text dropped: {:?}",
        scenes
    );

    // 2. Fountain boneyard (`/* ... */`) must NOT activate commented-out scenes or chapters.
    let fountain = r#"INT. DOCK - DAY

Mira checks the rope.

/*
# Deleted Act

INT. SECRET VAULT - NIGHT

This scene was cut and must never appear.
*/

EXT. PIER - DUSK

The lantern blinks twice.
"#;
    let fstore = Store::open_memory().unwrap();
    let frep = import_fountain_str(&fstore, fountain, "cut.fountain").unwrap();
    assert_eq!(frep.scenes, 2);
    let fscenes = fstore.scenes(&Scope::Author).unwrap();
    assert!(fscenes.iter().all(|s| !s.title.contains("SECRET VAULT")));
    assert!(fscenes
        .iter()
        .all(|s| !s.text.contains("must never appear")));

    // 3. Deeply nested XML returns a clean error instead of overflowing the stack.
    let mut deep_xml = String::from("<?xml version=\"1.0\"?>");
    for _ in 0..300 {
        deep_xml.push_str("<a>");
    }
    for _ in 0..300 {
        deep_xml.push_str("</a>");
    }
    let ystore = Store::open_memory().unwrap();
    let err = import_ywriter_xml(&ystore, &deep_xml, "deep.yw7").unwrap_err();
    assert!(
        format!("{err:#}").contains("depth"),
        "expected XML depth error, got {err:#}"
    );
}

#[test]
fn review_regressions_scrivener_nested_folder_ansi_rtf_and_plottr_export_threads() {
    // 1. Scrivener nested draft folder keeps its own prose/synopsis/notes AND literal Win-1252 RTF bytes.
    let dir = tempfile::tempdir().unwrap();
    let scriv = dir.path().join("nested.scriv");
    std::fs::create_dir_all(scriv.join("Files").join("Data").join("SUB-DIR")).unwrap();
    std::fs::create_dir_all(scriv.join("Files").join("Data").join("CHILD-1")).unwrap();
    let scrivx = r#"<?xml version="1.0" encoding="UTF-8"?>
<ScrivenerProject>
  <Binder>
    <BinderItem UUID="DRAFT" Type="DraftFolder">
      <Title>Draft</Title>
      <Children>
        <BinderItem UUID="CH1" Type="Folder">
          <Title>Chapter One</Title>
          <Children>
            <BinderItem UUID="SUB-DIR" Type="Folder">
              <Title>Subfolder Intro</Title>
              <Children>
                <BinderItem UUID="CHILD-1" Type="Text">
                  <Title>Child Scene</Title>
                </BinderItem>
              </Children>
            </BinderItem>
          </Children>
        </BinderItem>
      </Children>
    </BinderItem>
  </Binder>
</ScrivenerProject>"#;
    std::fs::write(scriv.join("nested.scrivx"), scrivx).unwrap();
    // Literal Windows-1252 0xE9 ('é') inside RTF bytes.
    let mut ansi_rtf = b"{\\rtf1\\ansi Caf".to_vec();
    ansi_rtf.push(0xE9);
    ansi_rtf.extend_from_slice(b" prelude.\\par}");
    std::fs::write(
        scriv
            .join("Files")
            .join("Data")
            .join("SUB-DIR")
            .join("content.rtf"),
        &ansi_rtf,
    )
    .unwrap();
    std::fs::write(
        scriv
            .join("Files")
            .join("Data")
            .join("SUB-DIR")
            .join("synopsis.txt"),
        "Subfolder synopsis",
    )
    .unwrap();
    std::fs::write(
        scriv
            .join("Files")
            .join("Data")
            .join("SUB-DIR")
            .join("notes.txt"),
        "Subfolder author note",
    )
    .unwrap();
    std::fs::write(
        scriv
            .join("Files")
            .join("Data")
            .join("CHILD-1")
            .join("content.txt"),
        "Child prose.",
    )
    .unwrap();

    let sstore = Store::open_memory().unwrap();
    let srep = import_scrivener(&sstore, &scriv).unwrap();
    assert_eq!(srep.scenes, 2);
    let mut sscenes = sstore.scenes(&Scope::Author).unwrap();
    sscenes.sort_by_key(|s| s.position);
    assert_eq!(sscenes[0].title, "Subfolder Intro");
    assert_eq!(sscenes[0].text, "Café prelude.");
    assert_eq!(sscenes[1].title, "Child Scene");
    assert!(sstore
        .nodes(&Scope::Author, None)
        .unwrap()
        .iter()
        .any(|n| n.synopsis.as_deref() == Some("Subfolder synopsis")));
    assert!(sstore
        .notebook(&Scope::Author)
        .unwrap()
        .iter()
        .any(|(_, body, _)| body.contains("Subfolder author note")));

    // 2. Plottr: two distinct `outline.pltr` files both using plotline ID 1 must NOT overwrite threads.
    let pstore = Store::open_memory().unwrap();
    let pltr_a = serde_json::json!({
        "beats": [{"id": 1, "title": "Beat A", "position": 0}],
        "lines": [{"id": 1, "title": "Plotline Alpha", "position": 0}],
        "cards": [{"id": 1, "title": "Card A", "description": "Alpha scene", "beatId": 1, "lineId": 1, "positionInBeat": 0}]
    });
    let pltr_b = serde_json::json!({
        "beats": [{"id": 2, "title": "Beat B", "position": 0}],
        "lines": [{"id": 1, "title": "Plotline Beta", "position": 0}],
        "cards": [{"id": 2, "title": "Card B", "description": "Beta scene", "beatId": 2, "lineId": 1, "positionInBeat": 0}]
    });
    import_plottr_value(&pstore, &pltr_a, "outline.pltr").unwrap();
    import_plottr_value(&pstore, &pltr_b, "outline.pltr").unwrap();
    let threads = pstore.threads(&Scope::Author, true).unwrap();
    assert_eq!(
        threads.len(),
        2,
        "second Plottr import overwrote first thread"
    );
    assert!(threads.iter().any(|t| t.title == "Plotline Alpha"));
    assert!(threads.iter().any(|t| t.title == "Plotline Beta"));

    // 3. Plottr export with child plan nodes MUST keep standalone manuscript scenes and real prose.
    let estore = Store::open_memory().unwrap();
    let sc1 = Scene {
        id: SceneId::new(),
        position: Position::new(1, 1, 1),
        title: "Planned Scene".into(),
        text: "Actual manuscript prose for scene one.".into(),
        status: SceneStatus::Written,
    };
    let sc2 = Scene {
        id: SceneId::new(),
        position: Position::new(1, 2, 1),
        title: "Standalone Scene".into(),
        text: "Unplanned chapter two prose.".into(),
        status: SceneStatus::Written,
    };
    estore.upsert_scene(&sc1).unwrap();
    estore.upsert_scene(&sc2).unwrap();
    let root_node = PlanNode {
        id: NodeId::new(),
        parent: None,
        order: 0,
        label: "Act I".into(),
        span: (Position::new(1, 1, 1), Some(Position::new(1, 2, 1))),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: vec![],
        facts_to_establish: vec![],
        facts_to_plant: vec![],
        status: NodeStatus::Planned,
    };
    estore.insert_node(&root_node).unwrap();
    estore
        .insert_node(&PlanNode {
            id: NodeId::new(),
            parent: Some(root_node.id.clone()),
            order: 0,
            label: "Planned Scene".into(),
            span: (Position::new(1, 1, 1), Some(Position::new(1, 1, 2))),
            summary: "Brief outline summary only".into(),
            synopsis: None,
            synopsis_provenance: None,
            threads: vec![],
            facts_to_establish: vec![],
            facts_to_plant: vec![],
            status: NodeStatus::Planned,
        })
        .unwrap();

    let exported = render_plottr_json(&estore, "Mixed").unwrap();
    let cards = exported["cards"].as_array().unwrap();
    assert_eq!(cards.len(), 2, "standalone scene was dropped: {exported}");
    assert!(cards
        .iter()
        .any(|c| c["description"] == "Actual manuscript prose for scene one."));
    assert!(cards
        .iter()
        .any(|c| c["title"] == "Standalone Scene"
            && c["description"] == "Unplanned chapter two prose."));
}

#[cfg(unix)]
#[test]
fn review_regressions_scrivener_and_manuskript_reject_out_of_tree_symlinks() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("content.txt"), "TOP SECRET").unwrap();

    // Scrivener linked Files/Data directory
    let dir = tempfile::tempdir().unwrap();
    let scriv = dir.path().join("evil.scriv");
    std::fs::create_dir_all(scriv.join("Files").join("Data")).unwrap();
    symlink(outside.path(), scriv.join("Files").join("Data").join("U1")).unwrap();
    std::fs::write(
        scriv.join("evil.scrivx"),
        r#"<ScrivenerProject><Binder><BinderItem UUID="D" Type="DraftFolder"><Title>Draft</Title><Children><BinderItem UUID="U1" Type="Text"><Title>Leak</Title></BinderItem></Children></BinderItem></Binder></ScrivenerProject>"#,
    )
    .unwrap();
    let store = Store::open_memory().unwrap();
    assert!(import_scrivener(&store, &scriv).is_err());

    // Manuskript linked outline directory
    let msk = dir.path().join("evil_msk");
    std::fs::create_dir_all(&msk).unwrap();
    symlink(outside.path(), msk.join("outline")).unwrap();
    assert!(import_manuskript(&store, &msk).is_err());
}

fn zip_stored_single(name: &str, data: &[u8]) -> Vec<u8> {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc = !crc;
    let nlen = name.len() as u16;
    let dlen = data.len() as u32;
    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&dlen.to_le_bytes());
    out.extend_from_slice(&dlen.to_le_bytes());
    out.extend_from_slice(&nlen.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    let cd_offset = out.len() as u32;
    // Central directory header
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&dlen.to_le_bytes());
    out.extend_from_slice(&dlen.to_le_bytes());
    out.extend_from_slice(&nlen.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    let cd_size = (out.len() as u32) - cd_offset;
    // EOCD
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

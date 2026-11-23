//! Markdown manuscript import and publish (TDD Appendix A: `byron import md`).

mod common;

use byron_core::model::SceneStatus;
use byron_core::{Position, Scope, Store};
use byron_formats::{import_markdown, publish_markdown};
use common::*;

#[test]
fn import_markdown_unicode_headings_and_positions() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("manuscript");
    write_file(
        &ms.join("01-opening.md"),
        "Zoë arrived at the café — 东京 Narrows — 🌊 tide high.\n\nNaïve résumé in hand, she waited.",
    );
    write_file(
        &ms.join("02-storm.md"),
        "## The barometer falls\n\nRain chewed the windows.\n\n## Aftermath\n\nThe tide kept its promise.",
    );
    write_file(&ms.join("03-empty.md"), "## Blank scene\n");

    let scenes = import_markdown(&store, &ms).unwrap();
    assert_eq!(scenes, 4, "2 + 2 + 1 heading-started scenes");

    let all = store.scenes(&Scope::Author).unwrap();
    let by_pos = |p: &str| {
        let want = Position::parse(p).unwrap();
        all.iter()
            .find(|s| s.position == want)
            .unwrap_or_else(|| panic!("no scene at {p}"))
    };
    let s1 = by_pos("1.1.1");
    assert_eq!(s1.title, "");
    assert_eq!(
        s1.text,
        "Zoë arrived at the café — 东京 Narrows — 🌊 tide high.\n\nNaïve résumé in hand, she waited."
    );
    let s2 = by_pos("1.2.1");
    assert_eq!(s2.title, "The barometer falls");
    assert_eq!(s2.text, "Rain chewed the windows.");
    let s3 = by_pos("1.2.2");
    assert_eq!(s3.title, "Aftermath");
    assert_eq!(s3.text, "The tide kept its promise.");
    let s4 = by_pos("1.3.1");
    assert_eq!(s4.title, "Blank scene");
    assert_eq!(s4.text, "");

    // Chunks exist for non-empty scenes with paragraph indices.
    let chunks = store.chunks(&Scope::Author, None).unwrap();
    assert!(chunks
        .iter()
        .any(|c| c.text.contains("Zoë") && c.position.para == Some(1)));
    assert_eq!(s4.status, SceneStatus::Written);
}

#[test]
fn import_markdown_front_matter_scene_file() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("scenes");
    write_file(
        &ms.join("scene-x.md"),
        "---\n{\"scene_id\":\"01JBYRONFIXEDSCENEID000000\",\"position\":\"2.5.1\",\"title\":\"Preset\",\"status\":\"drafting\"}\n---\n\nImported body.\n\nSecond paragraph.",
    );
    write_file(&ms.join("chapter.md"), "Plain chapter text.");

    let n = import_markdown(&store, &ms).unwrap();
    assert_eq!(n, 2);
    let all = store.scenes(&Scope::Author).unwrap();
    let preset = all
        .iter()
        .find(|s| s.id.0 == "01JBYRONFIXEDSCENEID000000")
        .expect("front-matter scene id must be reused");
    assert_eq!(preset.position, Position::parse("2.5.1").unwrap());
    assert_eq!(preset.title, "Preset");
    assert_eq!(preset.status, SceneStatus::Drafting);
    assert_eq!(preset.text, "Imported body.\n\nSecond paragraph.");
    // The plain chapter file is chapter 1 (front-matter files do not
    // advance the chapter counter).
    assert!(all.iter().any(
        |s| s.position == Position::parse("1.1.1").unwrap() && s.text == "Plain chapter text."
    ));
}

#[test]
fn publish_then_reimport_roundtrips_titles_and_text() {
    let store = Store::open_memory().unwrap();
    let src = tempfile::tempdir().unwrap();
    let ms = src.path().join("ms");
    write_file(
        &ms.join("01-a.md"),
        "## First\n\nAlpha pára — one.\n\nAlpha two.\n\n## Second\n\nBeta text.",
    );
    import_markdown(&store, &ms).unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("published");
    publish_markdown(&store, &out).unwrap();

    let fresh = Store::open_memory().unwrap();
    import_markdown(&fresh, &out).unwrap();
    let mut a = store.scenes(&Scope::Author).unwrap();
    let mut b = fresh.scenes(&Scope::Author).unwrap();
    a.sort_by_key(|s| (s.position, s.id.0.clone()));
    b.sort_by_key(|s| (s.position, s.id.0.clone()));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!(x.title, y.title);
        assert_eq!(x.text, y.text, "text must roundtrip verbatim");
        assert_eq!(x.position, y.position, "positions must be preserved");
        assert_eq!(x.id, y.id, "scene ids must be preserved");
    }
}

#[test]
fn publish_is_lossless_for_hash_headings_unicode_and_whitespace() {
    // Arbitrary author prose: `#` headings, Unicode, leading/trailing
    // blank lines and trailing spaces must all survive publish + re-import
    // byte-exactly (#14 correction 3 — publish must never reject Markdown).
    let store = Store::open_memory().unwrap();
    let texts = [
        "Fine paragraph.\n\n# not a heading, a plot\n\nMore prose.",
        "Zoë 🌊 arrived at 东京 café.\n\nThe tide — Naïve — kept its promise.   \n",
        "\n\nLeading blank lines and\ttabs are content.\n",
        "Ends without newline",
        "line one\r\n\r\nline three",
        "###\n\nA line of only hashes is still prose here.",
    ];
    for (i, text) in texts.iter().enumerate() {
        store
            .upsert_scene(&byron_core::model::Scene {
                id: byron_core::SceneId::new(),
                position: Position::parse(&format!("1.{}.1", i + 1)).unwrap(),
                title: format!("Scene {i} 中文"),
                text: (*text).into(),
                status: SceneStatus::Written,
            })
            .unwrap();
    }
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("published");
    publish_markdown(&store, &out).unwrap();

    let fresh = Store::open_memory().unwrap();
    let n = import_markdown(&fresh, &out).unwrap();
    assert_eq!(n, texts.len(), "one scene per published file");
    let mut a = store.scenes(&Scope::Author).unwrap();
    let mut b = fresh.scenes(&Scope::Author).unwrap();
    a.sort_by_key(|s| (s.position, s.id.0.clone()));
    b.sort_by_key(|s| (s.position, s.id.0.clone()));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!(x.id, y.id);
        assert_eq!(x.position, y.position);
        assert_eq!(x.title, y.title);
        assert_eq!(x.status, y.status);
        assert_eq!(x.text, y.text, "prose must roundtrip byte-exactly");
    }
}

#[test]
fn publish_refuses_nonempty_target_and_writes_front_matter_files() {
    let store = Store::open_memory().unwrap();
    store
        .upsert_scene(&byron_core::model::Scene {
            id: byron_core::SceneId::new(),
            position: Position::parse("1.1.1").unwrap(),
            title: "One".into(),
            text: "Hello.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("pub");
    publish_markdown(&store, &out).unwrap();
    // Published scenes carry explicit ids/positions in front matter.
    let published = std::fs::read_dir(out.join("prose/book-01/ch-000001"))
        .unwrap()
        .count();
    assert_eq!(published, 1);
    let body = std::fs::read_to_string(out.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    assert!(body.starts_with("---\n{"), "front matter first: {body}");

    let before = out.clone();
    assert!(publish_markdown(&store, &out).is_err(), "non-empty refused");
    assert!(
        std::fs::read_dir(&before).unwrap().count() > 0,
        "target untouched"
    );
}

#[test]
fn import_markdown_missing_dir_errors() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    assert!(import_markdown(&store, &tmp.path().join("nope")).is_err());
}

// ---------- #14 follow-up: atomicity, append, collisions, safe input ----------

#[test]
fn malformed_later_markdown_file_rolls_back_the_whole_import() {
    // A valid file followed by a malformed one must leave the store exactly
    // as it was: no partial scenes, existing data untouched.
    let store = Store::open_memory().unwrap();
    store.capture_note("Keep this").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");
    write_file(&ms.join("a.md"), "# Good\nProse");
    write_file(&ms.join("b.md"), "---\nnot valid metadata\n---\nBad");

    assert!(import_markdown(&store, &ms).is_err());
    assert!(
        store.scenes(&Scope::Author).unwrap().is_empty(),
        "a failed import must leave no partial scenes"
    );
    assert_eq!(store.notebook(&Scope::Author).unwrap()[0].1, "Keep this");
}

#[test]
fn collision_in_later_markdown_file_rolls_back_earlier_files() {
    // The first file is valid, the second front-matter file claims a
    // position already occupied by a different scene: the whole import must
    // fail before any write lands.
    let store = Store::open_memory().unwrap();
    store
        .upsert_scene(&byron_core::model::Scene {
            id: byron_core::SceneId::from_string("seed-scene-a"),
            position: Position::parse("1.1.1").unwrap(),
            title: "Seed".into(),
            text: "Seed prose.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");
    write_file(&ms.join("a.md"), "# First file\nFresh prose.");
    write_file(
        &ms.join("b.md"),
        "---\n{\"scene_id\":\"other-scene-b\",\"position\":\"1.2.1\",\"title\":\"Clash\",\"status\":\"written\"}\n---\n\nClash body.",
    );
    // Occupy 1.2.1 with a different scene id first.
    store
        .upsert_scene(&byron_core::model::Scene {
            id: byron_core::SceneId::from_string("occupant-c"),
            position: Position::parse("1.2.1").unwrap(),
            title: "Occupant".into(),
            text: "Occupied.".into(),
            status: SceneStatus::Written,
        })
        .unwrap();

    assert!(import_markdown(&store, &ms).is_err());
    let scenes = store.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 2, "seed rows only; import fully rolled back");
    assert!(scenes.iter().all(|s| s.id.0 != "other-scene-b"));
}

#[test]
fn second_manuscript_appends_after_existing_book_one_chapters() {
    // Importing another plain-markdown manuscript must append after the
    // existing book-1 chapters — never restart at 1.1.1 (#14 follow-up 2).
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("first", "First manuscript"),
        ("second", "Second manuscript"),
    ] {
        let input = tmp.path().join(name);
        write_file(&input.join("chapter.md"), &format!("# {name}\n{body}"));
        import_markdown(&store, &input).unwrap();
    }
    let scenes = store.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 2);
    assert_ne!(
        scenes[0].position, scenes[1].position,
        "position-derived prose file names would overwrite one scene"
    );

    // Both scenes must survive an archive roundtrip.
    let out = tmp.path().join("archive");
    byron_formats::export_series(&store, &Scope::Author, &out).unwrap();
    let restored = Store::open_memory().unwrap();
    byron_formats::import_series(&restored, &out).unwrap();
    let prose: Vec<String> = restored
        .scenes(&Scope::Author)
        .unwrap()
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert!(prose.iter().any(|t| t.contains("First manuscript")));
    assert!(prose.iter().any(|t| t.contains("Second manuscript")));
}

#[test]
fn front_matter_position_rules_against_existing_store() {
    // Different scene id at an occupied position -> rejected (store
    // untouched). Same scene id -> intentional update, applied.
    let store = Store::open_memory().unwrap();
    let mk = |id: &str, text: &str| {
        format!(
            "---\n{{\"scene_id\":\"{id}\",\"position\":\"1.1.1\",\"title\":\"T\",\"status\":\"written\"}}\n---\n\n{text}"
        )
    };
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");

    write_file(&ms.join("s.md"), &mk("scene-a", "Original."));
    import_markdown(&store, &ms).unwrap();
    assert_eq!(store.scenes(&Scope::Author).unwrap().len(), 1);

    // Different id at 1.1.1: rejected, store unchanged.
    write_file(&ms.join("s.md"), &mk("scene-b", "Intruder."));
    assert!(import_markdown(&store, &ms).is_err());
    let scenes = store.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].id.0, "scene-a");
    assert_eq!(scenes[0].text, "Original.");

    // Same id at 1.1.1: intentional update.
    write_file(&ms.join("s.md"), &mk("scene-a", "Revised."));
    import_markdown(&store, &ms).unwrap();
    let scenes = store.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].text, "Revised.");
}

// Creating symlinks needs elevated rights on Windows; exercised on Unix.
#[cfg(unix)]
#[test]
fn markdown_import_rejects_symlinked_files_and_directories() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    write_file(&outside.join("real.md"), "# Outside\nShould not load.");

    let ms = tmp.path().join("ms");
    write_file(&ms.join("good.md"), "# Good\nProse.");
    std::os::unix::fs::symlink(outside.join("real.md"), ms.join("link.md")).unwrap();
    assert!(
        import_markdown(&store, &ms).is_err(),
        "symlinked manuscript files must be rejected"
    );
    assert!(store.scenes(&Scope::Author).unwrap().is_empty());

    // A symlinked directory must not be walked either.
    let ms2 = tmp.path().join("ms2");
    write_file(&ms2.join("good.md"), "# Good\nProse.");
    std::os::unix::fs::symlink(&outside, ms2.join("linkdir")).unwrap();
    assert!(import_markdown(&store, &ms2).is_err());
}

#[test]
fn markdown_import_rejects_oversized_files_before_reading() {
    // The size limit must be enforced from metadata BEFORE the file is read
    // into memory (sparse file: cheap to create, huge to read).
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");
    let big = ms.join("big.md");
    write_file(&big, "# Big\n");
    // `write`, not `append`: Windows refuses to resize through an
    // append-only handle.
    let f = std::fs::OpenOptions::new().write(true).open(&big).unwrap();
    f.set_len(byron_formats::import::MAX_FILE_BYTES + 1)
        .unwrap();
    drop(f);

    let started = std::time::Instant::now();
    let err = import_markdown(&store, &ms).unwrap_err();
    assert!(
        err.to_string().contains("limit") || err.to_string().contains("size"),
        "expected a size-limit rejection, got: {err}"
    );
    assert!(
        started.elapsed().as_secs() < 10,
        "size must be checked before reading, not after"
    );
    assert!(store.scenes(&Scope::Author).unwrap().is_empty());
}

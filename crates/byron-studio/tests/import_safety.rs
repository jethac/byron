use byron_studio::*;

#[test]
fn importing_another_manuscript_preserves_all_scenes_at_distinct_positions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_memory().unwrap();
    for (name, body) in [
        ("first", "First manuscript"),
        ("second", "Second manuscript"),
    ] {
        let input = dir.path().join(name);
        std::fs::create_dir(&input).unwrap();
        std::fs::write(input.join("chapter.md"), format!("# {name}\n{body}")).unwrap();
        byron_formats::import_markdown(&store, &input).unwrap();
    }
    let scenes = store.scenes(&Scope::Author).unwrap();
    assert_eq!(scenes.len(), 2);
    assert_ne!(
        scenes[0].position, scenes[1].position,
        "export uses position-derived filenames: duplicates lose scenes"
    );
    let output = dir.path().join("archive");
    byron_formats::export_series(&store, &Scope::Author, &output).unwrap();
    let restored = Store::open_memory().unwrap();
    byron_formats::import_series(&restored, &output).unwrap();
    let prose: Vec<_> = restored
        .scenes(&Scope::Author)
        .unwrap()
        .into_iter()
        .map(|scene| scene.text)
        .collect();
    assert!(prose.iter().any(|text| text.contains("First manuscript")));
    assert!(prose.iter().any(|text| text.contains("Second manuscript")));
}

#[test]
fn malformed_later_markdown_file_does_not_partially_modify_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_memory().unwrap();
    store.capture_note("Keep this").unwrap();
    std::fs::write(dir.path().join("a.md"), "# Good\nProse").unwrap();
    std::fs::write(dir.path().join("b.md"), "---\nnot valid metadata\n---\nBad").unwrap();
    assert!(byron_formats::import_markdown(&store, dir.path()).is_err());
    assert!(
        store.scenes(&Scope::Author).unwrap().is_empty(),
        "a failed import must leave no partial scenes"
    );
    assert_eq!(store.notebook(&Scope::Author).unwrap()[0].1, "Keep this");
}

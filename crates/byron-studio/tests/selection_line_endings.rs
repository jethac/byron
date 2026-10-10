use byron_studio::*;

#[test]
fn dom_offsets_after_windows_line_endings_select_the_intended_prose() {
    let dir = tempfile::tempdir().unwrap();
    let project = StudioProject::create(&dir.path().join("story"), "Story", "original").unwrap();
    let snapshot = project.create_scene("Scene", "1.1.1").unwrap();
    let id = snapshot.scenes[0].id.clone();
    let original = "First line.\r\n\r\nSecond phrase.";
    project.save_scene(&id, original).unwrap();
    // HTML textarea.value is "First line.\n\nSecond phrase."; 'Second' starts at13.
    let snapshot = project
        .mark_selection(MarkerSelection {
            scene_id: id,
            start: 13,
            end: 19,
            kind: MarkerKind::Note,
            note: "Second word".into(),
            thread: None,
            fact: None,
            proposal_id: None,
            clear_thread: false,
            clear_fact: false,
        })
        .unwrap();
    let marker = &snapshot.markers[0];
    let chunk = project.store().chunk(&marker.span.chunk).unwrap().unwrap();
    assert_eq!(
        &chunk.text[marker.span.byte_start..marker.span.byte_end],
        "Second"
    );
    assert_eq!(snapshot.scenes[0].text, original);
}

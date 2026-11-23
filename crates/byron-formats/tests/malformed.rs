//! Malformed interchange must be rejected before touching the store
//! (plan review focus #3: "Malformed interchange and path traversal must
//! not corrupt an existing series").

mod common;

use byron_core::{Scope, Store};
use byron_formats::{export_series, import_series};
use common::*;

fn export_rich(dir: &std::path::Path) -> std::path::PathBuf {
    let (store, _rich) = rich_store();
    let kit = dir.join("kit.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    kit
}

fn assert_store_untouched(store: &Store, before: &Counts) {
    let after = counts(store);
    assert_eq!(before.entities, after.entities, "entities changed");
    assert_eq!(before.aliases, after.aliases, "aliases changed");
    assert_eq!(before.facts, after.facts, "facts changed");
    assert_eq!(before.threads, after.threads, "threads changed");
    assert_eq!(before.scenes, after.scenes, "scenes changed");
    assert_eq!(before.chunks, after.chunks, "chunks changed");
}

#[test]
fn missing_manifest_rejected_and_store_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    std::fs::remove_file(kit.join("byron.json")).unwrap();

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("byron.json"), "{err}");
    assert_store_untouched(&store, &before);
}

#[test]
fn unsupported_version_rejected_before_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kit.join("byron.json")).unwrap()).unwrap();
    let mut bumped = manifest.clone();
    bumped["version"] = serde_json::json!("9.9");
    std::fs::write(
        kit.join("byron.json"),
        serde_json::to_vec_pretty(&bumped).unwrap(),
    )
    .unwrap();

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("9.9"), "{err}");
    assert_store_untouched(&store, &before);
}

#[test]
fn wrong_format_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kit.join("byron.json")).unwrap()).unwrap();
    let mut swapped = manifest;
    swapped["format"] = serde_json::json!("not-byron");
    std::fs::write(
        kit.join("byron.json"),
        serde_json::to_vec_pretty(&swapped).unwrap(),
    )
    .unwrap();
    let store = Store::open_memory().unwrap();
    assert!(import_series(&store, &kit).is_err());
}

#[test]
fn project_manifest_is_not_an_interchange_manifest() {
    // Type-specific readers must reject the other format (#14 correction 5).
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("mixed");
    write_file(
        &dir.join("byron.json"),
        r#"{"format":"byron-project","version":"0.1","title":"X","kind":"original"}"#,
    );
    let err = byron_formats::read_canon_manifest(&dir).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("byron-canon") || msg.contains("format"),
        "interchange reader must reject a project manifest: {msg}"
    );
    let store = Store::open_memory().unwrap();
    let err = import_series(&store, &dir).unwrap_err();
    assert!(
        err.to_string().contains("byron-canon") || err.to_string().contains("format"),
        "{err}"
    );
}

#[test]
fn interchange_manifest_is_not_a_project_manifest() {
    // Type-specific readers must reject the other format (#14 correction 5).
    // The manifest carries title/kind as extension keys so it would
    // deserialize as a project manifest; only the format check rejects it.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("kit.byron");
    write_file(
        &dir.join("byron.json"),
        r#"{"format":"byron-canon","version":"0.1","series":{},"title":"X","kind":"original"}"#,
    );
    let err = match byron_formats::read_project_manifest(&dir) {
        Err(e) => e,
        Ok(_) => panic!("project reader must reject an interchange manifest"),
    };
    let msg = err.to_string();
    assert!(
        msg.contains("byron-project"),
        "project reader must reject an interchange manifest: {msg}"
    );
    let err = match byron_formats::open_project(&dir) {
        Err(e) => e,
        Ok(_) => panic!("open_project must reject an interchange folder"),
    };
    let msg = format!("{err:#}");
    assert!(
        msg.contains("byron-project"),
        "open_project must reject an interchange folder: {msg}"
    );
}

#[test]
fn unknown_entries_in_private_lanes_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    write_file(&kit.join("notebook/stray.txt"), "x");
    let store = Store::open_memory().unwrap();
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("stray"), "{err}");
}

#[test]
fn malformed_jsonl_rejected_before_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let entities = std::fs::read_to_string(kit.join("entities.jsonl")).unwrap();
    let mut lines: Vec<String> = entities.lines().map(String::from).collect();
    lines.insert(1, "{ this is not json".into());
    std::fs::write(kit.join("entities.jsonl"), lines.join("\n")).unwrap();

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("entities.jsonl"), "{err}");
    assert_store_untouched(&store, &before);
}

#[test]
fn dangling_references_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());

    // Point one alias at an entity id that exists nowhere.
    let aliases = std::fs::read_to_string(kit.join("aliases.jsonl")).unwrap();
    let mut rows: Vec<serde_json::Value> = aliases
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    rows[0]["entity"] = serde_json::json!("01NOENTITY00000000000000000");
    let text: Vec<String> = rows.iter().map(|v| v.to_string()).collect();
    std::fs::write(kit.join("aliases.jsonl"), text.join("\n")).unwrap();

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(
        err.to_string().contains("01NOENTITY00000000000000000"),
        "{err}"
    );
    assert_store_untouched(&store, &before);
}

#[test]
fn unexpected_files_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    write_file(&kit.join("prose/evil.md"), "# sneaky");

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("evil.md"), "{err}");
    assert_store_untouched(&store, &before);
}

// Creating symlinks needs elevated rights on Windows; the walker's symlink
// refusal is platform-independent code, exercised here on Unix.
#[cfg(unix)]
#[test]
fn symlinked_data_file_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let target = tmp.path().join("outside.txt");
    std::fs::write(&target, "secret").unwrap();
    std::fs::remove_file(kit.join("aliases.jsonl")).unwrap();
    std::os::unix::fs::symlink(&target, kit.join("aliases.jsonl")).unwrap();

    let store = Store::open_memory().unwrap();
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("aliases.jsonl"), "{err}");
}

#[test]
fn traversal_style_names_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    // A directory component with non-digit characters where the pattern
    // demands digits: the walker must refuse it rather than follow it.
    write_file(&kit.join("prose/book-01/ch-..-1/scene-0001.md"), "x");

    let store = Store::open_memory().unwrap();
    let before = counts(&store);
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("ch-..-1"), "{err}");
    assert_store_untouched(&store, &before);
}

#[test]
fn position_overflow_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    write_file(
        &kit.join("prose/book-01/ch-99999999999999/scene-0001.md"),
        "x",
    );
    let store = Store::open_memory().unwrap();
    assert!(import_series(&store, &kit).is_err());
}

#[test]
fn marker_chunk_reference_must_resolve() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let markers = std::fs::read_to_string(kit.join("markers.jsonl")).unwrap();
    let mut rows: Vec<serde_json::Value> = markers
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    rows[0]["chunk"] = serde_json::json!("ch_doesnotexist");
    let text: Vec<String> = rows.iter().map(|v| v.to_string()).collect();
    std::fs::write(kit.join("markers.jsonl"), text.join("\n")).unwrap();

    let store = Store::open_memory().unwrap();
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("ch_doesnotexist"), "{err}");
}

#[test]
fn marker_span_out_of_bounds_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    let markers = std::fs::read_to_string(kit.join("markers.jsonl")).unwrap();
    let mut rows: Vec<serde_json::Value> = markers
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    rows[0]["byte_end"] = serde_json::json!(999999);
    let text: Vec<String> = rows.iter().map(|v| v.to_string()).collect();
    std::fs::write(kit.join("markers.jsonl"), text.join("\n")).unwrap();

    let store = Store::open_memory().unwrap();
    assert!(import_series(&store, &kit).is_err());
}

#[test]
fn duplicate_scene_claim_rejected() {
    let (store, _rich) = rich_store();
    let tmp = tempfile::tempdir().unwrap();
    let kit = tmp.path().join("kit.byron");
    export_series(&store, &Scope::Author, &kit).unwrap();
    // Second prose file claiming the same position as scene 1: with strict
    // path/position matching this is rejected as a path mismatch; the
    // duplicate-position check inside import remains defense in depth.
    let scene = std::fs::read_to_string(kit.join("prose/book-01/ch-000001/scene-0001.md")).unwrap();
    write_file(&kit.join("prose/book-01/ch-000001/scene-0002.md"), &scene);

    let fresh = Store::open_memory().unwrap();
    let err = import_series(&fresh, &kit).unwrap_err();
    assert!(
        err.to_string().contains("scene-0002.md") || err.to_string().contains("duplicate"),
        "{err}"
    );
}

#[test]
fn bad_prose_front_matter_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let kit = export_rich(tmp.path());
    write_file(
        &kit.join("prose/book-01/ch-000001/scene-0042.md"),
        "no front matter",
    );
    let store = Store::open_memory().unwrap();
    let err = import_series(&store, &kit).unwrap_err();
    assert!(err.to_string().contains("scene-0042.md"), "{err}");
}

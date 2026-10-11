//! Safe checkpoint restore into a NEW project copy (#94). The service
//! stages extracted checkpoint bytes, imports the validated Author archive,
//! preserves checkpoint metadata, and exposes the new copy atomically.

use byron_formats::export_series;
use byron_studio::{restore_checkpoint_files, RestoreInput, RestoredFile};
use byron_studio::{Scope, StudioProject};
use std::fs;
use std::path::{Path, PathBuf};

fn walk_files(dir: &Path, base: &Path, out: &mut Vec<RestoredFile>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, base, out);
        } else {
            let relative = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            out.push(RestoredFile {
                path: relative,
                bytes: fs::read(&path).unwrap(),
            });
        }
    }
}

fn dir_fingerprint(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                out.push((relative, fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Seeds a reference project, forks it to a fix_it working project with
/// Unicode prose and Author-only lanes, and returns both.
fn seed_source_and_fork(root: &Path) -> (StudioProject, StudioProject) {
    let reference =
        StudioProject::create(&root.join("reference.byron"), "Source Canon", "reference").unwrap();
    let entity = byron_studio::Entity {
        id: byron_studio::EntityId::new(),
        kind: byron_studio::EntityKind::Character,
        canonical: "サンダー".into(),
        notes: "source canon character".into(),
    };
    reference.upsert_entity(entity).unwrap();
    let fact = byron_studio::Fact {
        id: byron_studio::FactId::new(),
        subject: reference.snapshot().unwrap().entities[0].id.clone(),
        predicate: "status".into(),
        object: byron_studio::FactObject::Literal("ベルカ空軍".into()),
        true_from: byron_studio::Position::parse("1.1.1").unwrap(),
        true_until: None,
        revealed_at: byron_studio::Position::parse("1.1.1").unwrap(),
        known_by: vec![],
        provenance: byron_studio::Provenance::Imported {
            source: "Mission transcript".into(),
        },
        confidence: byron_studio::Confidence::Asserted,
        note: "source note kept private".into(),
        when: None,
    };
    let working = reference
        .fork_to(&root.join("working.byron"), "Working Fork")
        .unwrap();
    working.upsert_fact(fact).unwrap();
    working.create_scene("Opening", "1.1.1").unwrap();
    working
        .save_scene(
            working.snapshot().unwrap().scenes[0].id.as_str(),
            "東京 🌊\r\n  exact  prose  \n\n\ttabbed\n",
        )
        .unwrap();
    working
        .capture_note("private plot bunny: 夜間の谷")
        .unwrap();
    (reference, working)
}

fn archive_of(project: &StudioProject, dir: &Path) -> PathBuf {
    export_series(project.store(), &Scope::Author, dir).unwrap();
    dir.to_path_buf()
}

#[test]
fn restore_creates_new_copy_with_exact_earlier_state() {
    let root = tempfile::tempdir().unwrap();
    let (_reference, working) = seed_source_and_fork(root.path());
    let working_path = working.path().to_path_buf();

    // Checkpoint 1: the earlier state that will be restored.
    let archive_dir = tempfile::tempdir().unwrap();
    archive_of(&working, &archive_dir.path().join("archive"));
    let earlier_manifest = fs::read(working_path.join("byron.json")).unwrap();
    let earlier_input =
        read_restore_input_layout(&archive_dir.path().join("archive"), earlier_manifest);

    // The working project moves on after the first checkpoint.
    let scene_id = working.snapshot().unwrap().scenes[0].id.clone();
    working
        .save_scene(&scene_id, "rewritten after checkpoint")
        .unwrap();
    let before_fingerprint = dir_fingerprint(&working_path);

    // Restore the earlier checkpoint into a NEW directory.
    let destination = root.path().join("restored.byron");
    let restored = restore_checkpoint_files(&destination, earlier_input).unwrap();
    assert_eq!(restored.path(), destination.canonicalize().unwrap());

    // Exact earlier prose, stable ids, Author-only lanes and fork metadata.
    let snapshot = restored.snapshot().unwrap();
    assert_eq!(
        snapshot.scenes[0].text,
        "東京 🌊\r\n  exact  prose  \n\n\ttabbed\n"
    );
    assert_eq!(snapshot.scenes[0].id, scene_id);
    assert_eq!(snapshot.notebook.len(), 1);
    assert_eq!(snapshot.notebook[0].body, "private plot bunny: 夜間の谷");
    assert_eq!(snapshot.project.kind, "fix_it");
    let reference_path = root.path().join("reference.byron").canonicalize().unwrap();
    assert_eq!(
        snapshot.project.source_path.as_deref(),
        Some(reference_path.to_string_lossy().as_ref()),
        "checkpoint fork metadata (source_path) must be preserved"
    );

    // The restored copy opens independently and saves without touching the
    // original project.
    drop(restored);
    let reopened = StudioProject::open(&destination).unwrap();
    reopened
        .save_scene(&scene_id, "edited in the restored copy")
        .unwrap();
    assert_eq!(
        reopened.snapshot().unwrap().scenes[0].text,
        "edited in the restored copy"
    );
    assert_eq!(
        working.snapshot().unwrap().scenes[0].text,
        "rewritten after checkpoint"
    );
    assert!(
        dir_fingerprint(&working_path) == before_fingerprint,
        "source project must be untouched"
    );
}

/// Reads root manifest + archive/ + manuscript/ the way the git layer
/// delivers them (this helper version reads archive from a prepared dir).
fn read_restore_input_layout(archive_root: &Path, manifest_json: Vec<u8>) -> RestoreInput {
    let mut archive = Vec::new();
    walk_files(archive_root, archive_root, &mut archive);
    RestoreInput {
        manifest_json,
        archive,
        manuscript: Vec::new(),
    }
}

#[test]
fn restore_refuses_occupied_destinations() {
    let root = tempfile::tempdir().unwrap();
    let (_reference, working) = seed_source_and_fork(root.path());
    let archive_dir = tempfile::tempdir().unwrap();
    archive_of(&working, &archive_dir.path().join("archive"));
    let input = read_restore_input_layout(
        &archive_dir.path().join("archive"),
        fs::read(working.path().join("byron.json")).unwrap(),
    );

    // Occupied destination: refused, contents untouched.
    let occupied = root.path().join("occupied.byron");
    fs::create_dir_all(&occupied).unwrap();
    fs::write(occupied.join("author-file.txt"), "precious").unwrap();
    let error = restore_checkpoint_files(&occupied, clone_input(&input))
        .err()
        .expect("occupied destination must be refused");
    assert!(error.to_string().contains("not empty"), "{error}");
    assert_eq!(
        fs::read(occupied.join("author-file.txt")).unwrap(),
        b"precious"
    );

    // A file (not a directory) is also refused.
    let file_dest = root.path().join("file.byron");
    fs::write(&file_dest, "x").unwrap();
    assert!(restore_checkpoint_files(&file_dest, clone_input(&input)).is_err());

    // An existing empty directory is acceptable.
    let empty = root.path().join("empty.byron");
    fs::create_dir_all(&empty).unwrap();
    restore_checkpoint_files(&empty, clone_input(&input)).unwrap();
}

fn clone_input(input: &RestoreInput) -> RestoreInput {
    RestoreInput {
        manifest_json: input.manifest_json.clone(),
        archive: input
            .archive
            .iter()
            .map(|f| RestoredFile {
                path: f.path.clone(),
                bytes: f.bytes.clone(),
            })
            .collect(),
        manuscript: input
            .manuscript
            .iter()
            .map(|f| RestoredFile {
                path: f.path.clone(),
                bytes: f.bytes.clone(),
            })
            .collect(),
    }
}

#[test]
fn restore_rejects_invalid_input_and_rolls_back_staging() {
    let root = tempfile::tempdir().unwrap();
    let (_reference, working) = seed_source_and_fork(root.path());
    let archive_dir = tempfile::tempdir().unwrap();
    archive_of(&working, &archive_dir.path().join("archive"));
    let manifest = fs::read(working.path().join("byron.json")).unwrap();

    // Missing CanonManifest in the archive: refused, nothing left behind.
    let mut no_manifest =
        read_restore_input_layout(&archive_dir.path().join("archive"), manifest.clone());
    no_manifest.archive.retain(|f| f.path != "byron.json");
    let destination = root.path().join("failed1.byron");
    let error = restore_checkpoint_files(&destination, no_manifest)
        .err()
        .expect("archive without a canon manifest must be rejected");
    assert!(!destination.exists(), "no partial destination");
    assert!(
        !fs::read_dir(root.path()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("restore")),
        "staging must be cleaned: {error}"
    );

    // Wrong root manifest format: refused.
    let bad_manifest = br#"{"format":"byron-canon","version":"0.1","title":"x","kind":"fix_it"}"#;
    let destination = root.path().join("failed2.byron");
    assert!(restore_checkpoint_files(
        &destination,
        RestoreInput {
            manifest_json: bad_manifest.to_vec(),
            archive: Vec::new(),
            manuscript: Vec::new(),
        }
    )
    .is_err());
    assert!(!destination.exists());

    // Hostile archive path: refused before any write.
    let mut hostile = read_restore_input_layout(&archive_dir.path().join("archive"), manifest);
    hostile.archive.push(RestoredFile {
        path: "../escape.txt".into(),
        bytes: b"nope".to_vec(),
    });
    let destination = root.path().join("failed3.byron");
    let error = restore_checkpoint_files(&destination, hostile)
        .err()
        .expect("traversal paths must be rejected");
    assert!(error.to_string().contains("Unsafe"), "{error}");
    assert!(!destination.exists());
    assert!(!root.path().join("escape.txt").exists());
}

#[test]
fn restored_manuscript_and_metadata_survive_reopen() {
    let root = tempfile::tempdir().unwrap();
    let (_reference, working) = seed_source_and_fork(root.path());
    let archive_dir = tempfile::tempdir().unwrap();
    archive_of(&working, &archive_dir.path().join("archive"));

    // Extend the checkpoint with a manuscript tree and an extensions field,
    // mirroring a real checkpoint commit's root manifest.
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(working.path().join("byron.json")).unwrap()).unwrap();
    manifest["extensions"] = serde_json::json!({ "custom": { "beta": true } });
    let input = RestoreInput {
        manifest_json: serde_json::to_vec(&manifest).unwrap(),
        archive: {
            let mut files = Vec::new();
            let archive_root = archive_dir.path().join("archive");
            walk_files(&archive_root, &archive_root, &mut files);
            files
        },
        manuscript: vec![RestoredFile {
            path: "prose/book-01/ch-000001/scene-0001.md".into(),
            bytes: b"---\n{\"id\":\"x\"}\n---\n\nprose\n".to_vec(),
        }],
    };

    let destination = root.path().join("restored2.byron");
    let restored = restore_checkpoint_files(&destination, input).unwrap();
    assert!(destination
        .join("manuscript/prose/book-01/ch-000001/scene-0001.md")
        .is_file());

    // Extensions survive reopen (they live in byron.json).
    drop(restored);
    let reopened = StudioProject::open(&destination).unwrap();
    assert_eq!(
        reopened.snapshot().unwrap().project.kind,
        "fix_it",
        "checkpoint kind must be preserved"
    );
    let manifest_on_disk = fs::read_to_string(destination.join("byron.json")).unwrap();
    assert!(
        manifest_on_disk.contains("\"beta\""),
        "extensions preserved: {manifest_on_disk}"
    );
}

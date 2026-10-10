//! Read-only checkpoint extraction (#94): restore consumes a commit tree
//! without checkout/reset. Only validated regular files are returned.

use byron_git::{checkpoint, extract_commit_tree, init};
use git2::{Oid, Repository, Signature, Time};
use std::fs;
use std::path::Path;

fn write_project(path: &Path) {
    fs::create_dir_all(path.join("archive").join("prose").join("book-01")).unwrap();
    fs::create_dir_all(path.join("manuscript")).unwrap();
    fs::write(path.join("byron.json"), "{\"format\":\"byron-project\"}").unwrap();
    fs::write(
        path.join("archive").join("byron.json"),
        "{\"format\":\"byron-canon\"}",
    )
    .unwrap();
    fs::write(
        path.join("archive")
            .join("prose")
            .join("book-01")
            .join("scene.md"),
        "東京 🌊\r\n  exact  prose  \n",
    )
    .unwrap();
    fs::write(
        path.join("manuscript").join("scene.md"),
        "# Chapter\n\nProse.\n",
    )
    .unwrap();
}

#[test]
fn extract_returns_validated_regular_files_under_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();
    write_project(&project);
    init(&project).unwrap();
    let id = checkpoint(&project, "first checkpoint").unwrap();

    // Whole tree.
    let files = extract_commit_tree(&project, &id, "").unwrap();
    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    assert!(paths.contains(&"byron.json".to_string()));
    assert!(paths.contains(&"archive/byron.json".to_string()));
    assert!(paths.contains(&"archive/prose/book-01/scene.md".to_string()));
    assert!(paths.contains(&"manuscript/scene.md".to_string()));
    let scene = files
        .iter()
        .find(|f| f.path == "archive/prose/book-01/scene.md")
        .unwrap();
    assert_eq!(
        scene.bytes,
        "東京 🌊\r\n  exact  prose  \n".as_bytes(),
        "extracted bytes must be exact, including Unicode and line endings"
    );

    // Prefix restricts the walk.
    let archive = extract_commit_tree(&project, &id, "archive").unwrap();
    assert!(archive.iter().all(|f| f.path.starts_with("archive/")));
    assert_eq!(archive.len(), 2);
}

#[test]
fn extract_sees_the_committed_past_not_the_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();
    write_project(&project);
    init(&project).unwrap();
    let first = checkpoint(&project, "earlier").unwrap();

    // Change the working tree after the checkpoint; extraction of the first
    // commit must still return the earlier bytes.
    fs::write(
        project
            .join("archive")
            .join("prose")
            .join("book-01")
            .join("scene.md"),
        "rewritten",
    )
    .unwrap();
    let files = extract_commit_tree(&project, &first, "archive").unwrap();
    let scene = files
        .iter()
        .find(|f| f.path == "archive/prose/book-01/scene.md")
        .unwrap();
    assert_eq!(scene.bytes, "東京 🌊\r\n  exact  prose  \n".as_bytes());
}

#[test]
fn extract_rejects_bad_commit_ids_and_missing_prefixes() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();
    write_project(&project);
    init(&project).unwrap();
    let id = checkpoint(&project, "one").unwrap();

    assert!(extract_commit_tree(&project, "not-an-oid", "").is_err());
    assert!(extract_commit_tree(&project, "0123456789abcdef0123456789abcdef01234567", "").is_err());
    assert!(extract_commit_tree(&project, &id, "does-not-exist").is_err());

    // An object id that exists but is not a commit must be refused.
    let repo = Repository::open(&project).unwrap();
    let blob = repo.blob(b"just bytes").unwrap();
    assert!(extract_commit_tree(&project, &blob.to_string(), "").is_err());
}

#[test]
fn extract_rejects_symlinks_and_submodule_entries() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();
    write_project(&project);
    init(&project).unwrap();
    let base = checkpoint(&project, "safe base").unwrap();

    // Craft a commit whose tree contains a symlink and a submodule entry,
    // without touching the working tree; extraction must refuse both.
    let repo = Repository::open(&project).unwrap();
    let head = repo.find_commit(Oid::from_str(&base).unwrap()).unwrap();
    let mut builder = repo.treebuilder(Some(&head.tree().unwrap())).unwrap();
    let link_target = repo.blob(b"/etc/passwd").unwrap();
    builder
        .insert("escape", link_target, i32::from(git2::FileMode::Link))
        .expect("craft symlink entry");
    let empty_tree = repo.treebuilder(None).unwrap().write().unwrap();
    let sig = Signature::new("t", "t@x", &Time::new(1, 0)).unwrap();
    let fake_submodule_commit = repo
        .commit(
            None,
            &sig,
            &sig,
            "submodule-ish",
            &repo.find_tree(empty_tree).unwrap(),
            &[],
        )
        .unwrap();
    builder
        .insert(
            "submodule",
            fake_submodule_commit,
            i32::from(git2::FileMode::Commit),
        )
        .expect("craft submodule entry");
    let evil_tree = repo.find_tree(builder.write().unwrap()).unwrap();
    let sig = Signature::new("t", "t@x", &Time::new(2, 0)).unwrap();
    let evil_commit = repo
        .commit(None, &sig, &sig, "evil", &evil_tree, &[&head])
        .unwrap();

    let error = match extract_commit_tree(&project, &evil_commit.to_string(), "") {
        Ok(files) => panic!("hostile tree must be rejected, got {} files", files.len()),
        Err(error) => error,
    };
    let message = error.to_string().to_lowercase();
    assert!(
        message.contains("symlink") || message.contains("submodule"),
        "unexpected error: {error}"
    );
}

#[test]
fn tree_path_validation_rejects_traversal_and_absolute_names() {
    use byron_git::validate_tree_path;
    for hostile in [
        "../escape",
        "a/../../escape",
        "/etc/passwd",
        "ok/../pass",
        "./hidden",
        "",
        "a//b",
    ] {
        let error = validate_tree_path(hostile)
            .err()
            .unwrap_or_else(|| panic!("path {hostile:?} must be rejected"));
        assert!(error.to_string().to_lowercase().contains("unsafe"));
    }
    assert_eq!(
        validate_tree_path("archive/byron.json").unwrap(),
        "archive/byron.json"
    );
    assert_eq!(
        validate_tree_path("prose/book-01/scene.md").unwrap(),
        "prose/book-01/scene.md"
    );
}

#[test]
fn extract_enforces_a_per_file_size_cap() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();
    write_project(&project);
    init(&project).unwrap();
    let base = checkpoint(&project, "base").unwrap();

    let repo = Repository::open(&project).unwrap();
    let head = repo.find_commit(Oid::from_str(&base).unwrap()).unwrap();
    let archive_tree = repo
        .find_tree(
            head.tree()
                .unwrap()
                .get_path(Path::new("archive"))
                .unwrap()
                .id(),
        )
        .unwrap();
    let mut archive_builder = repo.treebuilder(Some(&archive_tree)).unwrap();
    let huge = repo
        .blob(&vec![b'x'; byron_git::MAX_EXTRACT_BYTES + 1])
        .unwrap();
    archive_builder
        .insert("huge.bin", huge, i32::from(git2::FileMode::Blob))
        .unwrap();
    let archive_oid = archive_builder.write().unwrap();
    let mut root_builder = repo.treebuilder(Some(&head.tree().unwrap())).unwrap();
    root_builder
        .insert("archive", archive_oid, i32::from(git2::FileMode::Tree))
        .unwrap();
    let tree = repo.find_tree(root_builder.write().unwrap()).unwrap();
    let sig = Signature::new("t", "t@x", &Time::new(3, 0)).unwrap();
    let big = repo
        .commit(None, &sig, &sig, "big", &tree, &[&head])
        .unwrap();

    let error = match extract_commit_tree(&project, &big.to_string(), "") {
        Ok(files) => panic!("oversized blob must be rejected, got {} files", files.len()),
        Err(error) => error,
    };
    assert!(error.to_string().to_lowercase().contains("large"));
}

#[test]
fn extract_reports_missing_repositories() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("no-repo");
    fs::create_dir_all(&project).unwrap();
    assert!(extract_commit_tree(&project, "0123456789abcdef0123456789abcdef01234567", "").is_err());
}

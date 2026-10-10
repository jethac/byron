//! Behavior tests for embedded git checkpoints.
//!
//! Every test runs against a real repository in a temporary directory. No
//! network, no system git binary, no SQLite: the crate never links a
//! database and the tests pin that by exercising only plain files.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

/// Create a project folder with a couple of human-readable files.
fn seed_project(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("byron.json"), r#"{"format":"byron","version":1}"#).unwrap();
    let scenes = dir.join("scenes");
    fs::create_dir_all(&scenes).unwrap();
    fs::write(
        scenes.join("scene-001.md"),
        "# Scene 1\n\nIt was a dark night.\n",
    )
    .unwrap();
}

fn head_tree_paths(repo_path: &Path) -> Vec<String> {
    fn walk(repo: &git2::Repository, tree: &git2::Tree, prefix: &str, out: &mut Vec<String>) {
        for entry in tree.iter() {
            let name = entry.name().unwrap_or_default().to_string();
            let full = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let object = match entry.to_object(repo) {
                Ok(object) => object,
                Err(_) => continue,
            };
            match object.kind() {
                Some(git2::ObjectType::Tree) => {
                    if let Ok(subtree) = object.peel_to_tree() {
                        walk(repo, &subtree, &full, out);
                    }
                }
                Some(git2::ObjectType::Blob) => out.push(full),
                _ => {}
            }
        }
    }

    let repo = git2::Repository::open(repo_path).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    let tree = head.tree().unwrap();
    let mut names = Vec::new();
    walk(&repo, &tree, "", &mut names);
    names.sort();
    names
}

#[test]
fn checkpoint_initializes_repository_and_commits_files() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("series.byron");
    seed_project(&project);

    let id = byron_git::checkpoint(&project, "initial checkpoint").unwrap();

    assert_eq!(id.len(), 40, "checkpoint returns a full commit id");
    assert!(
        project.join(".git").exists(),
        "checkpoint creates the repository"
    );

    let history = byron_git::log(&project, 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, id);
    assert_eq!(history[0].message, "initial checkpoint");
    assert!(history[0].timestamp > 0);
}

#[test]
fn init_is_idempotent_and_never_touches_a_parent_repository() {
    let tmp = TempDir::new().unwrap();
    let parent = tmp.path().join("parent");
    let project = parent.join("series.byron");
    fs::create_dir_all(&project).unwrap();

    // The parent is an unrelated repository (for example the user's own
    // workspace). The nested project must get its own repository and the
    // parent must stay completely untouched.
    byron_git::init(&parent).unwrap();
    byron_git::init(&project).unwrap();
    byron_git::init(&project).unwrap();

    fs::write(project.join("byron.json"), "{}").unwrap();
    byron_git::checkpoint(&project, "nested commit").unwrap();

    let parent_repo = git2::Repository::open(&parent).unwrap();
    assert!(
        parent_repo.head().is_err(),
        "parent repo must gain no commits"
    );
    assert!(
        !parent.join("byron.json").exists(),
        "no files staged into the parent"
    );
}

#[test]
fn checkpoint_rejects_empty_messages() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());

    assert!(byron_git::checkpoint(tmp.path(), "").is_err());
    assert!(byron_git::checkpoint(tmp.path(), "   \n\t").is_err());
    assert!(
        !tmp.path().join(".git").exists(),
        "nothing created for invalid input"
    );
}

#[test]
fn checkpoint_excludes_database_and_secret_files() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    fs::write(tmp.path().join("canon.db"), b"sqlite bytes").unwrap();
    fs::write(tmp.path().join("canon.db-wal"), b"wal bytes").unwrap();
    fs::write(tmp.path().join("canon.db-shm"), b"shm bytes").unwrap();
    fs::write(tmp.path().join(".env"), "API_KEY=super-secret").unwrap();
    fs::write(tmp.path().join("server.pem"), "-----BEGIN").unwrap();

    byron_git::checkpoint(tmp.path(), "only human-readable files").unwrap();

    let paths = head_tree_paths(tmp.path());
    assert!(paths.contains(&"byron.json".to_string()));
    assert!(paths.contains(&"scenes/scene-001.md".to_string()));
    assert!(
        !paths.iter().any(|p| p.contains("canon.db")),
        "database excluded: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.contains(".env")),
        "secrets excluded: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.ends_with(".pem")),
        "keys excluded: {paths:?}"
    );

    // Excluded files are also invisible to the pending diff, so they can
    // never leak into a checkpoint or a displayed diff.
    let pending = byron_git::diff(tmp.path()).unwrap();
    assert!(
        pending.is_empty(),
        "excluded files must not appear in diff: {pending}"
    );
}

#[test]
fn checkpoint_stages_modifications_and_removals() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    let first = byron_git::checkpoint(tmp.path(), "v1").unwrap();

    fs::write(
        tmp.path().join("scenes/scene-001.md"),
        "# Scene 1\n\nRewritten.\n",
    )
    .unwrap();
    fs::remove_file(tmp.path().join("byron.json")).unwrap();
    let second = byron_git::checkpoint(tmp.path(), "v2").unwrap();

    assert_ne!(first, second);
    let history = byron_git::log(tmp.path(), 10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].message, "v2");

    let paths = head_tree_paths(tmp.path());
    assert!(
        !paths.contains(&"byron.json".to_string()),
        "removal staged: {paths:?}"
    );
    assert!(paths.contains(&"scenes/scene-001.md".to_string()));

    let repo = git2::Repository::open(tmp.path()).unwrap();
    let blob = repo
        .revparse_single("HEAD:scenes/scene-001.md")
        .unwrap()
        .peel_to_blob()
        .unwrap();
    assert!(String::from_utf8_lossy(blob.content()).contains("Rewritten"));
}

#[test]
fn log_respects_limit_and_newest_first_order() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    let ids: Vec<String> = (1..=3)
        .map(|i| {
            fs::write(
                tmp.path().join("byron.json"),
                format!(r#"{{"format":"byron","version":{i}}}"#),
            )
            .unwrap();
            byron_git::checkpoint(tmp.path(), &format!("step {i}")).unwrap()
        })
        .collect();

    let history = byron_git::log(tmp.path(), 2).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].id, ids[2], "newest first");
    assert_eq!(history[1].id, ids[1]);

    assert!(byron_git::log(tmp.path(), 0).unwrap().is_empty());
}

#[test]
fn checkpoint_without_human_changes_is_idempotent() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    let first = byron_git::checkpoint(tmp.path(), "v1").unwrap();

    // Only excluded files change: no human-readable delta, no new commit.
    fs::write(tmp.path().join("canon.db"), b"changed bytes").unwrap();
    let second = byron_git::checkpoint(tmp.path(), "no human change").unwrap();
    assert_eq!(first, second);

    // With nothing at all to record the call is still safe, and it reports
    // the current state instead of inventing empty commits.
    let third = byron_git::checkpoint(tmp.path(), "still nothing").unwrap();
    assert_eq!(first, third);
}

#[test]
fn checkpoint_on_empty_project_without_history_fails_cleanly() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("series.byron");
    fs::create_dir_all(&project).unwrap();

    let err = byron_git::checkpoint(&project, "nothing there").unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.contains("nothing to checkpoint"), "{rendered}");
}

#[test]
fn diff_reports_pending_changes_and_clears_after_checkpoint() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    byron_git::checkpoint(tmp.path(), "v1").unwrap();

    let pending = byron_git::diff(tmp.path()).unwrap();
    assert!(
        pending.is_empty(),
        "clean tree diff must be empty: {pending}"
    );

    fs::write(
        tmp.path().join("byron.json"),
        r#"{"format":"byron","version":2}"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("scenes/scene-002.md"),
        "# Scene 2\n\nNew scene.\n",
    )
    .unwrap();

    let pending = byron_git::diff(tmp.path()).unwrap();
    assert!(
        pending.contains("byron.json"),
        "modified file in diff: {pending}"
    );
    assert!(
        pending.contains("scene-002.md"),
        "new file in diff: {pending}"
    );

    byron_git::checkpoint(tmp.path(), "v2").unwrap();
    assert!(byron_git::diff(tmp.path()).unwrap().is_empty());
}

#[test]
fn log_and_diff_fail_cleanly_without_a_repository() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("not-a-repo");
    fs::create_dir_all(&project).unwrap();

    assert!(byron_git::log(&project, 5).is_err());
    assert!(byron_git::diff(&project).is_err());
}

/// Stage a file by hand through git2, simulating a user who ran `git add`
/// outside Byron before asking for a checkpoint.
fn manually_stage(repo_path: &Path, relative: &Path) {
    let repo = git2::Repository::open(repo_path).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(relative).unwrap();
    index.write().unwrap();
}

fn index_paths(repo_path: &Path) -> Vec<String> {
    let repo = git2::Repository::open(repo_path).unwrap();
    let index = repo.index().unwrap();
    let mut paths: Vec<String> = index
        .iter()
        .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
        .collect();
    paths.sort();
    paths
}

#[test]
fn checkpoint_purges_manually_staged_excluded_files_from_the_tree() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    byron_git::checkpoint(tmp.path(), "v1").unwrap();

    // Secrets staged by hand outside Byron must not survive into the next
    // checkpoint tree even though staging happened before this crate ran.
    fs::write(tmp.path().join("canon.db"), b"sqlite bytes").unwrap();
    fs::write(tmp.path().join(".env"), "API_KEY=super-secret").unwrap();
    manually_stage(tmp.path(), Path::new("canon.db"));
    manually_stage(tmp.path(), Path::new(".env"));
    assert!(index_paths(tmp.path()).contains(&"canon.db".to_string()));

    // A real human-readable change is checkpointed in the same call.
    fs::write(
        tmp.path().join("byron.json"),
        r#"{"format":"byron","version":2}"#,
    )
    .unwrap();
    let second = byron_git::checkpoint(tmp.path(), "v2").unwrap();

    let paths = head_tree_paths(tmp.path());
    assert!(
        !paths.iter().any(|p| p.contains("canon.db")),
        "pre-staged database must be absent: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.contains(".env")),
        "pre-staged secret must be absent: {paths:?}"
    );
    assert!(paths.contains(&"byron.json".to_string()));
    assert!(paths.contains(&"scenes/scene-001.md".to_string()));

    let repo = git2::Repository::open(tmp.path()).unwrap();
    let blob = repo
        .revparse_single("HEAD:byron.json")
        .unwrap()
        .peel_to_blob()
        .unwrap();
    assert!(
        String::from_utf8_lossy(blob.content()).contains("\"version\":2"),
        "human change recorded: {paths:?}"
    );
    let history = byron_git::log(tmp.path(), 10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].id, second);

    // Purging only touches the index: the working files stay on disk and
    // byte-identical, and the history is extended, never rewritten.
    assert_eq!(
        fs::read(tmp.path().join("canon.db")).unwrap(),
        b"sqlite bytes"
    );
    assert_eq!(
        fs::read(tmp.path().join(".env")).unwrap(),
        b"API_KEY=super-secret"
    );
    assert!(
        !index_paths(tmp.path()).contains(&"canon.db".to_string()),
        "excluded entry purged from the index"
    );

    // With the secrets purged there is no human-readable delta left, so a
    // further checkpoint must not invent an empty commit.
    let third = byron_git::checkpoint(tmp.path(), "nothing human left").unwrap();
    assert_eq!(third, second);
}

#[test]
fn excluded_directory_components_are_never_committed() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    byron_git::init(tmp.path()).unwrap();

    // A directory whose *name* looks like a secret hides everything under
    // it, even when the files inside are harmless names.
    fs::create_dir_all(tmp.path().join(".env-private")).unwrap();
    fs::write(tmp.path().join(".env-private/secret.txt"), "token").unwrap();
    fs::create_dir_all(tmp.path().join("private.key")).unwrap();
    fs::write(tmp.path().join("private.key/contents"), "key material").unwrap();
    fs::create_dir_all(tmp.path().join("databases")).unwrap();
    fs::write(tmp.path().join("databases/canon.db"), b"sqlite").unwrap();
    manually_stage(tmp.path(), Path::new(".env-private/secret.txt"));
    manually_stage(tmp.path(), Path::new("private.key/contents"));

    byron_git::checkpoint(tmp.path(), "with hidden directories").unwrap();

    let paths = head_tree_paths(tmp.path());
    assert!(paths.contains(&"byron.json".to_string()));
    assert!(
        !paths.iter().any(|p| p.starts_with(".env-private/")),
        "excluded directory component: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.starts_with("private.key/")),
        "key-named directory component: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.ends_with("canon.db")),
        "database by name in a subdirectory: {paths:?}"
    );

    // Working files are preserved on disk.
    assert!(tmp.path().join(".env-private/secret.txt").exists());
    assert!(tmp.path().join("private.key/contents").exists());
    assert!(tmp.path().join("databases/canon.db").exists());
}

#[test]
fn uppercase_environment_and_database_names_are_excluded() {
    let tmp = TempDir::new().unwrap();
    seed_project(tmp.path());
    byron_git::init(tmp.path()).unwrap();

    fs::write(tmp.path().join(".ENV"), "API_KEY=top").unwrap();
    fs::write(tmp.path().join(".Env.Local"), "API_KEY=top").unwrap();
    fs::write(tmp.path().join("CANON.DB"), b"sqlite bytes").unwrap();
    fs::write(tmp.path().join("Server.PEM"), "-----BEGIN").unwrap();
    manually_stage(tmp.path(), Path::new(".ENV"));
    manually_stage(tmp.path(), Path::new("CANON.DB"));

    byron_git::checkpoint(tmp.path(), "case insensitive").unwrap();

    let paths = head_tree_paths(tmp.path());
    assert!(paths.contains(&"byron.json".to_string()));
    assert!(
        paths
            .iter()
            .all(|p| !p.to_ascii_lowercase().contains(".env")
                && !p.to_ascii_lowercase().ends_with(".db")
                && !p.to_ascii_lowercase().ends_with(".pem")),
        "case variants of excluded names must be absent: {paths:?}"
    );
    assert!(tmp.path().join(".ENV").exists());
    assert!(tmp.path().join("CANON.DB").exists());
}

#[test]
fn nested_project_stays_isolated_from_a_parent_staged_secret() {
    let tmp = TempDir::new().unwrap();
    let parent = tmp.path().join("parent");
    let project = parent.join("series.byron");
    fs::create_dir_all(&parent).unwrap();

    // The parent is an unrelated repository holding a manually staged
    // secret; the nested project checkpoint must leave it exactly as-is.
    byron_git::init(&parent).unwrap();
    fs::write(parent.join(".env"), "API_KEY=parent-secret").unwrap();
    manually_stage(&parent, Path::new(".env"));
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("byron.json"), "{}").unwrap();

    byron_git::checkpoint(&project, "nested commit").unwrap();

    assert_eq!(
        fs::read(parent.join(".env")).unwrap(),
        b"API_KEY=parent-secret"
    );
    assert!(
        index_paths(&parent).contains(&".env".to_string()),
        "parent staging area unchanged"
    );
    let parent_repo = git2::Repository::open(&parent).unwrap();
    assert!(parent_repo.head().is_err(), "parent gains no commits");
    assert!(!parent.join("byron.json").exists());
}

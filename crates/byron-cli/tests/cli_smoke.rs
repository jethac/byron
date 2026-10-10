//! CLI smoke tests: the M0 deliverable exercised end-to-end through the
//! real binary (TDD Appendix A). Exit codes: 0 ok, 1 runtime error,
//! 2 usage (clap), 3 checker not available. `kit diff` follows diff(1):
//! 0 identical, 1 differences.

use std::path::Path;
use std::process::Command;

fn run(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_byron"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("spawn byron binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn assert_ok(cwd: &Path, args: &[&str]) -> String {
    let (code, out, err) = run(cwd, args);
    assert_eq!(
        code, 0,
        "`byron {args:?}` failed:\nstdout: {out}\nstderr: {err}"
    );
    out
}

#[test]
fn help_lists_subcommands() {
    let (code, out, _) = run(Path::new("."), &["--help"]);
    assert_eq!(code, 0);
    for cmd in [
        "init", "import", "canon", "facts-at", "kit", "check", "leaktest",
    ] {
        assert!(out.contains(cmd), "help must mention {cmd}:\n{out}");
    }
}

#[test]
fn init_creates_project_and_refuses_clobber() {
    let tmp = tempfile::tempdir().unwrap();
    assert_ok(tmp.path(), &["init", "series", "--title", "Zoë's 故事"]);
    assert!(tmp.path().join("series/byron.json").exists());
    assert!(tmp.path().join("series/.byron/canon.db").exists());

    let (code, _, err) = run(tmp.path(), &["init", "series", "--title", "again"]);
    assert_ne!(code, 0);
    assert!(err.contains("exists"), "{err}");
}

#[test]
fn full_pipeline_import_facts_kit_leaktest_diff() {
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("manuscript");
    std::fs::create_dir_all(&ms).unwrap();
    std::fs::write(
        ms.join("01-opening.md"),
        "Zoë arrived at the café — 东京 Narrows.\n\nNaïve and patient.",
    )
    .unwrap();
    std::fs::write(
        ms.join("02-storm.md"),
        "## The barometer falls\n\nRain.\n\n## Aftermath\n\nRain kept falling.",
    )
    .unwrap();

    assert_ok(
        tmp.path(),
        &["init", "proj", "--title", "Storm", "--kind", "novel"],
    );
    let n = assert_ok(
        tmp.path(),
        &["import", "md", ms.to_str().unwrap(), "--project", "proj"],
    );
    assert!(n.contains("3"), "scene count in output: {n}");

    // canon add + facts-at
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "entity",
            "--project",
            "proj",
            "--kind",
            "character",
            "--name",
            "Mara",
        ],
    );
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "fact",
            "--project",
            "proj",
            "--subject",
            "Mara",
            "--predicate",
            "occupation",
            "--object-literal",
            "pilot",
            "--true-from",
            "1.1.1",
            "--revealed-at",
            "1.1.1",
        ],
    );
    let facts = assert_ok(
        tmp.path(),
        &[
            "facts-at",
            "--project",
            "proj",
            "--entity",
            "Mara",
            "--at",
            "31.2",
        ],
    );
    assert!(facts.contains("occupation"), "{facts}");
    assert!(facts.contains("pilot"), "{facts}");

    // scoped kit export + leaktest
    assert_ok(
        tmp.path(),
        &[
            "kit",
            "export",
            "--project",
            "proj",
            "--scope",
            "reader",
            "--upto",
            "1.9.9",
            "--out",
            "kit-001.byron",
        ],
    );
    assert!(tmp.path().join("kit-001.byron/facts.jsonl").exists());
    let leak = assert_ok(tmp.path(), &["leaktest", "--project", "proj"]);
    assert!(leak.to_uppercase().contains("PASS"), "{leak}");

    // kit diff: identical -> 0; different -> 1
    let out = assert_ok(
        tmp.path(),
        &["kit", "diff", "kit-001.byron", "kit-001.byron"],
    );
    assert!(out.trim().is_empty(), "identical kits diff empty: {out}");
    assert_ok(
        tmp.path(),
        &[
            "kit",
            "export",
            "--project",
            "proj",
            "--scope",
            "author",
            "--out",
            "backup.byron",
        ],
    );
    let (code, out, _) = run(
        tmp.path(),
        &["kit", "diff", "kit-001.byron", "backup.byron"],
    );
    assert_eq!(code, 1, "diff must exit 1 on differences");
    assert!(
        out.contains("~ entities"),
        "scope gating shows as entity change: {out}"
    );

    // checker not integrated yet: exit 3, no pretend success
    let (code, out, err) = run(tmp.path(), &["check", "--project", "proj"]);
    assert_eq!(code, 3);
    let text = format!("{out}{err}");
    assert!(
        text.contains("not available") || text.contains("not integrated"),
        "{text}"
    );
}

#[test]
fn canon_sync_imports_kit_into_fresh_project() {
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");
    std::fs::create_dir_all(&ms).unwrap();
    std::fs::write(ms.join("01.md"), "## Alpha\n\nAlpha text.").unwrap();

    assert_ok(tmp.path(), &["init", "a", "--title", "A"]);
    assert_ok(
        tmp.path(),
        &["import", "md", ms.to_str().unwrap(), "--project", "a"],
    );
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "entity",
            "--project",
            "a",
            "--kind",
            "character",
            "--name",
            "Mara",
        ],
    );
    // Kits gate unrevealed canonicals, so give the entity an alias that is
    // known at the export position; the alias is the stable, reader-safe name.
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "alias",
            "--project",
            "a",
            "--entity",
            "Mara",
            "--name",
            "Mara",
            "--known-from",
            "1.1.1",
        ],
    );
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "fact",
            "--project",
            "a",
            "--subject",
            "Mara",
            "--predicate",
            "mood",
            "--object-literal",
            "storm-touched",
            "--true-from",
            "1.1.1",
            "--revealed-at",
            "1.1.1",
        ],
    );
    assert_ok(
        tmp.path(),
        &[
            "kit",
            "export",
            "--project",
            "a",
            "--scope",
            "reader",
            "--upto",
            "9.9",
            "--out",
            "kit.byron",
        ],
    );
    assert_ok(tmp.path(), &["init", "b", "--title", "B"]);
    assert_ok(
        tmp.path(),
        &["canon", "sync", "--project", "b", "--canon", "kit.byron"],
    );

    let facts_a = assert_ok(
        tmp.path(),
        &[
            "facts-at",
            "--project",
            "a",
            "--entity",
            "Mara",
            "--at",
            "1.1.1",
        ],
    );
    let facts_b = assert_ok(
        tmp.path(),
        &[
            "facts-at",
            "--project",
            "b",
            "--entity",
            "Mara",
            "--at",
            "1.1.1",
        ],
    );
    assert_eq!(facts_a, facts_b, "imported project must mirror the kit");
    assert!(facts_a.contains("mood"), "{facts_a}");

    // stable-id roundtrip at CLI level: sync into a third project, re-export
    assert_ok(tmp.path(), &["init", "c", "--title", "C"]);
    assert_ok(
        tmp.path(),
        &["canon", "sync", "--project", "c", "--canon", "kit.byron"],
    );
    assert_ok(
        tmp.path(),
        &[
            "kit",
            "export",
            "--project",
            "c",
            "--scope",
            "reader",
            "--upto",
            "9.9",
            "--out",
            "kit-c.byron",
        ],
    );
    let out = assert_ok(tmp.path(), &["kit", "diff", "kit.byron", "kit-c.byron"]);
    assert!(
        out.trim().is_empty(),
        "round-tripped kit must be identical: {out}"
    );
}

#[test]
fn missing_project_reports_clean_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, _, err) = run(
        tmp.path(),
        &[
            "facts-at",
            "--project",
            "nope",
            "--entity",
            "x",
            "--at",
            "1.1.1",
        ],
    );
    assert_eq!(code, 1);
    assert!(err.contains("nope") || err.contains("byron.json"), "{err}");
}

#[test]
fn import_md_missing_dir_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    assert_ok(tmp.path(), &["init", "p", "--title", "P"]);
    let (code, _, err) = run(
        tmp.path(),
        &["import", "md", "no-such-dir", "--project", "p"],
    );
    assert_eq!(code, 1);
    assert!(!err.is_empty(), "{err}");
}

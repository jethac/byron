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
        "init", "import", "canon", "facts-at", "kit", "check", "leaktest", "publish",
    ] {
        assert!(out.contains(cmd), "help must mention {cmd}:\n{out}");
    }
}

#[test]
fn init_creates_project_and_refuses_clobber() {
    let tmp = tempfile::tempdir().unwrap();
    assert_ok(tmp.path(), &["init", "series", "--title", "Zoë's 故事"]);
    assert!(tmp.path().join("series/byron.json").exists());
    assert!(
        tmp.path().join("series/canon.db").exists(),
        "one shared live database at <project>/canon.db"
    );
    assert!(!tmp.path().join("series/.byron").exists());

    // The same request again is not an error and changes nothing; a
    // different project in the same folder is refused.
    let (code, out, _) = run(tmp.path(), &["init", "series", "--title", "Zoë's 故事"]);
    assert_eq!(code, 0);
    assert!(out.contains("already have"), "{out}");
    let (code, _, err) = run(tmp.path(), &["init", "series", "--title", "again"]);
    assert_ne!(code, 0);
    assert!(
        err.contains("already a project") && err.contains("Next:"),
        "{err}"
    );

    // Project kinds are the facade set; unknown kinds are refused.
    let (code, _, err) = run(
        tmp.path(),
        &["init", "bad", "--title", "B", "--kind", "novel"],
    );
    assert_eq!(code, 1, "unknown kind must fail: {err}");
    assert!(err.contains("original"), "{err}");
    assert!(!tmp.path().join("bad/canon.db").exists());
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
        &["init", "proj", "--title", "Storm", "--kind", "original"],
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

    // checker lane integrated: real findings, real exit statuses
    let (code, out, _) = run(tmp.path(), &["check", "--project", "proj"]);
    assert_eq!(code, 0, "clean project checks clean: {out}");

    // An alias the prose uses before its reveal must be found.
    assert_ok(
        tmp.path(),
        &[
            "canon",
            "add",
            "alias",
            "--project",
            "proj",
            "--entity",
            "Mara",
            "--name",
            "The Stormcaller",
            "--known-from",
            "9.9.9",
        ],
    );
    std::fs::create_dir_all(ms.join("more")).unwrap();
    std::fs::write(
        ms.join("more/01-caller.md"),
        "The Stormcaller waited, though no one knew the name yet.",
    )
    .unwrap();
    assert_ok(
        tmp.path(),
        &[
            "import",
            "md",
            ms.join("more").to_str().unwrap(),
            "--project",
            "proj",
        ],
    );
    let (code, out, err) = run(tmp.path(), &["check", "--project", "proj"]);
    assert_eq!(code, 1, "findings must exit 1");
    let text = format!("{out}{err}");
    assert!(text.contains("early_reveal"), "{text}");
    assert!(text.contains("Stormcaller"), "{text}");

    // Range checking accepts a..b and still finds the in-range issue.
    let (code, out, _) = run(
        tmp.path(),
        &["check", "--project", "proj", "--range", "1..99"],
    );
    assert_eq!(code, 1, "{out}");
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

// ------------------------------ publishing lane (#14): byron publish ----

#[test]
fn publish_html_and_docx_through_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let ms = tmp.path().join("ms");
    std::fs::create_dir_all(&ms).unwrap();
    std::fs::write(
        ms.join("01.md"),
        "Zoë 🌊 saw <the> sign & waited.\n\n東京 café, second pára.",
    )
    .unwrap();

    assert_ok(tmp.path(), &["init", "proj", "--title", "Publish"]);
    assert_ok(
        tmp.path(),
        &["import", "md", ms.to_str().unwrap(), "--project", "proj"],
    );

    assert_ok(
        tmp.path(),
        &["publish", "html", "--project", "proj", "--out", "pub-html"],
    );
    let html = std::fs::read_to_string(tmp.path().join("pub-html/manuscript.html")).unwrap();
    assert!(
        html.contains("Zoë 🌊 saw &lt;the&gt; sign &amp; waited."),
        "{html}"
    );
    assert!(!html.contains("<the>"), "raw markup must be escaped");

    assert_ok(
        tmp.path(),
        &["publish", "docx", "--project", "proj", "--out", "pub-docx"],
    );
    let docx = std::fs::read(tmp.path().join("pub-docx/manuscript.docx")).unwrap();
    assert!(
        docx.starts_with(&[0x50, 0x4b, 0x03, 0x04]),
        "real ZIP archive"
    );
    assert!(
        docx.windows(17).any(|w| w == b"word/document.xml"),
        "OOXML document part present"
    );

    assert_ok(
        tmp.path(),
        &["publish", "md", "--project", "proj", "--out", "pub-md"],
    );
    assert!(tmp
        .path()
        .join("pub-md/prose/book-01/ch-000001/scene-0001.md")
        .exists());

    // Publishing the same thing to the same place again changes nothing;
    // a destination that holds something else is never overwritten.
    let (code, out, _) = run(
        tmp.path(),
        &["publish", "html", "--project", "proj", "--out", "pub-html"],
    );
    assert_eq!(code, 0, "the same publication twice is fine");
    assert!(out.contains("already holds"), "{out}");
    let (code, _, err) = run(
        tmp.path(),
        &["publish", "docx", "--project", "proj", "--out", "pub-html"],
    );
    assert_eq!(code, 1, "a destination holding something else is refused");
    assert!(err.contains("something else"), "{err}");

    let (code, _, err) = run(
        tmp.path(),
        &["publish", "pdf", "--project", "proj", "--out", "pub-pdf"],
    );
    assert_eq!(code, 1, "unknown format refused");
    assert!(
        err.contains("md") && err.contains("html") && err.contains("docx"),
        "{err}"
    );
    assert!(!tmp.path().join("pub-pdf").exists());
}

#[test]
fn canon_sync_refuses_scoped_kit_without_truncating_author_scene() {
    let dir = tempfile::tempdir().unwrap();
    let manuscript = dir.path().join("manuscript");
    std::fs::create_dir(&manuscript).unwrap();
    let text = format!(
        "{}end.\n\nHidden later paragraph — 東京.",
        "Visible ".repeat(400)
    );
    std::fs::write(manuscript.join("opening.md"), &text).unwrap();
    assert_ok(
        dir.path(),
        &["init", "project", "--title", "Synthetic scope guard"],
    );
    assert_ok(
        dir.path(),
        &["import", "md", "manuscript", "--project", "project"],
    );
    assert_ok(
        dir.path(),
        &[
            "kit",
            "export",
            "--project",
            "project",
            "--scope",
            "reader",
            "--upto",
            "1.1.1.1",
            "--out",
            "reader-kit",
        ],
    );
    let (code, _, error) = run(
        dir.path(),
        &[
            "canon",
            "sync",
            "--project",
            "project",
            "--canon",
            "reader-kit",
        ],
    );
    assert_eq!(code, 1, "scoped merge must refuse: {error}");
    assert!(error.contains("Author archive"), "{error}");
    let (code, _, error) = run(
        dir.path(),
        &["import", "md", "reader-kit/prose", "--project", "project"],
    );
    assert_eq!(code, 1, "scoped Markdown replacement must refuse: {error}");
    assert!(error.contains("scoped"), "{error}");
    let store = byron_core::Store::open(dir.path().join("project/canon.db")).unwrap();
    let scenes = store.scenes(&byron_core::Scope::Author).unwrap();
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].text, text);
}

// ---- the action registry on the command line (journeys A-02, A-03) ---------

/// `byron actions`, `byron do` and `byron mcp` are the same registry: the
/// names agree, `do` prints JSON and honours the session's scope, and the
/// MCP server writes nothing but JSON-RPC lines to stdout.
#[test]
fn actions_do_and_mcp_share_one_registry() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("series.byron");
    let bin = env!("CARGO_BIN_EXE_byron");
    let run = |args: &[&str]| {
        let out = Command::new(bin).args(args).output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let p = project.to_str().unwrap();
    assert_eq!(run(&["init", p, "--title", "Series"]).0, 0);
    let (code, _, err) = run(&[
        "canon",
        "add",
        "entity",
        "--project",
        p,
        "--kind",
        "character",
        "--name",
        "Ana",
    ]);
    assert_eq!(code, 0, "{err}");
    let (_, canon, _) = run(&["do", "canon_at", "--project", p]);
    let canon: serde_json::Value = serde_json::from_str(&canon).unwrap();
    let ana = canon["entities"][0]["id"].as_str().unwrap().to_string();

    let (code, listed, _) = run(&["actions", "--json"]);
    assert_eq!(code, 0);
    let listed: serde_json::Value = serde_json::from_str(&listed).unwrap();
    let names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"canon_at") && names.contains(&"kit_export"));

    // An author records a fact twice; the second run changes nothing.
    let fact =
        format!(r#"{{"subject":"{ana}","predicate":"rank","object":"cadet","true_from":"1.2.1"}}"#);
    let fact = fact.as_str();
    let (code, out, err) = run(&[
        "do",
        "canon_record_fact",
        "--project",
        p,
        "--args",
        fact,
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{err}");
    let dry: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (dry["dry_run"].clone(), dry["changed"].clone()),
        (serde_json::json!(true), serde_json::json!(true))
    );
    let (_, out, _) = run(&["do", "canon_record_fact", "--project", p, "--args", fact]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["changed"],
        true
    );
    let (_, out, _) = run(&["do", "canon_record_fact", "--project", p, "--args", fact]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["changed"],
        false
    );

    // A reader through chapter 1 does not see the chapter 2 fact, and cannot write.
    let (code, out, _) = run(&[
        "do",
        "canon_at",
        "--project",
        p,
        "--scope",
        "reader",
        "--through-chapter",
        "1",
    ]);
    assert_eq!(code, 0);
    assert!(!out.contains("cadet"), "{out}");
    let (code, out, _) = run(&[
        "do",
        "canon_at",
        "--project",
        p,
        "--scope",
        "reader",
        "--through-chapter",
        "2",
    ]);
    assert_eq!(code, 0);
    assert!(out.contains("cadet"));
    let (code, out, _) = run(&[
        "do",
        "canon_record_fact",
        "--project",
        p,
        "--scope",
        "reader",
        "--through-chapter",
        "2",
        "--args",
        fact,
    ]);
    assert_eq!(code, 2);
    let refused: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(refused["next"].as_str().unwrap().contains("scope `author`"));
    let (code, _, err) = run(&["do", "canon_at", "--project", p, "--scope", "reader"]);
    assert_eq!(code, 1);
    assert!(err.contains("--through-chapter"), "{err}");

    // The MCP server: every stdout line is a JSON-RPC message.
    let mut child = Command::new(bin)
        .args([
            "mcp",
            "--project",
            p,
            "--scope",
            "reader",
            "--through-chapter",
            "1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            concat!(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, "\n",
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "\n",
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, "\n",
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"canon_at","arguments":{}}}"#, "\n",
            )
            .as_bytes(),
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let replies: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("stdout carries only JSON"))
        .collect();
    assert_eq!(replies.len(), 3);
    assert!(replies.iter().all(|r| r["jsonrpc"] == "2.0"));
    let tools: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools, names,
        "the MCP server lists exactly what `byron actions` lists"
    );
    assert!(
        !replies[2]["result"]["structuredContent"]
            .to_string()
            .contains("cadet"),
        "the reader session leaked a later fact"
    );
}

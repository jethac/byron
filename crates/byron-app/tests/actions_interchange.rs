//! Integration tests for B-07 & B-08 registry actions via MCP (`card_import`,
//! `voice_phase_import_card`, `card_export`, `lorebook_import`,
//! `plan_templates`, `plan_apply_template`).

use byron_app::actions::{self, AgentSession};
use byron_app::mcp;
use byron_studio::{Position, Scope, StudioProject};
use serde_json::{json, Value};

fn tool(session: &AgentSession, name: &str, arguments: Value) -> (Value, bool) {
    let reply = mcp::handle(
        session,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
    )
    .expect("MCP reply");
    let result = &reply["result"];
    (
        result["structuredContent"].clone(),
        result["isError"].as_bool().unwrap(),
    )
}

#[test]
fn card_import_export_and_lorebook_actions_support_dry_run_idempotency_and_scope() {
    let dir = tempfile::tempdir().unwrap();
    let proj_path = dir.path().join("series.byron");
    StudioProject::create(&proj_path, "Interchange Test", "original").unwrap();

    let card_path = dir.path().join("lin_v3.json");
    let card_json = json!({
        "spec": "chara_card_v3",
        "spec_version": "3.0",
        "data": {
            "name": "Lin Orlov",
            "description": "Watchmaker.",
            "personality": "Patient and meticulous.",
            "system_prompt": "AUTHOR-ONLY prompt.",
            "vendor_extra": { "x": 99 },
            "character_book": {
                "name": "Watchtower",
                "entries": [
                    {
                        "id": 1,
                        "name": "Mainspring Oath",
                        "keys": ["oath", "mainspring"],
                        "content": "Clockmakers never sell an uncalibrated chime."
                    }
                ]
            }
        }
    });
    std::fs::write(&card_path, serde_json::to_vec_pretty(&card_json).unwrap()).unwrap();

    let author = AgentSession::open(&proj_path, Scope::Author).unwrap();
    let reader = AgentSession::open(
        &proj_path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, 5),
        },
    )
    .unwrap();

    // Reader session cannot run write actions.
    let (err, is_err) = tool(
        &reader,
        "card_import",
        json!({ "path": card_path.to_str().unwrap() }),
    );
    assert!(is_err);
    assert!(err["error"].as_str().unwrap().contains("Author session"));
    assert!(!err["next"].as_str().unwrap().is_empty());

    // Dry run previews without changing the project.
    let (dry, is_err) = tool(
        &author,
        "card_import",
        json!({
            "path": card_path.to_str().unwrap(),
            "request_key": "lin-card-1",
            "dry_run": true
        }),
    );
    assert!(!is_err, "{dry}");
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["changed"], true);
    assert_eq!(dry["imported"]["lorebook_facts"], 1);
    let (status_after_dry, _) = tool(&author, "project_status", json!({}));
    assert_eq!(status_after_dry["visible"]["entities"], 0);

    // Real import through the `voice_phase_import_card` alias works too.
    let res = actions::call(
        &author,
        "voice_phase_import_card",
        &json!({
            "path": card_path.to_str().unwrap(),
            "request_key": "lin-card-1"
        }),
    )
    .unwrap();
    assert_eq!(res["dry_run"], false);
    assert_eq!(res["changed"], true);
    let phase_id = res["imported"]["phase_id"].as_str().unwrap().to_string();

    // Repeating with same request_key is idempotent (changed: false).
    let (repeat, is_err) = tool(
        &author,
        "card_import",
        json!({
            "path": card_path.to_str().unwrap(),
            "request_key": "lin-card-1"
        }),
    );
    assert!(!is_err, "{repeat}");
    assert_eq!(repeat["changed"], false);

    // Imported lorebook fact is visible to Author as Proposed, invisible to Reader.
    let (author_canon, _) = tool(&author, "canon_at", json!({}));
    assert_eq!(author_canon["facts"].as_array().unwrap().len(), 1);
    assert_eq!(author_canon["facts"][0]["confidence"], "proposed");
    let (reader_canon, _) = tool(&reader, "canon_at", json!({}));
    assert_eq!(reader_canon["facts"].as_array().unwrap().len(), 0);

    // Export as PNG (dry run, then real, then idempotent repeat).
    let out_png = dir.path().join("exported_lin.png");
    let (exp_dry, is_err) = tool(
        &author,
        "card_export",
        json!({ "phase": phase_id, "format": "png", "dry_run": true }),
    );
    assert!(!is_err, "{exp_dry}");
    assert_eq!(exp_dry["dry_run"], true);
    assert!(!out_png.exists());

    let (exp_real, is_err) = tool(
        &author,
        "card_export",
        json!({
            "phase": phase_id,
            "format": "png",
            "out": out_png.to_str().unwrap()
        }),
    );
    assert!(!is_err, "{exp_real}");
    assert_eq!(exp_real["changed"], true);
    assert!(out_png.exists());

    let (exp_again, is_err) = tool(
        &author,
        "card_export",
        json!({
            "phase": phase_id,
            "format": "png",
            "out": out_png.to_str().unwrap()
        }),
    );
    assert!(!is_err, "{exp_again}");
    assert_eq!(exp_again["changed"], false);

    // Standalone lorebook_import action.
    let lb_path = dir.path().join("world.json");
    std::fs::write(
        &lb_path,
        serde_json::to_vec(&json!({
            "name": "Clockwork Rules",
            "entries": {
                "0": {
                    "uid": 0,
                    "key": ["bell"],
                    "comment": "Noon Bell",
                    "content": "Rings thirteen times on solstice."
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let (lb_res, is_err) = tool(
        &author,
        "lorebook_import",
        json!({ "path": lb_path.to_str().unwrap(), "request_key": "lb-1" }),
    );
    assert!(!is_err, "{lb_res}");
    assert_eq!(lb_res["changed"], true);
    assert_eq!(lb_res["imported"]["facts_imported"], 1);
    let (lb_again, is_err) = tool(
        &author,
        "lorebook_import",
        json!({ "path": lb_path.to_str().unwrap(), "request_key": "lb-1" }),
    );
    assert!(!is_err, "{lb_again}");
    assert_eq!(lb_again["changed"], false);
}

#[test]
fn plan_templates_and_plan_apply_template_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let proj_path = dir.path().join("tpl.byron");
    StudioProject::create(&proj_path, "Template Test", "original").unwrap();

    let author = AgentSession::open(&proj_path, Scope::Author).unwrap();
    let reader = AgentSession::open(
        &proj_path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, 3),
        },
    )
    .unwrap();

    // Reader can list templates (pure static metadata).
    let (list, is_err) = tool(&reader, "plan_templates", json!({}));
    assert!(!is_err, "{list}");
    assert!(list["templates"].as_array().unwrap().len() >= 5);

    // Reader cannot apply a template.
    let (refused, is_err) = tool(
        &reader,
        "plan_apply_template",
        json!({ "template": "three_act" }),
    );
    assert!(is_err);
    assert!(!refused["next"].as_str().unwrap().is_empty());

    // Author dry-run previews without modifying plan.
    let (dry, is_err) = tool(
        &author,
        "plan_apply_template",
        json!({ "template": "seven_point", "chapters": 14, "dry_run": true }),
    );
    assert!(!is_err, "{dry}");
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["changed"], true);
    assert_eq!(dry["created"], 8); // root + 7 beats
    let (plan_before, _) = tool(&author, "plan_list", json!({}));
    assert_eq!(plan_before["nodes"].as_array().unwrap().len(), 0);

    // Real apply writes nodes with empty summaries.
    let (applied, is_err) = tool(
        &author,
        "plan_apply_template",
        json!({ "template": "seven_point", "chapters": 14 }),
    );
    assert!(!is_err, "{applied}");
    assert_eq!(applied["changed"], true);
    assert_eq!(applied["created"], 8);
    for node in applied["nodes"].as_array().unwrap() {
        assert_eq!(node["summary"], "");
    }

    // Re-applying is idempotent.
    let (again, is_err) = tool(
        &author,
        "plan_apply_template",
        json!({ "template": "seven_point", "chapters": 14 }),
    );
    assert!(!is_err, "{again}");
    assert_eq!(again["changed"], false);
    assert_eq!(again["created"], 0);

    // Unknown template gives helpful {error, next}.
    let (bad, is_err) = tool(
        &author,
        "plan_apply_template",
        json!({ "template": "nonexistent_structure" }),
    );
    assert!(is_err);
    assert!(bad["error"]
        .as_str()
        .unwrap()
        .contains("unknown story template"));
    assert!(bad["next"].as_str().unwrap().contains("plan_templates"));
}

#[test]
fn multi_format_import_and_export_actions_support_dry_run_idempotency_and_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let proj_path = dir.path().join("formats.byron");
    StudioProject::create(&proj_path, "Multi Format", "original").unwrap();

    let author = AgentSession::open(&proj_path, Scope::Author).unwrap();
    let reader = AgentSession::open(
        &proj_path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, 5),
        },
    )
    .unwrap();

    // 1. Fountain import -> export -> idempotent repeat
    let f_in = dir.path().join("script.fountain");
    std::fs::write(
        &f_in,
        "Title: Test Script\n\nINT. DOCKS - NIGHT\n\nMIRA\nWatch the lantern.\n",
    )
    .unwrap();

    // Reader cannot import.
    let (refused, is_err) = tool(
        &reader,
        "fountain_import",
        json!({ "path": f_in.to_str().unwrap() }),
    );
    assert!(is_err);
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("Author session"));

    // Dry run does not mutate project.
    let (dry, is_err) = tool(
        &author,
        "fountain_import",
        json!({ "path": f_in.to_str().unwrap(), "dry_run": true }),
    );
    assert!(!is_err, "{dry}");
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["changed"], true);

    let (imp, is_err) = tool(
        &author,
        "fountain_import",
        json!({ "path": f_in.to_str().unwrap() }),
    );
    assert!(!is_err, "{imp}");
    assert_eq!(imp["changed"], true);
    assert_eq!(imp["imported"]["scenes"], 1);

    // Repeating same import reports already_imported / changed: false.
    let (dup, is_err) = tool(
        &author,
        "fountain_import",
        json!({ "path": f_in.to_str().unwrap() }),
    );
    assert!(!is_err, "{dup}");
    assert_eq!(dup["changed"], false);
    assert_eq!(dup["already_imported"], true);

    // Fountain export + idempotent repeat
    let f_out = dir.path().join("exported.fountain");
    let (exp, is_err) = tool(
        &author,
        "fountain_export",
        json!({ "out": f_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{exp}");
    assert_eq!(exp["changed"], true);
    let (exp2, is_err) = tool(
        &author,
        "fountain_export",
        json!({ "out": f_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{exp2}");
    assert_eq!(exp2["changed"], false);

    // 2. Publish DOCX -> import DOCX into a second project via `docx_import`
    let pub_dir = dir.path().join("docx_pub");
    let (pub_res, is_err) = tool(
        &author,
        "publish",
        json!({ "format": "docx", "out": pub_dir.to_str().unwrap() }),
    );
    assert!(!is_err, "{pub_res}");

    let proj2 = dir.path().join("docx_reimport.byron");
    StudioProject::create(&proj2, "DOCX Target", "original").unwrap();
    let author2 = AgentSession::open(&proj2, Scope::Author).unwrap();
    let (docx_res, is_err) = tool(
        &author2,
        "docx_import",
        json!({ "path": pub_dir.join("manuscript.docx").to_str().unwrap() }),
    );
    assert!(!is_err, "{docx_res}");
    assert_eq!(docx_res["changed"], true);
    assert_eq!(docx_res["imported"]["scenes"], 1);

    // 3. yWriter export -> re-import into a third project
    let yw_out = dir.path().join("out.yw7");
    let (yw_exp, is_err) = tool(
        &author,
        "ywriter_export",
        json!({ "out": yw_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{yw_exp}");
    assert_eq!(yw_exp["changed"], true);
    let proj3 = dir.path().join("yw_target.byron");
    StudioProject::create(&proj3, "YW Target", "original").unwrap();
    let author3 = AgentSession::open(&proj3, Scope::Author).unwrap();
    let (yw_imp, is_err) = tool(
        &author3,
        "ywriter_import",
        json!({ "path": yw_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{yw_imp}");
    assert_eq!(yw_imp["changed"], true);
    assert_eq!(yw_imp["imported"]["scenes"], 1);

    // 4. Plottr export -> re-import into a fourth project
    let pltr_out = dir.path().join("out.pltr");
    let (pltr_exp, is_err) = tool(
        &author,
        "plottr_export",
        json!({ "out": pltr_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{pltr_exp}");
    assert_eq!(pltr_exp["changed"], true);
    let proj4 = dir.path().join("pltr_target.byron");
    StudioProject::create(&proj4, "PLTR Target", "original").unwrap();
    let author4 = AgentSession::open(&proj4, Scope::Author).unwrap();
    let (pltr_imp, is_err) = tool(
        &author4,
        "plottr_import",
        json!({ "path": pltr_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{pltr_imp}");
    assert_eq!(pltr_imp["changed"], true);

    // 5. Scrivener & Manuskript action import
    let scriv = dir.path().join("mini.scriv");
    std::fs::create_dir_all(scriv.join("Files").join("Data").join("U1")).unwrap();
    std::fs::write(
        scriv.join("mini.scrivx"),
        r#"<ScrivenerProject><Binder><BinderItem UUID="D" Type="DraftFolder"><Title>Draft</Title><Children><BinderItem UUID="U1" Type="Text"><Title>Scene One</Title></BinderItem></Children></BinderItem></Binder></ScrivenerProject>"#,
    )
    .unwrap();
    std::fs::write(
        scriv
            .join("Files")
            .join("Data")
            .join("U1")
            .join("content.txt"),
        "Scrivener prose.",
    )
    .unwrap();
    let (scriv_imp, is_err) = tool(
        &author4,
        "scrivener_import",
        json!({ "path": scriv.to_str().unwrap() }),
    );
    assert!(!is_err, "{scriv_imp}");
    assert_eq!(scriv_imp["changed"], true);
    assert_eq!(scriv_imp["imported"]["scenes"], 1);

    let msk = dir.path().join("mini_msk");
    std::fs::create_dir_all(msk.join("outline").join("0-Ch1")).unwrap();
    std::fs::write(
        msk.join("outline").join("0-Ch1").join("0-Sc1.md"),
        "title: Msk Scene\n\nManuskript prose.",
    )
    .unwrap();
    let (msk_imp, is_err) = tool(
        &author4,
        "manuskript_import",
        json!({ "path": msk.to_str().unwrap() }),
    );
    assert!(!is_err, "{msk_imp}");
    assert_eq!(msk_imp["changed"], true);
    assert_eq!(msk_imp["imported"]["scenes"], 1);

    // Regression: two Scrivener bundles with identical prose but different research notes
    // must BOTH import cleanly rather than colliding on scene text alone.
    let scriv2 = dir.path().join("mini_with_research.scriv");
    std::fs::create_dir_all(scriv2.join("Files").join("Data").join("U1")).unwrap();
    std::fs::create_dir_all(scriv2.join("Files").join("Data").join("R1")).unwrap();
    std::fs::write(
        scriv2.join("mini.scrivx"),
        r#"<ScrivenerProject><Binder>
            <BinderItem UUID="D" Type="DraftFolder"><Title>Draft</Title><Children>
                <BinderItem UUID="U1" Type="Text"><Title>Scene One</Title></BinderItem>
            </Children></BinderItem>
            <BinderItem UUID="RF" Type="ResearchFolder"><Title>Research</Title><Children>
                <BinderItem UUID="R1" Type="Text"><Title>Harbour Map</Title></BinderItem>
            </Children></BinderItem>
        </Binder></ScrivenerProject>"#,
    )
    .unwrap();
    std::fs::write(
        scriv2
            .join("Files")
            .join("Data")
            .join("U1")
            .join("content.txt"),
        "Scrivener prose.",
    )
    .unwrap();
    std::fs::write(
        scriv2
            .join("Files")
            .join("Data")
            .join("R1")
            .join("content.txt"),
        "North jetty depth is twelve fathoms.",
    )
    .unwrap();
    let (scriv2_imp, is_err) = tool(
        &author4,
        "scrivener_import",
        json!({ "path": scriv2.to_str().unwrap() }),
    );
    assert!(!is_err, "{scriv2_imp}");
    assert_eq!(
        scriv2_imp["changed"], true,
        "second Scrivener bundle with new research notes was wrongly skipped: {scriv2_imp}"
    );
    let (notes_res, is_err) = tool(&author4, "note_list", json!({}));
    assert!(!is_err, "{notes_res}");
    assert!(
        notes_res.to_string().contains("twelve fathoms"),
        "expected imported research note in note_list: {notes_res}"
    );
}

#[test]
fn obsidian_export_and_import_actions_support_scope_dry_run_and_idempotency() {
    let dir = tempfile::tempdir().unwrap();
    let proj_path = dir.path().join("obs.byron");
    StudioProject::create(&proj_path, "Obsidian Test", "original").unwrap();

    let author = AgentSession::open(&proj_path, Scope::Author).unwrap();
    let reader = AgentSession::open(
        &proj_path,
        Scope::Reader {
            upto: Position::end_of_chapter(1, 2),
        },
    )
    .unwrap();

    // Seed an entity with late reveal + a ch 1 scene + a ch 5 scene + a notebook note.
    let (ent_res, _) = tool(
        &author,
        "canon_record_entity",
        json!({ "name": "Secret True Name", "notes": "AUTHOR-ONLY note", "request_key": "e1" }),
    );
    let eid = ent_res["id"].as_str().unwrap().to_string();
    let _ = tool(
        &author,
        "canon_record_alias",
        json!({ "entity": eid, "name": "The Stranger", "known_from": "1.1.1" }),
    );
    let _ = tool(
        &author,
        "canon_record_fact",
        json!({
            "subject": eid,
            "predicate": "allegiance",
            "object": "LATE-SECRET",
            "true_from": "1.1.1",
            "revealed_at": "1.5.1",
            "note": "AUTHOR-ONLY citation"
        }),
    );
    let _ = tool(
        &author,
        "scene_add",
        json!({ "title": "Opening", "chapter": 1, "scene": 1 }),
    );
    let _ = tool(
        &author,
        "scene_save",
        json!({ "scene": "1.1.1", "text": "The Stranger arrived at dawn." }),
    );
    let _ = tool(
        &author,
        "scene_add",
        json!({ "title": "Reveal", "chapter": 5, "scene": 1 }),
    );
    let _ = tool(
        &author,
        "scene_save",
        json!({ "scene": "1.5.1", "text": "FUTURE-CH5 Secret True Name spoke." }),
    );
    let _ = tool(
        &author,
        "note_add",
        json!({ "body": "AUTHOR-ONLY scratchpad" }),
    );

    // Reader cannot write an export or import.
    let (_, is_err) = tool(&reader, "obsidian_export", json!({ "dry_run": true }));
    assert!(is_err);
    let (_, is_err) = tool(
        &reader,
        "obsidian_import",
        json!({ "path": dir.path().to_str().unwrap() }),
    );
    assert!(is_err);

    // Author exports a Reader(ch 2) vault -> dry run, then write, then idempotent repeat.
    let scoped_out = dir.path().join("vault_reader");
    let (dry, is_err) = tool(
        &author,
        "obsidian_export",
        json!({ "scope": "reader", "through_chapter": 2, "dry_run": true }),
    );
    assert!(!is_err, "{dry}");
    assert_eq!(dry["would_export"]["scenes"], 1);
    assert_eq!(dry["would_export"]["notebook"], 0);
    assert!(!scoped_out.exists());

    let (exp, is_err) = tool(
        &author,
        "obsidian_export",
        json!({
            "scope": "reader",
            "through_chapter": 2,
            "out": scoped_out.to_str().unwrap()
        }),
    );
    assert!(!is_err, "{exp}");
    assert_eq!(exp["changed"], true);

    let (exp_again, is_err) = tool(
        &author,
        "obsidian_export",
        json!({
            "scope": "reader",
            "through_chapter": 2,
            "out": scoped_out.to_str().unwrap()
        }),
    );
    assert!(!is_err, "{exp_again}");
    assert_eq!(exp_again["changed"], false);

    // Export full Author vault and import into a second project via `obsidian_import`.
    let author_out = dir.path().join("vault_author");
    let (aexp, is_err) = tool(
        &author,
        "obsidian_export",
        json!({ "out": author_out.to_str().unwrap() }),
    );
    assert!(!is_err, "{aexp}");
    assert_eq!(aexp["changed"], true);

    let proj2 = dir.path().join("obs_reimport.byron");
    StudioProject::create(&proj2, "Reimported", "original").unwrap();
    let author2 = AgentSession::open(&proj2, Scope::Author).unwrap();
    let (imp_dry, is_err) = tool(
        &author2,
        "obsidian_import",
        json!({ "path": author_out.to_str().unwrap(), "dry_run": true, "request_key": "obs-1" }),
    );
    assert!(!is_err, "{imp_dry}");
    assert_eq!(imp_dry["dry_run"], true);
    assert_eq!(imp_dry["changed"], true);

    let (imp, is_err) = tool(
        &author2,
        "obsidian_import",
        json!({ "path": author_out.to_str().unwrap(), "request_key": "obs-1" }),
    );
    assert!(!is_err, "{imp}");
    assert_eq!(imp["changed"], true);
    assert_eq!(imp["imported"]["scenes"], 2);
    assert_eq!(imp["imported"]["entities"], 1);

    let (imp_again, is_err) = tool(
        &author2,
        "obsidian_import",
        json!({ "path": author_out.to_str().unwrap(), "request_key": "obs-1" }),
    );
    assert!(!is_err, "{imp_again}");
    assert_eq!(imp_again["changed"], false);
}

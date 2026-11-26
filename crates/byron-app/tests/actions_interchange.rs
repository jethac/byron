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

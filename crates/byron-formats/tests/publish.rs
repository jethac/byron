//! Manuscript publication: HTML and DOCX (#14 publishing lane).
//!
//! Contracts under test (recorded on issue #14 before implementation):
//! `publish_html(store, out)` / `publish_docx(store, out)` write exactly one
//! clearly named artifact (`manuscript.html` / `manuscript.docx`) into a new
//! or empty directory, refuse non-empty destinations and duplicate scene
//! positions before any write, preserve paragraphs/line-breaks/Unicode
//! without interpreting Markdown, escape everything safely, never include
//! private metadata, and produce deterministic bytes. The DOCX must be a
//! real OOXML ZIP: the tests parse it back entry-by-entry (EOCD, central
//! directory, local headers, CRC-32 verification) and validate the XML.

mod common;

use byron_core::model::SceneStatus;
use byron_core::{Position, Store};
use byron_formats::{publish_docx, publish_html};
use common::*;

const PLAN_SECRET: &str = "secret: Alice is Vane";
const MARKER_NOTE: &str = "she is lying about the debt";
const CARD_PROMPT: &str = "SECRET direction";

fn scene(store: &Store, pos: &str, title: &str, text: &str) {
    store
        .upsert_scene(&byron_core::model::Scene {
            id: byron_core::SceneId::new(),
            position: Position::parse(pos).unwrap(),
            title: title.into(),
            text: text.into(),
            status: SceneStatus::Written,
        })
        .unwrap();
}

// ---------------------------------------------------------------- HTML ----

#[test]
fn publish_html_writes_one_artifact_in_stable_scene_order() {
    let store = Store::open_memory().unwrap();
    scene(&store, "1.2.1", "Later chapter", "Second.");
    scene(&store, "1.1.2", "B scene", "Middle.");
    scene(&store, "1.1.1", "Opening", "First.");

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();

    let files: Vec<String> = dir_snapshot(&out).keys().cloned().collect();
    assert_eq!(files, vec!["manuscript.html"], "exactly one named artifact");

    let html = std::fs::read_to_string(out.join("manuscript.html")).unwrap();
    let h1 = html.find("1.1.1 — Opening").expect("scene 1.1.1 heading");
    let h2 = html.find("1.1.2 — B scene").expect("scene 1.1.2 heading");
    let h3 = html
        .find("1.2.1 — Later chapter")
        .expect("scene 1.2.1 heading");
    assert!(
        h1 < h2 && h2 < h3,
        "scenes must appear in stable position order"
    );
    assert!(html.contains("First."));
}

#[test]
fn publish_html_escapes_markup_and_preserves_paragraph_structure() {
    let store = Store::open_memory().unwrap();
    let text = "Fish <b>&</b> \"chips\" 'au jus'\nsoft line\nbreaks stay.\n\nSecond pára — 東京 🌊.\n\n\n\nAfter blank runs.";
    scene(&store, "1.1.1", "Esc <ape> & \"test\"", text);

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();
    let html = std::fs::read_to_string(out.join("manuscript.html")).unwrap();

    // Nothing raw survives: markup must be escaped everywhere.
    assert!(!html.contains("<b>"), "raw markup leaked: {html}");
    assert!(
        html.contains("Fish &lt;b&gt;&amp;&lt;/b&gt; &quot;chips&quot; &#39;au jus&#39;"),
        "escaped prose missing: {html}"
    );
    assert!(
        html.contains("Esc &lt;ape&gt; &amp; &quot;test&quot;"),
        "escaped title missing: {html}"
    );

    // Paragraphs and line breaks are preserved: extraction reconstructs the
    // text (CRLF-free here), empty paragraphs included.
    let paras = html_paragraphs(&html);
    let joined = paras.join("\n\n");
    assert_eq!(joined, text, "paragraph/line-break structure must survive");
    assert!(html.contains("<br>"), "soft line breaks use <br>");
    assert!(paras.contains(&String::new()), "blank-run paragraphs kept");
}

#[test]
fn publish_html_never_interprets_markdown() {
    let store = Store::open_memory().unwrap();
    scene(
        &store,
        "1.1.1",
        "",
        "# Not a heading\n\n**bold** and `code` and [link](url) stay literal.",
    );
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();
    let html = std::fs::read_to_string(out.join("manuscript.html")).unwrap();

    assert!(!html.contains("<h3>"), "markdown must not be interpreted");
    assert!(!html.contains("<strong>"), "no <strong> from **");
    assert!(!html.contains("<code>"), "no <code> from backticks");
    assert!(!html.contains("<a href"), "no links from [..](..)");
    let paras = html_paragraphs(&html);
    assert!(paras.contains(&"# Not a heading".to_string()));
    assert!(paras.contains(&"**bold** and `code` and [link](url) stay literal.".to_string()));
}

#[test]
fn publish_html_preserves_unicode_and_control_char_sanitisation() {
    let store = Store::open_memory().unwrap();
    let text = "Zoë 🌊 arrived at 東京 café — مرحبا.\n\nBell\u{7} rang, then \u{FFFE}glitch.";
    scene(&store, "1.1.1", "Unicödé 中文", text);
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();
    let html = std::fs::read_to_string(out.join("manuscript.html")).unwrap();

    assert!(
        html.contains("Zoë 🌊 arrived at 東京 café — مرحبا."),
        "{html}"
    );
    assert!(html.contains("Unicödé 中文"), "{html}");
    // Unrepresentable control/noncharacters become U+FFFD; the file stays
    // valid text.
    assert!(html.contains('\u{FFFD}'), "sanitised to replacement char");
    assert!(!html.contains('\u{7}'), "raw control char must not survive");
    assert!(!html.contains('\u{FFFE}'), "noncharacter must not survive");
}

#[test]
fn publish_html_refuses_nonempty_target_and_duplicate_positions_before_writes() {
    let store = Store::open_memory().unwrap();
    scene(&store, "1.1.1", "One", "Hello.");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();
    let before = dir_snapshot(&out);

    assert!(
        publish_html(&store, &out).is_err(),
        "non-empty destination refused"
    );
    assert_eq!(dir_snapshot(&out), before, "target untouched on refusal");

    // Duplicate scene positions would silently overwrite each other in a
    // single document — refuse before any write, leaving the target absent.
    scene(&store, "1.1.1", "Duplicate occupant", "Clash.");
    let fresh = tmp.path().join("clash");
    let err = publish_html(&store, &fresh).unwrap_err();
    assert!(
        err.to_string().contains("duplicate scene position"),
        "{err}"
    );
    assert!(!fresh.exists(), "rejection must create nothing");

    // An existing EMPTY directory is accepted.
    let empty = tmp.path().join("empty-dir");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(
        publish_html(&store, &empty).is_err(),
        "duplicates are still refused for the empty target"
    );
    let ok_store = Store::open_memory().unwrap();
    scene(&ok_store, "1.1.1", "Solo", "Text.");
    publish_html(&ok_store, &empty).unwrap();
    assert!(empty.join("manuscript.html").exists());
}

#[test]
fn publish_html_renders_whitespace_runs_preserved_via_pre_wrap_css() {
    let store = Store::open_memory().unwrap();
    let text = "  two leading spaces\nmid \t tab   runs  kept\ntrailing spaces   \n\n\tTab-indented para  end. ";
    scene(&store, "1.1.1", "", text);

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();
    let html = std::fs::read_to_string(out.join("manuscript.html")).unwrap();

    // Rendered preservation requires the stylesheet: browsers collapse
    // space/tab runs by default, so the prose container must carry a
    // self-contained `white-space: pre-wrap` rule.
    let style = html
        .split_once("<style>")
        .expect("self-contained <style> block")
        .1
        .split_once("</style>")
        .expect("closed <style> block")
        .0;
    assert!(
        style.contains("white-space:pre-wrap"),
        "scene prose must render with pre-wrap: {style}"
    );
    assert!(
        style.contains("section p"),
        "rule must target the scene prose paragraphs: {style}"
    );

    // Raw whitespace runs survive byte-exactly in the published source, and
    // with pre-wrap in effect that is exactly what the browser renders.
    assert!(html.contains("  two leading spaces"), "{html}");
    assert!(html.contains("mid \t tab   runs  kept"), "{html}");
    assert!(html.contains("trailing spaces   "), "{html}");
    assert!(html.contains("\tTab-indented para  end. "), "{html}");
    let paras = html_paragraphs(&html);
    assert_eq!(paras.join("\n\n"), text, "extraction stays exact");
}

#[test]
fn publish_html_never_contains_private_metadata() {
    let (store, _rich) = rich_store();
    store.capture_note(NOTE_BODY).unwrap();
    let rec = byron_core::repo::queue::ProposalRecord {
        id: byron_core::ProposalId::new(),
        kind: "marker_reanchor".into(),
        payload: serde_json::json!({"note": ANCHOR_NOTE}),
        status: byron_core::repo::queue::ProposalStatus::Pending,
        rank: 1.0,
        created_at: "2026-02-01T09:30:00Z".into(),
    };
    store.upsert_proposal_record(&rec).unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("html");
    publish_html(&store, &out).unwrap();

    let text = folder_text(&out);
    for secret in [
        NOTE_BODY,
        ANCHOR_NOTE,
        PLAN_SECRET,
        MARKER_NOTE,
        CARD_PROMPT,
        "bunny notebook",
        "protagonist; secret identity",
    ] {
        assert!(!text.contains(secret), "private string leaked: {secret}");
    }
}

// ---------------------------------------------------------------- DOCX ----

#[test]
fn publish_docx_is_a_real_ooxml_zip_that_reads_back() {
    let store = Store::open_memory().unwrap();
    scene(&store, "1.2.1", "Later chapter", "Second.");
    scene(
        &store,
        "1.1.1",
        "Opening",
        "First paragraph.\n\nSecond one.",
    );

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();

    let files: Vec<String> = dir_snapshot(&out).keys().cloned().collect();
    assert_eq!(files, vec!["manuscript.docx"], "exactly one named artifact");
    let bytes = std::fs::read(out.join("manuscript.docx")).unwrap();
    assert!(
        bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04]),
        "ZIP signature"
    );

    let entries = zip_entries(&bytes);
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    for required in [
        "[Content_Types].xml",
        "_rels/.rels",
        "docProps/core.xml",
        "docProps/app.xml",
        "word/document.xml",
        "word/_rels/document.xml.rels",
        "word/styles.xml",
    ] {
        assert!(
            names.contains(&required),
            "missing OOXML part {required}: {names:?}"
        );
    }
    assert_eq!(names[0], "[Content_Types].xml", "content types first");

    let get = |name: &str| -> String {
        String::from_utf8(entries.iter().find(|(n, _)| n == name).unwrap().1.clone()).unwrap()
    };
    let content_types = get("[Content_Types].xml");
    assert!(
        content_types.contains("wordprocessingml.document.main+xml"),
        "document override present"
    );
    let document = get("word/document.xml");
    assert_well_formed_xml(&document);
    assert_well_formed_xml(&get("[Content_Types].xml"));
    assert_well_formed_xml(&get("_rels/.rels"));
    assert_well_formed_xml(&get("word/styles.xml"));

    // Scene headings in stable order, styled as headings; prose paragraphs
    // present in the body.
    let h1 = document
        .find("1.1.1 — Opening")
        .expect("scene heading 1.1.1");
    let h2 = document
        .find("1.2.1 — Later chapter")
        .expect("scene heading 1.2.1");
    assert!(h1 < h2, "stable scene order inside document.xml");
    assert!(
        document.matches("<w:pStyle w:val=\"Heading2\"/>").count() >= 2,
        "scene headings styled"
    );
    assert!(document.contains("First paragraph."), "{document}");
    assert!(document.contains("Second one."), "{document}");
    assert!(
        document.contains("xml:space=\"preserve\""),
        "space-preserving text runs"
    );
}

#[test]
fn publish_docx_reconstructs_paragraphs_line_breaks_and_unicode() {
    let store = Store::open_memory().unwrap();
    let text = "Fish & \"chips\"\nsoft break\ttab kept.\n\nSecond pára — Zoë 東京 🌊 مرحبا.\n\n\n\nTrailing blank above.";
    scene(&store, "1.1.1", "Unicödé 中文", text);

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();
    let bytes = std::fs::read(out.join("manuscript.docx")).unwrap();
    let entries = zip_entries(&bytes);
    let document = String::from_utf8(
        entries
            .iter()
            .find(|(n, _)| n == "word/document.xml")
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();
    assert_well_formed_xml(&document);

    let reconstructed = docx_text(&document);
    assert_eq!(reconstructed, text, "paragraph/line-break/Unicode fidelity");
}

#[test]
fn publish_docx_uses_explicit_w_tab_elements_for_tabs() {
    let store = Store::open_memory().unwrap();
    let text = "col1\tcol2\t\tcol4\n\tleading tab\na  b   c  double  spaces  kept";
    scene(&store, "1.1.1", "", text);

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();
    let bytes = std::fs::read(out.join("manuscript.docx")).unwrap();
    let entries = zip_entries(&bytes);
    let document = String::from_utf8(
        entries
            .iter()
            .find(|(n, _)| n == "word/document.xml")
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();
    assert_well_formed_xml(&document);

    assert!(document.contains("<w:tab/>"), "tabs are w:tab elements");
    assert!(
        !document.contains('\t'),
        "no literal tab may survive inside the XML: {document}"
    );

    let reconstructed = docx_text(&document);
    assert_eq!(
        reconstructed, text,
        "repeated-space/tab fixture through the independent reader"
    );
}

#[test]
fn publish_docx_never_interprets_markdown() {
    let store = Store::open_memory().unwrap();
    scene(
        &store,
        "1.1.1",
        "",
        "# Not a heading\n\n**bold** and `code` and [link](url) stay literal.",
    );
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();
    let bytes = std::fs::read(out.join("manuscript.docx")).unwrap();
    let entries = zip_entries(&bytes);
    let document = String::from_utf8(
        entries
            .iter()
            .find(|(n, _)| n == "word/document.xml")
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();

    assert!(!document.contains("<w:hyperlink"), "no links from [..](..)");
    let text = docx_text(&document);
    assert!(text.contains("# Not a heading"));
    assert!(text.contains("**bold** and `code` and [link](url) stay literal."));
}

#[test]
fn publish_docx_refuses_nonempty_target_and_duplicate_positions_before_writes() {
    let store = Store::open_memory().unwrap();
    scene(&store, "1.1.1", "One", "Hello.");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();
    let before = dir_snapshot(&out);
    assert!(publish_docx(&store, &out).is_err(), "non-empty refused");
    assert_eq!(dir_snapshot(&out), before, "target untouched on refusal");

    scene(&store, "1.1.1", "Duplicate occupant", "Clash.");
    let fresh = tmp.path().join("clash");
    let err = publish_docx(&store, &fresh).unwrap_err();
    assert!(
        err.to_string().contains("duplicate scene position"),
        "{err}"
    );
    assert!(!fresh.exists(), "rejection must create nothing");
}

#[test]
fn publish_docx_never_contains_private_metadata() {
    let (store, _rich) = rich_store();
    store.capture_note(NOTE_BODY).unwrap();
    let rec = byron_core::repo::queue::ProposalRecord {
        id: byron_core::ProposalId::new(),
        kind: "marker_reanchor".into(),
        payload: serde_json::json!({"note": ANCHOR_NOTE}),
        status: byron_core::repo::queue::ProposalStatus::Pending,
        rank: 1.0,
        created_at: "2026-02-01T09:30:00Z".into(),
    };
    store.upsert_proposal_record(&rec).unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("docx");
    publish_docx(&store, &out).unwrap();
    let raw = std::fs::read(out.join("manuscript.docx")).unwrap();
    let raw_text = String::from_utf8_lossy(&raw).into_owned();
    for secret in [
        NOTE_BODY,
        ANCHOR_NOTE,
        PLAN_SECRET,
        MARKER_NOTE,
        CARD_PROMPT,
        "bunny notebook",
        "protagonist; secret identity",
    ] {
        assert!(
            !raw_text.contains(secret),
            "private string leaked: {secret}"
        );
    }
    let entries = zip_entries(&raw);
    for (name, data) in &entries {
        let text = String::from_utf8_lossy(data);
        for secret in [NOTE_BODY, ANCHOR_NOTE, PLAN_SECRET, MARKER_NOTE] {
            assert!(!text.contains(secret), "{name} leaked {secret}");
        }
    }
}

// ------------------------------------------------------------- shared ----

#[test]
fn publish_normalises_crlf_and_sanitises_lone_cr_documented_policy() {
    let store = Store::open_memory().unwrap();
    let text = "crlf line one\r\ncrlf line two\n\nlone\u{000D}cr\u{000B}vt";
    scene(&store, "1.1.1", "", text);
    let expected = text
        .replace("\r\n", "\n")
        .replace(['\r', '\u{000B}'], "\u{FFFD}");

    let tmp = tempfile::tempdir().unwrap();
    publish_html(&store, &tmp.path().join("h")).unwrap();
    publish_docx(&store, &tmp.path().join("d")).unwrap();

    let html = std::fs::read_to_string(tmp.path().join("h/manuscript.html")).unwrap();
    let paras = html_paragraphs(&html);
    assert_eq!(paras.join("\n\n"), expected, "HTML CRLF/lone-CR policy");
    assert!(html.contains("<br>"), "CRLF renders as a line break");

    let bytes = std::fs::read(tmp.path().join("d/manuscript.docx")).unwrap();
    let entries = zip_entries(&bytes);
    let document = String::from_utf8(
        entries
            .iter()
            .find(|(n, _)| n == "word/document.xml")
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();
    assert_eq!(docx_text(&document), expected, "DOCX CRLF/lone-CR policy");
}

#[test]
fn publish_artifacts_are_deterministic() {
    let store = Store::open_memory().unwrap();
    scene(&store, "1.1.1", "Títle 中文", "Zoë 🌊 body.\n\nTwo.");
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    publish_html(&store, &a).unwrap();
    publish_html(&store, &b).unwrap();
    publish_docx(&store, &tmp.path().join("c")).unwrap();
    publish_docx(&store, &tmp.path().join("d")).unwrap();
    assert_eq!(
        std::fs::read(a.join("manuscript.html")).unwrap(),
        std::fs::read(b.join("manuscript.html")).unwrap(),
        "HTML bytes deterministic"
    );
    assert_eq!(
        std::fs::read(tmp.path().join("c/manuscript.docx")).unwrap(),
        std::fs::read(tmp.path().join("d/manuscript.docx")).unwrap(),
        "DOCX bytes deterministic"
    );
}

#[test]
fn publish_empty_store_still_produces_valid_artifacts() {
    let store = Store::open_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    publish_html(&store, &tmp.path().join("h")).unwrap();
    publish_docx(&store, &tmp.path().join("d")).unwrap();
    let html = std::fs::read_to_string(tmp.path().join("h/manuscript.html")).unwrap();
    assert_well_formed_xml_tolerant(&html);
    let bytes = std::fs::read(tmp.path().join("d/manuscript.docx")).unwrap();
    let entries = zip_entries(&bytes);
    assert!(entries.iter().any(|(n, _)| n == "word/document.xml"));
}

// ------------------------------------------------- test-side readers ----

const NOTE_BODY: &str = "plot bunny: the lighthouse keeper lies 东京";
const ANCHOR_NOTE: &str = "re-anchor the omen marker after the rewrite";

/// Extract `<p>` contents (with `<br>` → `\n`) and unescape entities.
fn html_paragraphs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<p>") {
        let end = rest[i..]
            .find("</p>")
            .unwrap_or_else(|| panic!("unclosed <p> in {html}"));
        out.push(unescape(&rest[i + 3..i + end].replace("<br>", "\n")));
        rest = &rest[i + end + 4..];
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Extract DOCX body text: per-paragraph `w:t` runs joined, `<w:tab/>` →
/// `\t`, `<w:br/>` → `\n`, paragraphs joined with `\n\n` — the inverse of
/// the published structure.
fn docx_text(document: &str) -> String {
    let body = document
        .split_once("<w:body>")
        .expect("w:body")
        .1
        .split_once("</w:body>")
        .expect("/w:body")
        .0;
    let mut paras: Vec<String> = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("<w:p>") {
        let end = rest[i..]
            .find("</w:p>")
            .unwrap_or_else(|| panic!("unclosed w:p"));
        let p = &rest[i + 5..i + end];
        rest = &rest[i + end + 6..];
        if p.contains("<w:pStyle") {
            continue; // document/scene headings, not prose
        }
        let mut text = String::new();
        let mut pr = p;
        loop {
            let tab = pr.find("<w:tab/>");
            let br = pr.find("<w:br/>");
            let wt = pr
                .find("<w:t")
                .filter(|&i| !pr[i..].starts_with("<w:tab/>"));
            let nearest_break = [tab.map(|i| (i, '\t')), br.map(|i| (i, '\n'))]
                .into_iter()
                .flatten()
                .min_by_key(|(i, _)| *i);
            match (wt, nearest_break) {
                (Some(ti), Some((bi, ch))) if bi < ti => {
                    text.push(ch);
                    pr = &pr[bi + if ch == '\t' { 8 } else { 7 }..];
                }
                (Some(ti), _) => {
                    let after = &pr[ti..];
                    let gt = after.find('>').expect("w:t open tag close");
                    let close = after.find("</w:t>").expect("w:t close");
                    let inner = &after[gt + 1..close];
                    text.push_str(&unescape_xml(inner));
                    pr = &after[close + 6..];
                }
                (None, Some((bi, ch))) => {
                    text.push(ch);
                    pr = &pr[bi + if ch == '\t' { 8 } else { 7 }..];
                }
                (None, None) => break,
            }
        }
        paras.push(text);
    }
    paras.join("\n\n")
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Minimal OOXML ZIP reader: walk EOCD → central directory → local headers,
/// verify sizes and CRC-32 per entry. This is an independent check of the
/// produced archive, not the writer's own code path.
fn zip_entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let eocd_sig: &[u8] = &[0x50, 0x4b, 0x05, 0x06];
    let pos = bytes
        .windows(4)
        .rposition(|w| w == eocd_sig)
        .expect("EOCD signature");
    let total = u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]) as usize;
    let cd_size = u32::from_le_bytes(bytes[pos + 12..pos + 16].try_into().unwrap()) as usize;
    let cd_off = u32::from_le_bytes(bytes[pos + 16..pos + 20].try_into().unwrap()) as usize;
    assert!(
        cd_off + cd_size <= pos,
        "central directory must sit before the EOCD"
    );

    let mut cur = cd_off;
    let mut out = Vec::new();
    for _ in 0..total {
        assert_eq!(
            &bytes[cur..cur + 4],
            &[0x50, 0x4b, 0x01, 0x02],
            "central directory signature"
        );
        let crc = u32::from_le_bytes(bytes[cur + 16..cur + 20].try_into().unwrap());
        let csize = u32::from_le_bytes(bytes[cur + 20..cur + 24].try_into().unwrap()) as usize;
        let usize_ = u32::from_le_bytes(bytes[cur + 24..cur + 28].try_into().unwrap()) as usize;
        let nlen = u16::from_le_bytes(bytes[cur + 28..cur + 30].try_into().unwrap()) as usize;
        let elen = u16::from_le_bytes(bytes[cur + 30..cur + 32].try_into().unwrap()) as usize;
        let clen = u16::from_le_bytes(bytes[cur + 32..cur + 34].try_into().unwrap()) as usize;
        let lho = u32::from_le_bytes(bytes[cur + 42..cur + 46].try_into().unwrap()) as usize;
        let name = String::from_utf8(bytes[cur + 46..cur + 46 + nlen].to_vec()).unwrap();

        assert_eq!(
            &bytes[lho..lho + 4],
            &[0x50, 0x4b, 0x03, 0x04],
            "local header signature for {name}"
        );
        let method = u16::from_le_bytes(bytes[lho + 8..lho + 10].try_into().unwrap());
        assert_eq!(method, 0, "entries must be stored (method 0): {name}");
        let lnlen = u16::from_le_bytes(bytes[lho + 26..lho + 28].try_into().unwrap()) as usize;
        let lelen = u16::from_le_bytes(bytes[lho + 28..lho + 30].try_into().unwrap()) as usize;
        let start = lho + 30 + lnlen + lelen;
        let data = bytes[start..start + usize_].to_vec();
        assert_eq!(data.len(), csize, "compressed size mismatch for {name}");
        assert_eq!(crc32(&data), crc, "CRC-32 mismatch for {name}");
        out.push((name, data));
        cur += 46 + nlen + elen + clen;
    }
    assert_eq!(cur, cd_off + cd_size, "central directory fully consumed");
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// Tiny XML well-formedness gate for our own emitted documents: tags
/// balance, entities are the five predefined ones, attributes are quoted.
fn assert_well_formed_xml(xml: &str) {
    let mut stack: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        check_text_entities(&rest[..lt]);
        let gt = rest[lt..]
            .find('>')
            .unwrap_or_else(|| panic!("unclosed tag in {xml}"));
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let top = stack
                .pop()
                .unwrap_or_else(|| panic!("unbalanced </{name}> in {xml}"));
            let want = name.split_whitespace().next().unwrap_or_default();
            assert_eq!(top, want, "mismatched close </{name}> for <{top}>");
        } else if tag.starts_with('?') || tag.starts_with('!') {
            // declaration / doctype — no nesting contribution
        } else if tag.ends_with('/') {
            // self-closing
        } else {
            let name = tag.split_whitespace().next().unwrap_or_default();
            assert!(!name.is_empty(), "empty tag name in {xml}");
            assert!(
                tag.contains('"') || !tag.contains('='),
                "attribute quoting in <{tag}>"
            );
            stack.push(name.to_string());
        }
    }
    check_text_entities(rest);
    assert!(stack.is_empty(), "unclosed tags {stack:?} in {xml}");
}

/// HTML is XML-tolerant here: same structural check, but void elements
/// (`<meta>`, `<br>`) are allowed unclosed.
fn assert_well_formed_xml_tolerant(html: &str) {
    let mut stack: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        let gt = rest[lt..].find('>').expect("tag close");
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let top = stack.pop().expect("unbalanced");
            assert_eq!(top, name.split_whitespace().next().unwrap_or_default());
        } else if tag.starts_with('!') || tag.starts_with('?') {
        } else if tag.ends_with('/')
            || tag.split_whitespace().next().unwrap_or_default() == "meta"
            || tag.split_whitespace().next().unwrap_or_default() == "br"
        {
            // void / self-closing
        } else {
            stack.push(tag.split_whitespace().next().unwrap().to_string());
        }
    }
    assert!(stack.is_empty(), "unclosed tags {stack:?}");
}

fn check_text_entities(text: &str) {
    let mut t = text;
    while let Some(a) = t.find('&') {
        let after = &t[a + 1..];
        let semi = after
            .find(';')
            .unwrap_or_else(|| panic!("unclosed entity in {text:?}"));
        let ent = &after[..semi];
        assert!(
            matches!(ent, "amp" | "lt" | "gt" | "quot" | "apos"),
            "unknown entity &{ent}; in {text:?}"
        );
        t = &after[semi + 1..];
    }
}

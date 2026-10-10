//! Manuscript publication: lossless-safe HTML and DOCX (#14 publishing lane).
//!
//! Public contracts (recorded on issue #14 before implementation):
//!
//! - `publish_html(store, out)` / `publish_docx(store, out)` — `out` is a
//!   new or **empty** directory (existing non-empty → hard error, nothing
//!   written). Duplicate scene positions are refused BEFORE any write.
//!   Each call produces exactly one clearly named artifact —
//!   `manuscript.html` / `manuscript.docx` — written to a temp name inside
//!   `out` and renamed into place, so a failure leaves no partial artifact.
//! - Author scope (`store.scenes(&Scope::Author)`), stable ordering
//!   `(position, id)`; the per-scene heading is `{position} — {title}`
//!   (or just `{position}` when the title is empty) and the document title
//!   is the fixed string "Manuscript" (the `&Store` contract carries no
//!   project title).
//! - Scene text is emitted verbatim-structured, never markdown-interpreted:
//!   paragraphs are split on blank lines (`\n\n`), line breaks inside a
//!   paragraph are preserved (`<br>` / `<w:br/>`), tabs are preserved as
//!   explicit `<w:tab/>` run content in DOCX, and the HTML stylesheet
//!   declares `white-space: pre-wrap` on scene prose so rendered browsers
//!   keep repeated spaces, tabs, and leading/trailing whitespace.
//!   `#`, `*`, backticks etc. stay literal, escaped text. CRLF counts as a
//!   line break (normalised to LF in these reading-format artifacts;
//!   `publish_markdown` remains the byte-exact lane). C0 control
//!   characters (except tab and LF — a lone CR that is not part of a CRLF
//!   pair also falls in this bucket) and `U+FFFE`/`U+FFFF` are sanitised
//!   to U+FFFD because HTML/XML cannot represent them; all other Unicode
//!   is byte-preserved.
//! - No private metadata: notebook captures, proposals, marker/plan/fact
//!   notes are never emitted (regression-tested by scanning every output
//!   byte against seeded private lanes).
//! - The DOCX is a real OOXML ZIP (ECMA-376) built with the dependency-free
//!   stored-entry writer in [`crate::zip`]; tests parse the archive back
//!   entry-by-entry and verify CRC-32s.

use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::Path;

use byron_core::model::Scene;
use byron_core::{Scope, Store};

use crate::markdown::ensure_unique_positions;
use crate::zip::ZipWriter;

/// The single artifact written by [`publish_html`].
pub const HTML_ARTIFACT: &str = "manuscript.html";
/// The single artifact written by [`publish_docx`].
pub const DOCX_ARTIFACT: &str = "manuscript.docx";
const DOC_TITLE: &str = "Manuscript";

/// Publish the Author-scope manuscript as one self-contained HTML5 file.
pub fn publish_html(store: &Store, out: &Path) -> Result<()> {
    let html = render_html(store)?;
    write_artifact(out, HTML_ARTIFACT, html.as_bytes())
}

/// Publish the Author-scope manuscript as a real OOXML DOCX (valid ZIP of
/// `[Content_Types].xml`, relationships, docProps, `word/document.xml`,
/// styles). Stored entries keep the bytes deterministic.
pub fn publish_docx(store: &Store, out: &Path) -> Result<()> {
    let docx = render_docx(store)?;
    write_artifact(out, DOCX_ARTIFACT, &docx)
}

/// Author scenes in stable publication order, positions validated before
/// any write.
fn ordered_scenes(store: &Store) -> Result<Vec<Scene>> {
    let mut scenes = store.scenes(&Scope::Author)?;
    scenes.sort_by_key(|s| (s.position, s.id.0.clone()));
    ensure_unique_positions(&scenes)?;
    Ok(scenes)
}

/// Write one artifact atomically-ish: validate `out` (new or empty), create
/// it if needed, write the bytes to a temp name, then rename into place. A
/// failure anywhere leaves no partial artifact.
fn write_artifact(out: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    if out.exists() {
        if !out.is_dir() {
            anyhow::bail!("{} is not a directory", out.display());
        }
        let non_empty = fs::read_dir(out)
            .with_context(|| format!("reading {}", out.display()))?
            .next()
            .is_some();
        if non_empty {
            anyhow::bail!(
                "refusing to publish into non-empty directory {}",
                out.display()
            );
        }
    }
    fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let tmp = out.join(format!(".{name}.tmp-{}", std::process::id()));
    let target = out.join(name);
    let write = || -> Result<()> {
        let mut f =
            fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("syncing {}", tmp.display()))?;
        drop(f);
        fs::rename(&tmp, &target).with_context(|| format!("moving {}", target.display()))?;
        Ok(())
    };
    match write() {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- HTML ----

/// Self-contained stylesheet for the published manuscript. The essential
/// rule is `white-space: pre-wrap` on scene prose paragraphs: browsers
/// collapse space/tab runs and strip leading/trailing whitespace by
/// default, which would break the rendered-preservation contract even
/// though the raw bytes are present in the source.
const HTML_CSS: &str = "body{margin:2rem auto;max-width:38rem;padding:0 1rem;\
font:16px/1.6 Georgia,'Times New Roman',serif}\n\
h1,h2{line-height:1.25}\n\
section p{white-space:pre-wrap;overflow-wrap:break-word;margin:0 0 1em}";

fn render_html(store: &Store) -> Result<String> {
    let scenes = ordered_scenes(store)?;
    let mut html = String::new();
    html.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>");
    html.push_str(&escape_html(DOC_TITLE));
    html.push_str("</title>\n<style>\n");
    html.push_str(HTML_CSS);
    html.push_str("\n</style>\n</head>\n<body>\n<main>\n<h1>");
    html.push_str(&escape_html(DOC_TITLE));
    html.push_str("</h1>\n");
    for s in &scenes {
        html.push_str("<section id=\"scene-");
        html.push_str(&scene_anchor(s));
        html.push_str("\">\n<h2>");
        html.push_str(&escape_html(&scene_heading(s)));
        html.push_str("</h2>\n");
        for para in text_paragraphs(&s.text) {
            html.push_str("<p>");
            for (i, line) in para.iter().enumerate() {
                if i > 0 {
                    html.push_str("<br>");
                }
                html.push_str(&escape_html(line));
            }
            html.push_str("</p>\n");
        }
        html.push_str("</section>\n");
    }
    html.push_str("</main>\n</body>\n</html>\n");
    Ok(html)
}

/// Stable in-document anchor from the scene position: `1-2-3`.
fn scene_anchor(s: &Scene) -> String {
    format!(
        "{}-{}-{}",
        s.position.book, s.position.chapter, s.position.scene
    )
}

fn scene_heading(s: &Scene) -> String {
    if s.title.is_empty() {
        s.position.to_string()
    } else {
        format!("{} — {}", s.position, s.title)
    }
}

// ---------------------------------------------------------------- DOCX ----

fn render_docx(store: &Store) -> Result<Vec<u8>> {
    let scenes = ordered_scenes(store)?;

    let mut body = String::new();
    body.push_str(&docx_heading(DOC_TITLE, "Heading1"));
    for s in &scenes {
        body.push_str(&docx_heading(&scene_heading(s), "Heading2"));
        for para in text_paragraphs(&s.text) {
            body.push_str("<w:p>");
            for (i, line) in para.iter().enumerate() {
                if i > 0 {
                    body.push_str("<w:r><w:br/></w:r>");
                }
                body.push_str(&docx_line_runs(line));
            }
            body.push_str("</w:p>");
        }
    }

    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
         <w:body>{body}<w:sectPr/></w:body></w:document>"
    );

    let mut zip = ZipWriter::new();
    zip.add("[Content_Types].xml", CONTENT_TYPES.as_bytes())?;
    zip.add("_rels/.rels", PACKAGE_RELS.as_bytes())?;
    zip.add("docProps/core.xml", core_props_xml().as_bytes())?;
    zip.add("docProps/app.xml", APP_PROPS.as_bytes())?;
    zip.add("word/document.xml", document.as_bytes())?;
    zip.add("word/_rels/document.xml.rels", DOC_RELS.as_bytes())?;
    zip.add("word/styles.xml", STYLES.as_bytes())?;
    Ok(zip.finish())
}

fn docx_heading(text: &str, style: &str) -> String {
    format!(
        "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>\
         <w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
        escape_xml(text)
    )
}

/// One line of prose as a single run: explicit `<w:tab/>` elements for
/// reliable Word/LibreOffice tab semantics (a literal tab inside `w:t` is
/// not), with the tab-separated segments as space-preserving `w:t` runs.
fn docx_line_runs(line: &str) -> String {
    let mut run = String::from("<w:r>");
    for (i, seg) in line.split('\t').enumerate() {
        if i > 0 {
            run.push_str("<w:tab/>");
        }
        if !seg.is_empty() {
            run.push_str(&format!(
                "<w:t xml:space=\"preserve\">{}</w:t>",
                escape_xml(seg)
            ));
        }
    }
    run.push_str("</w:r>");
    run
}

// ----------------------------------------------------------- structure ----

/// Split scene text into paragraphs of lines, losslessly: paragraphs are
/// `\n\n`-separated (after CRLF normalisation), lines within a paragraph
/// are `\n`-separated, and empty paragraphs (leading/trailing/repeated
/// blank lines) are preserved. Joining paragraphs with `\n\n` and lines
/// with `\n` reconstructs the text exactly.
fn text_paragraphs(text: &str) -> Vec<Vec<String>> {
    let normalized = sanitize(text.replace("\r\n", "\n"));
    normalized
        .split("\n\n")
        .map(|para| para.split('\n').map(str::to_string).collect())
        .collect()
}

/// Replace characters that XML/HTML cannot represent with U+FFFD: C0
/// controls other than tab and LF — a lone CR (one that is not part of a
/// CRLF pair, which is normalised to a line break first) is included
/// here — and the noncharacters U+FFFE/U+FFFF. Everything else is
/// preserved byte-for-byte.
fn sanitize(text: String) -> String {
    if text.chars().all(|c| c >= ' ' || c == '\t' || c == '\n')
        && !text.contains('\u{FFFE}')
        && !text.contains('\u{FFFF}')
    {
        return text;
    }
    text.chars()
        .map(|c| {
            if (c < ' ' && c != '\t' && c != '\n') || c == '\u{FFFE}' || c == '\u{FFFF}' {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

// --------------------------------------------------- OOXML templates ----

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
</Types>";

const PACKAGE_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>";

const DOC_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
</Relationships>";

const APP_PROPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
<Application>Byron</Application>\
</Properties>";

const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/><w:rPr><w:sz w:val=\"24\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"32\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"1\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"28\"/></w:rPr></w:style>\
</w:styles>";

/// Core properties carry only the fixed document title — no author
/// metadata, no store content (privacy regression tests scan these bytes).
fn core_props_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <cp:coreProperties \
         xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
         <dc:title>{}</dc:title>\
         <dc:creator>Byron</dc:creator>\
         </cp:coreProperties>",
        escape_xml(DOC_TITLE)
    )
}

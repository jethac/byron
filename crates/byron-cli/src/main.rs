//! byron CLI — the M0 deliverable (TDD Appendix A): project init, Markdown
//! import, canon add/sync, facts-at, scoped kit export/diff, leaktest,
//! the deterministic continuity check over `byron_core::checker`, and
//! manuscript publication (`publish md|html|docx`).
//!
//! Exit codes: 0 ok (or no findings), 1 runtime error or findings found,
//! 2 usage (clap). `kit diff` follows diff(1): 0 identical, 1 differences.

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

use byron_core::model::{Confidence, Fact, FactObject, Provenance};
use byron_core::scope::kind_from_str;
use byron_core::{EntityId, Position, Scope, Store};

#[derive(Parser)]
#[command(name = "byron", about = "Byron canon CLI (M0)", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a project folder: byron.json + canon.db
    Init {
        /// Project directory to create (must be empty)
        dir: PathBuf,
        /// Series title
        #[arg(long)]
        title: String,
        /// Project kind: original | reference | fix_it
        #[arg(long, default_value = "original")]
        kind: String,
    },
    /// Import a manuscript
    Import {
        /// Import format; only `md` today
        format: String,
        /// Manuscript directory (sorted .md files become chapters)
        manuscript: PathBuf,
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Write canon directly, or sync an interchange folder into the store
    Canon {
        #[command(subcommand)]
        cmd: CanonCmd,
    },
    /// Facts true at a story position for an entity (Author scope)
    FactsAt {
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Entity by id, canonical name, or alias
        #[arg(long)]
        entity: String,
        /// Story position, e.g. 31.2
        #[arg(long)]
        at: String,
    },
    /// Scoped kit export and structural diff
    Kit {
        #[command(subcommand)]
        cmd: KitCmd,
    },
    /// Continuity check (deterministic; byron_core::checker)
    Check {
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Chapter range from..until (e.g. 3..7 or 1.3.1..1.7.9);
        /// default: the whole store
        #[arg(long)]
        range: Option<String>,
    },
    /// Export-kit privacy self-test over the project's own data
    Leaktest {
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// List the actions Byron offers (the same list the palette and the
    /// MCP server use)
    Actions {
        /// Print the list as JSON, with each action's argument schema
        #[arg(long)]
        json: bool,
    },
    /// Run one action and print its result as JSON
    Do {
        /// Action name, from `byron actions`
        action: String,
        #[command(flatten)]
        session: SessionArgs,
        /// Arguments as a JSON object, e.g. '{"through_chapter": 4}'
        #[arg(long, default_value = "{}")]
        args: String,
        /// Report what the action would change and change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Serve the actions to an agent over the Model Context Protocol
    /// (JSON-RPC on stdin and stdout)
    Mcp {
        #[command(flatten)]
        session: SessionArgs,
    },
    /// Publish the Author manuscript: md | html | docx
    Publish {
        /// Publication format: md (front-matter scene files) | html | docx
        format: String,
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Output directory (must not exist or be empty)
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum CanonCmd {
    /// Add a canon row: entity | alias | fact
    Add(Box<AddArgs>),
    /// Import an interchange folder into the project store
    Sync {
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Interchange folder (default: <project>/series.byron)
        #[arg(long)]
        canon: Option<PathBuf>,
    },
}

#[derive(Args)]
struct AddArgs {
    /// What to add: entity, alias, or fact
    what: String,
    /// Project directory
    #[arg(long, default_value = ".")]
    project: PathBuf,
    /// Entity: canonical name; Alias: alias name; Fact: unused
    #[arg(long)]
    name: Option<String>,
    /// Entity kind: character|place|object|faction|concept|rule
    #[arg(long)]
    kind: Option<String>,
    /// Alias: owner entity (id, canonical name, or alias)
    #[arg(long)]
    entity: Option<String>,
    /// Alias: reader learns the name here
    #[arg(long)]
    known_from: Option<String>,
    /// Alias: register ("formal", "pet name", ...)
    #[arg(long)]
    register: Option<String>,
    /// Fact: subject entity
    #[arg(long)]
    subject: Option<String>,
    /// Fact: predicate
    #[arg(long)]
    predicate: Option<String>,
    /// Fact: object entity (mutually exclusive with --object-literal)
    #[arg(long)]
    object_entity: Option<String>,
    /// Fact: object literal (mutually exclusive with --object-entity)
    #[arg(long)]
    object_literal: Option<String>,
    /// Fact: true from position
    #[arg(long)]
    true_from: Option<String>,
    /// Fact: true until position (optional)
    #[arg(long)]
    true_until: Option<String>,
    /// Fact: revealed at position
    #[arg(long)]
    revealed_at: Option<String>,
    /// Fact: note (Author scope only)
    #[arg(long)]
    note: Option<String>,
    /// Fact: asserted|proposed|disputed
    #[arg(long, default_value = "asserted")]
    confidence: String,
}

#[derive(Subcommand)]
enum KitCmd {
    /// Export a scoped kit (reader|translator|author)
    Export {
        /// Project directory
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// reader, translator, or author
        #[arg(long, default_value = "reader")]
        scope: String,
        /// Upper bound for reader/translator scopes, e.g. 40
        #[arg(long)]
        upto: Option<String>,
        /// Output folder (must not exist or be empty)
        #[arg(long)]
        out: PathBuf,
    },
    /// Structural diff of two interchange folders, by id
    Diff {
        /// Base kit
        a: PathBuf,
        /// Compared kit
        b: PathBuf,
    },
}

/// Which project, and how much of it the caller may see.
#[derive(Args)]
struct SessionArgs {
    /// Project directory
    #[arg(long, default_value = ".")]
    project: PathBuf,
    /// author (everything, may change the project), reader or translator
    /// (read-only, bounded by --through-chapter or --upto)
    #[arg(long, default_value = "author")]
    scope: String,
    /// For reader and translator: the last chapter the session may see
    #[arg(long)]
    through_chapter: Option<u32>,
    /// For reader and translator: an exact bound, b.c.s[.p]
    #[arg(long)]
    upto: Option<String>,
}

fn open_session(args: &SessionArgs) -> Result<byron_app::actions::AgentSession> {
    let bound = || -> Result<Position> {
        match (args.through_chapter, &args.upto) {
            (Some(0), _) => anyhow::bail!("chapter numbers start at 1"),
            (Some(chapter), None) => Ok(Position::end_of_chapter(1, chapter)),
            (None, Some(text)) => Position::parse(text).map_err(|e| anyhow::anyhow!("--upto: {e}")),
            (Some(_), Some(_)) => anyhow::bail!("give --through-chapter or --upto, not both"),
            (None, None) => anyhow::bail!(
                "a {} session needs a bound: add --through-chapter N (the last chapter it may see)",
                args.scope
            ),
        }
    };
    let scope = match args.scope.as_str() {
        "author" => {
            if args.through_chapter.is_some() || args.upto.is_some() {
                anyhow::bail!("an author session has no bound; use --scope reader or --scope translator with it");
            }
            Scope::Author
        }
        "reader" => Scope::Reader { upto: bound()? },
        "translator" => Scope::Translator {
            upto: bound()?,
            redact: Default::default(),
        },
        other => anyhow::bail!("unknown scope {other:?} (author | reader | translator)"),
    };
    byron_app::actions::AgentSession::open(&args.project, scope).map_err(|e| anyhow::anyhow!("{e}"))
}

/// Run a registry action for one of the older command names, as the author.
/// A refusal becomes this command's error, with the next step attached.
fn registry_action(
    name: &str,
    project: Option<&std::path::Path>,
    args: serde_json::Value,
) -> Result<serde_json::Value> {
    use byron_app::actions;
    let result = match project {
        None => actions::call_without_project(name, &args),
        Some(project) => {
            let session = actions::AgentSession::open(project, Scope::Author)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            actions::call(&session, name, &args)
        }
    };
    result.map_err(|e| anyhow::anyhow!("{e}"))
}

fn main() {
    let cli = Cli::parse();
    let code = match run(cli.cmd) {
        Ok(Exit::Ok) => 0,
        Ok(Exit::Code(n)) => n,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
}

enum Exit {
    Ok,
    Code(i32),
}

fn run(cmd: Cmd) -> Result<Exit> {
    match cmd {
        // `init`, `import` and `publish` are older names for registry
        // actions; they run the same code as `byron do` and the MCP tools.
        Cmd::Init { dir, title, kind } => {
            let created = registry_action(
                "project_create",
                None,
                serde_json::json!({"path": dir.to_string_lossy(), "title": title, "kind": kind}),
            )?;
            println!(
                "{} project {:?} ({}) at {}",
                if created["changed"] == true {
                    "created"
                } else {
                    "already have"
                },
                created["title"].as_str().unwrap_or_default(),
                created["kind"].as_str().unwrap_or_default(),
                dir.display()
            );
            Ok(Exit::Ok)
        }
        Cmd::Import {
            format,
            manuscript,
            project,
        } => {
            if format != "md" {
                bail!("unsupported import format {format:?} (only `md` today)");
            }
            let imported = registry_action(
                "manuscript_import",
                Some(&project),
                serde_json::json!({"path": manuscript.to_string_lossy()}),
            )?;
            if imported["changed"] == true {
                println!(
                    "imported {} scenes from {}",
                    imported["imported"]["scenes"],
                    manuscript.display()
                );
            } else {
                println!(
                    "{} is already imported; nothing was added",
                    manuscript.display()
                );
            }
            Ok(Exit::Ok)
        }
        Cmd::Canon { cmd } => run_canon(cmd),
        Cmd::FactsAt {
            project,
            entity,
            at,
        } => {
            let p = byron_formats::open_project(&project)?;
            let eid = resolve_entity(&p.store, &entity)?;
            let pos = Position::parse(&at).with_context(|| format!("bad --at {at:?}"))?;
            for f in p.store.facts_true_at(&Scope::Author, &eid, &pos)? {
                println!("{}", serde_json::to_string(&f)?);
            }
            Ok(Exit::Ok)
        }
        Cmd::Kit { cmd } => run_kit(cmd),
        Cmd::Actions { json } => {
            let actions = byron_app::actions::registry();
            if json {
                let list: Vec<serde_json::Value> = actions
                    .iter()
                    .map(|a| {
                        serde_json::json!({
                            "name": a.name,
                            "title": a.title,
                            "journey": a.journey,
                            "description": a.description,
                            "writes": a.writes,
                            "arguments": byron_app::actions::input_schema(a),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                for a in actions {
                    println!(
                        "{:<20} {} [{}]{}",
                        a.name,
                        a.title,
                        a.journey,
                        if a.writes {
                            " (changes the project)"
                        } else {
                            ""
                        }
                    );
                    for p in a.params {
                        println!(
                            "    {}{}: {}",
                            p.name,
                            if p.required { " (required)" } else { "" },
                            p.help
                        );
                    }
                }
            }
            Ok(Exit::Ok)
        }
        Cmd::Do {
            action,
            session,
            args,
            dry_run,
        } => {
            let mut arguments: serde_json::Value = serde_json::from_str(&args)
                .map_err(|e| anyhow::anyhow!("--args is not JSON: {e}"))?;
            if dry_run {
                match arguments.as_object_mut() {
                    Some(map) => {
                        map.insert("dry_run".to_string(), serde_json::Value::Bool(true));
                    }
                    None => anyhow::bail!("--args must be a JSON object"),
                }
            }
            // An action that starts a project runs before one exists.
            let result = if byron_app::actions::needs_no_project(&action) {
                byron_app::actions::call_without_project(&action, &arguments)
            } else {
                let session = open_session(&session)?;
                byron_app::actions::call(&session, &action, &arguments)
            };
            match result {
                Ok(value) => {
                    println!("{}", serde_json::to_string_pretty(&value)?);
                    Ok(Exit::Ok)
                }
                Err(error) => {
                    // The same shape an agent gets, on stdout, so a script
                    // can read the reason and the next step.
                    println!(
                        "{}",
                        serde_json::to_string_pretty(
                            &serde_json::json!({"error": error.message, "next": error.next})
                        )?
                    );
                    Ok(Exit::Code(2))
                }
            }
        }
        Cmd::Mcp { session } => {
            let session = open_session(&session)?;
            let stdin = std::io::stdin();
            byron_app::mcp::serve(&session, stdin.lock(), std::io::stdout().lock())?;
            Ok(Exit::Ok)
        }
        Cmd::Check { project, range } => {
            let p = byron_formats::open_project(&project)?;
            let findings = match range.as_deref() {
                None => byron_core::checker::check(&p.store, &Scope::Author)?,
                Some(r) => {
                    let (a, b) = r.split_once("..").ok_or_else(|| {
                        anyhow::anyhow!("--range must be `from..until`, e.g. 3..7 (got {r:?})")
                    })?;
                    let from = parse_range_side(a.trim(), true)
                        .with_context(|| format!("bad --range start {a:?}"))?;
                    let until = parse_range_side(b.trim(), false)
                        .with_context(|| format!("bad --range end {b:?}"))?;
                    byron_core::checker::check_range(&p.store, &Scope::Author, &from, &until)?
                }
            };
            if findings.is_empty() {
                println!("check: no findings");
                return Ok(Exit::Ok);
            }
            for f in &findings {
                println!("{}", serde_json::to_string(f)?);
            }
            println!(
                "check: {} finding{}",
                findings.len(),
                if findings.len() == 1 { "" } else { "s" }
            );
            Ok(Exit::Code(1))
        }
        Cmd::Leaktest { project } => {
            let p = byron_formats::open_project(&project)?;
            let max = p
                .store
                .max_position_sort()?
                .map(|k| parse_sort_key(&k))
                .transpose()?;
            let scopes: Vec<Scope> = match max {
                None => Vec::new(),
                Some((book, chapter)) => vec![
                    Scope::Reader {
                        upto: Position::end_of_chapter(book, chapter),
                    },
                    Scope::Translator {
                        upto: Position::end_of_chapter(book, chapter),
                        redact: Default::default(),
                    },
                ],
            };
            if scopes.is_empty() {
                println!("leaktest PASS (project has no prose to leak)");
                return Ok(Exit::Ok);
            }
            let work = std::env::temp_dir().join(format!("byron-leaktest-{}", std::process::id()));
            let report = byron_formats::run_leaktest(&p.store, &scopes, &work)?;
            for c in &report.results {
                println!(
                    "{} {} — {}",
                    if c.passed { "PASS" } else { "FAIL" },
                    c.name,
                    c.detail.replace('\n', "; ")
                );
            }
            if report.is_clean() {
                println!("leaktest PASS ({} checks)", report.results.len());
                let _ = std::fs::remove_dir_all(&work);
                Ok(Exit::Ok)
            } else {
                println!("leaktest FAIL — kits left under {}", work.display());
                Ok(Exit::Code(1))
            }
        }
        Cmd::Publish {
            format,
            project,
            out,
        } => {
            let published = registry_action(
                "publish",
                Some(&project),
                serde_json::json!({"format": format, "out": out.to_string_lossy()}),
            )?;
            if published["changed"] == true {
                println!("published {format} to {}", out.display());
            } else {
                println!("{} already holds this {format} publication", out.display());
            }
            Ok(Exit::Ok)
        }
    }
}

fn run_canon(cmd: CanonCmd) -> Result<Exit> {
    match cmd {
        CanonCmd::Sync { project, canon } => {
            let p = byron_formats::open_project(&project)?;
            let canon = match canon {
                Some(c) => c,
                None => {
                    let d = project.join("series.byron");
                    if d.exists() {
                        d
                    } else {
                        bail!("no --canon given and {} does not exist", d.display());
                    }
                }
            };
            let r = byron_formats::import_series(&p.store, &canon)
                .with_context(|| format!("syncing from {}", canon.display()))?;
            println!(
                "synced from {}: {} entities, {} aliases, {} facts, {} threads, {} markers, {} scenes, {} plan nodes, {} phases, {} notebook, {} proposals",
                canon.display(),
                r.entities, r.aliases, r.facts, r.threads, r.markers, r.scenes, r.nodes, r.phases,
                r.notebook, r.proposals
            );
            Ok(Exit::Ok)
        }
        CanonCmd::Add(a) => run_canon_add(*a).map(|_| Exit::Ok),
    }
}

fn run_canon_add(
    AddArgs {
        what,
        project,
        name,
        kind,
        entity,
        known_from,
        register,
        subject,
        predicate,
        object_entity,
        object_literal,
        true_from,
        true_until,
        revealed_at,
        note,
        confidence,
    }: AddArgs,
) -> Result<()> {
    let p = byron_formats::open_project(&project)?;
    match what.as_str() {
        "entity" => {
            let name = name
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--name is required"))?;
            let kind = kind
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--kind is required"))?;
            let k = kind_from_str(&kind)
                .ok_or_else(|| anyhow::anyhow!("unknown entity kind {kind:?}"))?;
            let e = byron_core::model::Entity {
                id: EntityId::new(),
                kind: k,
                canonical: name.clone(),
                notes: String::new(),
            };
            p.store.upsert_entity(&e)?;
            println!("entity {} added as {name:?}", e.id);
        }
        "alias" => {
            let name = name
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--name is required"))?;
            let entity = entity
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--entity is required"))?;
            let kf = known_from
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--known-from is required"))?;
            let eid = resolve_entity(&p.store, &entity)?;
            let a = byron_core::model::Alias {
                id: byron_core::AliasId::new(),
                entity: eid,
                name: name.clone(),
                known_from: Position::parse(&kf)
                    .with_context(|| format!("bad --known-from {kf:?}"))?,
                known_until: None,
                register: register.clone(),
            };
            p.store.upsert_alias(&a)?;
            println!("alias {} added: {name:?} for {}", a.id, a.entity);
        }
        "fact" => {
            let subject = subject
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--subject is required"))?;
            let predicate = predicate
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--predicate is required"))?;
            let tf = true_from
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--true-from is required"))?;
            let ra = revealed_at
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--revealed-at is required"))?;
            let object = match (object_entity.clone(), object_literal.clone()) {
                (Some(e), None) => FactObject::Entity(resolve_entity(&p.store, &e)?),
                (None, Some(l)) => FactObject::Literal(l),
                (Some(_), Some(_)) => {
                    bail!("--object-entity and --object-literal are mutually exclusive")
                }
                (None, None) => {
                    bail!("one of --object-entity or --object-literal is required")
                }
            };
            let conf = match confidence.as_str() {
                "asserted" => Confidence::Asserted,
                "proposed" => Confidence::Proposed,
                "disputed" => Confidence::Disputed,
                other => bail!("unknown confidence {other:?} (asserted|proposed|disputed)"),
            };
            let f = Fact {
                id: byron_core::FactId::new(),
                subject: resolve_entity(&p.store, &subject)?,
                predicate: predicate.clone(),
                object,
                true_from: Position::parse(&tf)
                    .with_context(|| format!("bad --true-from {tf:?}"))?,
                true_until: true_until
                    .as_deref()
                    .map(Position::parse)
                    .transpose()
                    .with_context(|| format!("bad --true-until {true_until:?}"))?,
                revealed_at: Position::parse(&ra)
                    .with_context(|| format!("bad --revealed-at {ra:?}"))?,
                known_by: Vec::new(),
                provenance: Provenance::Author,
                confidence: conf,
                note: note.clone().unwrap_or_default(),
                when: None,
            };
            p.store.insert_fact(&f)?;
            println!("fact {} added: {} {} …", f.id, f.subject, f.predicate);
        }
        other => bail!("unknown canon row type {other:?} (entity|alias|fact)"),
    }
    Ok(())
}

/// `byron kit export` and `byron kit diff`: older names for the registry
/// actions kit_export, archive_export and kit_diff.
fn run_kit(cmd: KitCmd) -> Result<Exit> {
    match cmd {
        KitCmd::Export {
            project,
            scope,
            upto,
            out,
        } => {
            let out_text = out.to_string_lossy();
            let (action, args, label) = match scope.as_str() {
                "author" => (
                    "archive_export",
                    serde_json::json!({"out": out_text}),
                    "author".to_string(),
                ),
                "reader" | "translator" => {
                    let bound = parse_upto(upto.as_deref())?;
                    (
                        "kit_export",
                        serde_json::json!({"scope": scope, "upto": bound.to_string(), "out": out_text}),
                        format!("{scope}@{bound}"),
                    )
                }
                other => bail!("unknown scope {other:?} (reader|translator|author)"),
            };
            let exported = registry_action(action, Some(&project), args)?;
            if exported["changed"] == true {
                println!("exported {scope} kit to {} ({label})", out.display());
            } else {
                println!("{} already holds this {scope} export", out.display());
            }
            Ok(Exit::Ok)
        }
        KitCmd::Diff { a, b } => {
            let diff = byron_app::actions::call_folders(
                "kit_diff",
                &serde_json::json!({
                    "old": a.to_string_lossy(), "new": b.to_string_lossy(),
                }),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            let changes = diff["changes"].as_array().cloned().unwrap_or_default();
            for c in &changes {
                println!(
                    "{} {}\t{}",
                    c["change"].as_str().unwrap_or("?"),
                    c["table"].as_str().unwrap_or("?"),
                    c["id"].as_str().unwrap_or("?")
                );
            }
            Ok(if changes.is_empty() {
                Exit::Ok
            } else {
                Exit::Code(1)
            })
        }
    }
}

fn parse_upto(upto: Option<&str>) -> Result<Position> {
    let s =
        upto.ok_or_else(|| anyhow::anyhow!("--upto is required for reader/translator scopes"))?;
    Position::parse(s).with_context(|| format!("bad --upto {s:?}"))
}

/// Resolve an entity by ULID id, canonical name, or alias (Author scope).
fn resolve_entity(store: &Store, name: &str) -> Result<EntityId> {
    let by_id = EntityId::from_string(name.to_string());
    if let Ok(Some(e)) = store.entity(&by_id, &Scope::Author) {
        return Ok(e.id);
    }
    for e in store.entities(&Scope::Author, None)? {
        if e.canonical == name {
            return Ok(e.id);
        }
    }
    for (eid, alias) in store.names_known_at(&Scope::Author)? {
        if alias == name {
            return Ok(eid);
        }
    }
    bail!("no entity matches {name:?} (id, canonical name, or alias)")
}

/// A range side is either a chapter number (`3` — the whole chapter) or a
/// full position (`1.3.2`). Bare chapter numbers expand to chapter bounds.
fn parse_range_side(s: &str, is_start: bool) -> Result<Position> {
    if !s.contains('.') {
        let c: u32 = s.parse().with_context(|| format!("chapter number {s:?}"))?;
        return if is_start {
            Ok(Position::new(1, c, 1))
        } else {
            Ok(Position::end_of_chapter(1, c))
        };
    }
    Position::parse(s).map_err(Into::into)
}

/// Reverse a zero-padded `book.chapter.scene[.para]` sort key into the
/// (book, chapter) it belongs to, for scope bounds.
fn parse_sort_key(key: &str) -> Result<(u16, u32)> {
    let mut parts = key.split('.');
    let book: u16 = parts
        .next()
        .unwrap_or_default()
        .parse()
        .context("bad sort key")?;
    let chapter: u32 = parts
        .next()
        .unwrap_or_default()
        .parse()
        .context("bad sort key")?;
    Ok((book, chapter))
}

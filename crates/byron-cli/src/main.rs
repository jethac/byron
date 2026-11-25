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

use byron_core::{Position, Scope};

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
    // The machine's model settings, read only if an assistance action asks.
    byron_app::actions::AgentSession::open(&args.project, scope)
        .map(|session| session.with_provider_loader(byron_app::settings::machine_provider))
        .map_err(|e| anyhow::anyhow!("{e}"))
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
            let found = registry_action(
                "canon_true_at",
                Some(&project),
                serde_json::json!({"entity": entity, "at": at}),
            )?;
            for fact in found["facts"].as_array().into_iter().flatten() {
                println!("{fact}");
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
            let args = match range.as_deref() {
                None => serde_json::json!({}),
                Some(r) => {
                    let (from, until) = r.split_once("..").ok_or_else(|| {
                        anyhow::anyhow!("--range must be `from..until`, e.g. 3..7 (got {r:?})")
                    })?;
                    serde_json::json!({"from": from.trim(), "until": until.trim()})
                }
            };
            let checked = registry_action("continuity_check", Some(&project), args)?;
            let findings = checked["findings"].as_array().cloned().unwrap_or_default();
            if findings.is_empty() {
                println!("check: no findings");
                return Ok(Exit::Ok);
            }
            for finding in &findings {
                println!("{finding}");
            }
            println!(
                "check: {} finding{}",
                findings.len(),
                if findings.len() == 1 { "" } else { "s" }
            );
            Ok(Exit::Code(1))
        }
        Cmd::Leaktest { project } => {
            let report = registry_action("kit_leak_test", Some(&project), serde_json::json!({}))?;
            let checks = report["checks"].as_array().cloned().unwrap_or_default();
            if checks.is_empty() {
                println!("leaktest PASS (project has no prose to leak)");
                return Ok(Exit::Ok);
            }
            for check in &checks {
                println!(
                    "{} {} — {}",
                    if check["passed"] == true {
                        "PASS"
                    } else {
                        "FAIL"
                    },
                    check["name"].as_str().unwrap_or_default(),
                    check["detail"]
                        .as_str()
                        .unwrap_or_default()
                        .replace('\n', "; ")
                );
            }
            if report["passed"] == true {
                println!("leaktest PASS ({} checks)", checks.len());
                Ok(Exit::Ok)
            } else {
                println!(
                    "leaktest FAIL — kits left under {}",
                    report["kits_kept_at"].as_str().unwrap_or_default()
                );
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

/// `byron canon sync` and `byron canon add`: older names for the registry
/// actions archive_import, canon_record_entity, canon_record_alias and
/// canon_record_fact.
fn run_canon(cmd: CanonCmd) -> Result<Exit> {
    match cmd {
        CanonCmd::Sync { project, canon } => {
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
            let synced = registry_action(
                "archive_import",
                Some(&project),
                serde_json::json!({"path": canon.to_string_lossy()}),
            )?;
            let r = &synced["imported"];
            println!(
                "synced from {}: {} entities, {} aliases, {} facts, {} threads, {} markers, {} scenes, {} plan nodes, {} phases, {} notebook, {} proposals",
                canon.display(),
                r["entities"], r["aliases"], r["facts"], r["threads"], r["markers"], r["scenes"],
                r["plan_nodes"], r["phases"], r["notebook"], r["proposals"]
            );
            Ok(Exit::Ok)
        }
        CanonCmd::Add(a) => run_canon_add(*a).map(|_| Exit::Ok),
    }
}

fn run_canon_add(a: AddArgs) -> Result<()> {
    let required = |value: &Option<String>, flag: &str| {
        value
            .clone()
            .ok_or_else(|| anyhow::anyhow!("--{flag} is required"))
    };
    // Only the options that were given go to the action.
    let mut args = serde_json::Map::new();
    let mut set = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            args.insert(name.to_string(), serde_json::Value::String(value));
        }
    };
    match a.what.as_str() {
        "entity" => {
            let name = required(&a.name, "name")?;
            set("name", Some(name.clone()));
            set("kind", Some(required(&a.kind, "kind")?));
            let added = registry_action("canon_record_entity", Some(&a.project), args.into())?;
            println!(
                "entity {} {} as {name:?}",
                added["id"].as_str().unwrap_or_default(),
                if added["changed"] == true {
                    "added"
                } else {
                    "already there"
                }
            );
        }
        "alias" => {
            let name = required(&a.name, "name")?;
            set("name", Some(name.clone()));
            set("entity", Some(required(&a.entity, "entity")?));
            set("known_from", Some(required(&a.known_from, "known-from")?));
            set("register", a.register.clone());
            let added = registry_action("canon_record_alias", Some(&a.project), args.into())?;
            println!(
                "alias {}: {name:?} for {}",
                if added["changed"] == true {
                    "added"
                } else {
                    "already there"
                },
                added["entity"].as_str().unwrap_or_default()
            );
        }
        "fact" => {
            set("subject", Some(required(&a.subject, "subject")?));
            set("predicate", Some(required(&a.predicate, "predicate")?));
            set("true_from", Some(required(&a.true_from, "true-from")?));
            set(
                "revealed_at",
                Some(required(&a.revealed_at, "revealed-at")?),
            );
            match (&a.object_entity, &a.object_literal) {
                (Some(_), Some(_)) => {
                    bail!("--object-entity and --object-literal are mutually exclusive")
                }
                (None, None) => bail!("one of --object-entity or --object-literal is required"),
                _ => {}
            }
            set("object_entity", a.object_entity.clone());
            set("object", a.object_literal.clone());
            set("true_until", a.true_until.clone());
            set("note", a.note.clone());
            set("confidence", Some(a.confidence.clone()));
            let added = registry_action("canon_record_fact", Some(&a.project), args.into())?;
            println!(
                "fact {} {}: {} {} …",
                added["fact"]["id"].as_str().unwrap_or_default(),
                if added["changed"] == true {
                    "added"
                } else {
                    "already there"
                },
                added["fact"]["subject"].as_str().unwrap_or_default(),
                added["fact"]["predicate"].as_str().unwrap_or_default()
            );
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

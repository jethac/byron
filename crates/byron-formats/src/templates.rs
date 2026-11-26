//! Built-in story-method plan tree templates (B-08, #81).
//!
//! Optional, never enforced: each template seeds a hierarchical [`PlanNode`]
//! tree with empty `summary` strings, contiguous positive-length spans, and
//! `NodeStatus::Planned`. Applying the same template with the same options is
//! idempotent.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use byron_core::chunker;
use byron_core::ids::{NodeId, SceneId};
use byron_core::model::{NodeStatus, PlanNode};
use byron_core::{Position, Scope, Store};

/// Summary metadata for a built-in story-method template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryTemplateInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub node_count: usize,
    pub leaf_count: usize,
}

/// Options for instantiating a story-method template into a plan tree.
#[derive(Debug, Clone)]
pub struct TemplateApplyOptions {
    /// Book number (from 1; defaults to 1).
    pub book: u16,
    /// First chapter covered by the template (from 1; defaults to 1).
    pub start_chapter: u32,
    /// Total chapters spanned by the template (defaults to `max(leaf_count, 12)`).
    pub chapters: Option<u32>,
    /// Optional parent node under which the template root is attached.
    /// When set, the template spans are constrained inside the parent's span.
    pub parent: Option<NodeId>,
    /// Optional stable request key so retries map to the same node ids.
    pub request_key: Option<String>,
}

impl Default for TemplateApplyOptions {
    fn default() -> Self {
        Self {
            book: 1,
            start_chapter: 1,
            chapters: None,
            parent: None,
            request_key: None,
        }
    }
}

/// Result of applying (or previewing) a story-method template.
#[derive(Debug, Clone)]
pub struct TemplateApplyReport {
    pub template_id: &'static str,
    pub template_name: &'static str,
    pub nodes: Vec<PlanNode>,
    pub created: usize,
    pub changed: bool,
}

struct NodeSpec {
    label: &'static str,
    children: &'static [NodeSpec],
}

struct TemplateDef {
    id: &'static str,
    aliases: &'static [&'static str],
    name: &'static str,
    description: &'static str,
    root: NodeSpec,
}

const THREE_ACT_ACT1: &[NodeSpec] = &[
    NodeSpec {
        label: "Exposition",
        children: &[],
    },
    NodeSpec {
        label: "Inciting Incident",
        children: &[],
    },
    NodeSpec {
        label: "Plot Point One",
        children: &[],
    },
];

const THREE_ACT_ACT2: &[NodeSpec] = &[
    NodeSpec {
        label: "Rising Action",
        children: &[],
    },
    NodeSpec {
        label: "Midpoint",
        children: &[],
    },
    NodeSpec {
        label: "Plot Point Two",
        children: &[],
    },
];

const THREE_ACT_ACT3: &[NodeSpec] = &[
    NodeSpec {
        label: "Pre-Climax",
        children: &[],
    },
    NodeSpec {
        label: "Climax",
        children: &[],
    },
    NodeSpec {
        label: "Denouement",
        children: &[],
    },
];

const THREE_ACT_ACTS: &[NodeSpec] = &[
    NodeSpec {
        label: "Act I: Setup",
        children: THREE_ACT_ACT1,
    },
    NodeSpec {
        label: "Act II: Confrontation",
        children: THREE_ACT_ACT2,
    },
    NodeSpec {
        label: "Act III: Resolution",
        children: THREE_ACT_ACT3,
    },
];

const STC_ACT1: &[NodeSpec] = &[
    NodeSpec {
        label: "Opening Image",
        children: &[],
    },
    NodeSpec {
        label: "Theme Stated",
        children: &[],
    },
    NodeSpec {
        label: "Set-Up",
        children: &[],
    },
    NodeSpec {
        label: "Catalyst",
        children: &[],
    },
    NodeSpec {
        label: "Debate",
        children: &[],
    },
];

const STC_ACT2: &[NodeSpec] = &[
    NodeSpec {
        label: "Break into Two",
        children: &[],
    },
    NodeSpec {
        label: "B Story",
        children: &[],
    },
    NodeSpec {
        label: "Fun and Games",
        children: &[],
    },
    NodeSpec {
        label: "Midpoint",
        children: &[],
    },
    NodeSpec {
        label: "Bad Guys Close In",
        children: &[],
    },
    NodeSpec {
        label: "All Is Lost",
        children: &[],
    },
    NodeSpec {
        label: "Dark Night of the Soul",
        children: &[],
    },
];

const STC_ACT3: &[NodeSpec] = &[
    NodeSpec {
        label: "Break into Three",
        children: &[],
    },
    NodeSpec {
        label: "Finale",
        children: &[],
    },
    NodeSpec {
        label: "Final Image",
        children: &[],
    },
];

const STC_ACTS: &[NodeSpec] = &[
    NodeSpec {
        label: "Act I: Thesis",
        children: STC_ACT1,
    },
    NodeSpec {
        label: "Act II: Antithesis",
        children: STC_ACT2,
    },
    NodeSpec {
        label: "Act III: Synthesis",
        children: STC_ACT3,
    },
];

const HJ_ACT1: &[NodeSpec] = &[
    NodeSpec {
        label: "Ordinary World",
        children: &[],
    },
    NodeSpec {
        label: "Call to Adventure",
        children: &[],
    },
    NodeSpec {
        label: "Refusal of the Call",
        children: &[],
    },
    NodeSpec {
        label: "Meeting the Mentor",
        children: &[],
    },
    NodeSpec {
        label: "Crossing the Threshold",
        children: &[],
    },
];

const HJ_ACT2: &[NodeSpec] = &[
    NodeSpec {
        label: "Tests, Allies, and Enemies",
        children: &[],
    },
    NodeSpec {
        label: "Approach to the Inmost Cave",
        children: &[],
    },
    NodeSpec {
        label: "Ordeal",
        children: &[],
    },
    NodeSpec {
        label: "Reward (Seizing the Sword)",
        children: &[],
    },
];

const HJ_ACT3: &[NodeSpec] = &[
    NodeSpec {
        label: "The Road Back",
        children: &[],
    },
    NodeSpec {
        label: "Resurrection",
        children: &[],
    },
    NodeSpec {
        label: "Return with the Elixir",
        children: &[],
    },
];

const HJ_ACTS: &[NodeSpec] = &[
    NodeSpec {
        label: "Act I: Departure",
        children: HJ_ACT1,
    },
    NodeSpec {
        label: "Act II: Initiation",
        children: HJ_ACT2,
    },
    NodeSpec {
        label: "Act III: Return",
        children: HJ_ACT3,
    },
];

const KISHOTENKETSU_PARTS: &[NodeSpec] = &[
    NodeSpec {
        label: "Ki (Introduction)",
        children: &[],
    },
    NodeSpec {
        label: "Shō (Development)",
        children: &[],
    },
    NodeSpec {
        label: "Ten (Twist)",
        children: &[],
    },
    NodeSpec {
        label: "Ketsu (Conclusion)",
        children: &[],
    },
];

const SEVEN_POINT_BEATS: &[NodeSpec] = &[
    NodeSpec {
        label: "Hook",
        children: &[],
    },
    NodeSpec {
        label: "Plot Turn 1",
        children: &[],
    },
    NodeSpec {
        label: "Pinch Point 1",
        children: &[],
    },
    NodeSpec {
        label: "Midpoint",
        children: &[],
    },
    NodeSpec {
        label: "Pinch Point 2",
        children: &[],
    },
    NodeSpec {
        label: "Plot Turn 2",
        children: &[],
    },
    NodeSpec {
        label: "Resolution",
        children: &[],
    },
];

const SNOWFLAKE_ACT1: &[NodeSpec] = &[
    NodeSpec {
        label: "Setup",
        children: &[],
    },
    NodeSpec {
        label: "First Major Disaster",
        children: &[],
    },
];

const SNOWFLAKE_ACT2: &[NodeSpec] = &[
    NodeSpec {
        label: "Reaction and Investigation",
        children: &[],
    },
    NodeSpec {
        label: "Second Major Disaster",
        children: &[],
    },
];

const SNOWFLAKE_ACT3: &[NodeSpec] = &[
    NodeSpec {
        label: "New Strategy",
        children: &[],
    },
    NodeSpec {
        label: "Third Major Disaster",
        children: &[],
    },
];

const SNOWFLAKE_ACT4: &[NodeSpec] = &[
    NodeSpec {
        label: "Final Confrontation",
        children: &[],
    },
    NodeSpec {
        label: "Resolution",
        children: &[],
    },
];

const SNOWFLAKE_ACTS: &[NodeSpec] = &[
    NodeSpec {
        label: "Act I: Opening and First Disaster",
        children: SNOWFLAKE_ACT1,
    },
    NodeSpec {
        label: "Act II: Reaction and Second Disaster",
        children: SNOWFLAKE_ACT2,
    },
    NodeSpec {
        label: "Act III: Commitment and Third Disaster",
        children: SNOWFLAKE_ACT3,
    },
    NodeSpec {
        label: "Act IV: Climax and Resolution",
        children: SNOWFLAKE_ACT4,
    },
];

const TEMPLATES: &[TemplateDef] = &[
    TemplateDef {
        id: "three_act",
        aliases: &["three-act", "3-act", "3_act"],
        name: "Three-Act Structure",
        description: "Classic setup, confrontation, and resolution across three acts.",
        root: NodeSpec {
            label: "Three-Act Structure",
            children: THREE_ACT_ACTS,
        },
    },
    TemplateDef {
        id: "save_the_cat",
        aliases: &["save-the-cat", "stc"],
        name: "Save the Cat",
        description: "Blake Snyder's fifteen story beats grouped across three acts.",
        root: NodeSpec {
            label: "Save the Cat",
            children: STC_ACTS,
        },
    },
    TemplateDef {
        id: "heros_journey",
        aliases: &[
            "heros-journey",
            "hero_journey",
            "hero's_journey",
            "monomyth",
        ],
        name: "Hero's Journey",
        description: "Twelve stages of departure, initiation, and return.",
        root: NodeSpec {
            label: "Hero's Journey",
            children: HJ_ACTS,
        },
    },
    TemplateDef {
        id: "kishotenketsu",
        aliases: &["kishōtenketsu", "four_act", "4_act"],
        name: "Kishōtenketsu",
        description:
            "Four-part narrative structure: introduction, development, twist, and conclusion.",
        root: NodeSpec {
            label: "Kishōtenketsu",
            children: KISHOTENKETSU_PARTS,
        },
    },
    TemplateDef {
        id: "seven_point",
        aliases: &["seven-point", "7_point", "7-point"],
        name: "Seven-Point Story Structure",
        description: "Hook, plot turns, pinch points, midpoint, and resolution.",
        root: NodeSpec {
            label: "Seven-Point Story Structure",
            children: SEVEN_POINT_BEATS,
        },
    },
    TemplateDef {
        id: "snowflake",
        aliases: &["snowflake_method", "snowflake-method"],
        name: "Snowflake Method",
        description: "Three major disasters leading to a final confrontation and resolution.",
        root: NodeSpec {
            label: "Snowflake Method",
            children: SNOWFLAKE_ACTS,
        },
    },
];

/// List every built-in story-method template.
pub fn list_story_templates() -> Vec<StoryTemplateInfo> {
    TEMPLATES
        .iter()
        .map(|t| StoryTemplateInfo {
            id: t.id,
            name: t.name,
            description: t.description,
            node_count: count_nodes(&t.root),
            leaf_count: count_leaves(&t.root),
        })
        .collect()
}

fn find_template(name: &str) -> Option<&'static TemplateDef> {
    let norm = name.trim().to_lowercase();
    TEMPLATES.iter().find(|t| {
        t.id == norm || t.name.to_lowercase() == norm || t.aliases.iter().any(|a| *a == norm)
    })
}

fn count_nodes(spec: &NodeSpec) -> usize {
    1 + spec.children.iter().map(count_nodes).sum::<usize>()
}

fn count_leaves(spec: &NodeSpec) -> usize {
    if spec.children.is_empty() {
        1
    } else {
        spec.children.iter().map(count_leaves).sum()
    }
}

/// Build the [`PlanNode`] tree for `template` without writing to any store.
/// Every node has an empty `summary`, `synopsis: None`, `status: Planned`,
/// and strictly nested positive-length spans.
pub fn build_story_template(
    template: &str,
    opts: &TemplateApplyOptions,
    parent_span: Option<(Position, Option<Position>)>,
) -> Result<(&'static str, &'static str, Vec<PlanNode>)> {
    let def = find_template(template).ok_or_else(|| {
        let valid: Vec<&str> = TEMPLATES.iter().map(|t| t.id).collect();
        anyhow::anyhow!(
            "unknown story template `{template}`; available templates: {}",
            valid.join(", ")
        )
    })?;
    if opts.book == 0 {
        bail!("book numbers start at 1");
    }
    if opts.start_chapter == 0 {
        bail!("chapter numbers start at 1");
    }

    let leaves = count_leaves(&def.root);
    let leaf_spans = compute_leaf_spans(leaves, opts, parent_span)?;

    let seed_prefix = match &opts.request_key {
        Some(k) => format!("tpl\u{1f}{}\u{1f}{k}", def.id),
        None => format!(
            "tpl\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            def.id,
            opts.book,
            opts.start_chapter,
            opts.parent.as_ref().map(|p| p.as_str()).unwrap_or_default()
        ),
    };

    let mut nodes = Vec::with_capacity(count_nodes(&def.root));
    let mut leaf_cursor = 0usize;
    emit_node(
        &def.root,
        opts.parent.clone(),
        0,
        "0",
        &seed_prefix,
        &leaf_spans,
        &mut leaf_cursor,
        &mut nodes,
    );
    Ok((def.id, def.name, nodes))
}

/// Apply a story-method template to `store` atomically (or preview it when
/// `dry_run` is true). Idempotent and non-destructive: only missing nodes are
/// seeded; any already-existing node (including author edits to summaries,
/// synopses, status, or links) is preserved verbatim.
pub fn apply_story_template(
    store: &Store,
    template: &str,
    opts: &TemplateApplyOptions,
    dry_run: bool,
) -> Result<TemplateApplyReport> {
    let parent_span = match &opts.parent {
        Some(pid) => {
            let parent = store
                .node(pid)?
                .ok_or_else(|| anyhow::anyhow!("parent plan node `{pid}` does not exist"))?;
            Some(parent.span)
        }
        None => None,
    };

    let (template_id, template_name, mut seeded) =
        build_story_template(template, opts, parent_span)?;

    let existing = store.nodes(&Scope::Author, None)?;
    // Choose a deterministic root sibling order after existing siblings if new.
    if let Some(root) = seeded.first_mut() {
        if let Some(prev) = existing.iter().find(|n| n.id == root.id) {
            root.order = prev.order;
        } else {
            root.order = existing
                .iter()
                .filter(|n| n.parent == root.parent)
                .map(|n| n.order + 1)
                .max()
                .unwrap_or(0);
        }
    }

    // Preserve any already-existing node intact; only insert missing nodes.
    let mut to_insert = Vec::new();
    let mut reported_nodes = Vec::with_capacity(seeded.len());
    for node in seeded {
        if let Some(prev) = existing.iter().find(|n| n.id == node.id) {
            reported_nodes.push(prev.clone());
        } else {
            // Verify missing node fits inside its resolved parent span BEFORE preview or write.
            if let Some(pid) = &node.parent {
                let p_span = reported_nodes
                    .iter()
                    .find(|n| &n.id == pid)
                    .or_else(|| existing.iter().find(|n| &n.id == pid))
                    .map(|n| n.span);
                if let Some((pf, pu)) = p_span {
                    if !span_contained((pf, pu), node.span) {
                        bail!(
                            "template node `{}` span ({}..{:?}) does not fit inside parent `{}` span ({pf}..{pu:?})",
                            node.label,
                            node.span.0,
                            node.span.1,
                            pid
                        );
                    }
                }
            }
            reported_nodes.push(node.clone());
            to_insert.push(node);
        }
    }

    let created = to_insert.len();
    let changed = created > 0;

    if !dry_run && changed {
        store
            .atomic(|s| {
                for node in &to_insert {
                    s.insert_node(node)?;
                }
                Ok(())
            })
            .map_err(|e| anyhow::anyhow!("applying template `{template_id}` failed: {e}"))?;
    }

    Ok(TemplateApplyReport {
        template_id,
        template_name,
        nodes: reported_nodes,
        created,
        changed,
    })
}

fn span_contained(
    parent: (Position, Option<Position>),
    child: (Position, Option<Position>),
) -> bool {
    if child.1.is_some_and(|end| end <= child.0) {
        return false;
    }
    child.0 >= parent.0
        && match parent.1 {
            None => true,
            Some(end) => child.0 < end && child.1.is_some_and(|child_end| child_end <= end),
        }
}

fn compute_leaf_spans(
    leaves: usize,
    opts: &TemplateApplyOptions,
    parent_span: Option<(Position, Option<Position>)>,
) -> Result<Vec<(Position, Position)>> {
    let spans = if let Some((p_from, p_until)) = parent_span {
        match p_until {
            Some(u) if u <= p_from => {
                bail!("parent plan node span [{p_from}, {u}) has non-positive length")
            }
            Some(u) if u.book == p_from.book && u.chapter == p_from.chapter => {
                // Single-chapter closed parent: partition scenes inside [p_from, u).
                let start_sc = p_from.scene;
                let end_sc = u.scene;
                if end_sc <= start_sc || (end_sc - start_sc) < leaves as u16 {
                    bail!(
                        "parent plan node span [{p_from}, {u}) is too narrow for {leaves} template leaves"
                    );
                }
                let total_sc = (end_sc - start_sc) as usize;
                let mut out = Vec::with_capacity(leaves);
                for i in 0..leaves {
                    let s0 = start_sc + ((i * total_sc) / leaves) as u16;
                    let s1 = start_sc + (((i + 1) * total_sc) / leaves) as u16;
                    out.push((
                        Position::new(p_from.book, p_from.chapter, s0),
                        Position::new(p_from.book, p_from.chapter, s1),
                    ));
                }
                out
            }
            Some(u) if u.book == p_from.book => {
                // Multi-chapter closed parent [p_from, u): honour exact p_from (even if
                // p_from.scene > 1) and exact u (even if u.scene == 0).
                let avail_chapters = u.chapter - p_from.chapter;
                let requested = opts.chapters.unwrap_or(avail_chapters);
                if requested == 0 {
                    bail!("`chapters` must be 1 or more");
                }
                if requested > avail_chapters {
                    bail!(
                        "requested {requested} chapters exceeds parent span ({avail_chapters} chapters available)"
                    );
                }
                let effective_end = if requested == avail_chapters {
                    u
                } else {
                    Position::new(p_from.book, p_from.chapter + requested, 1).min(u)
                };
                partition_interval(p_from, effective_end, leaves)?
            }
            Some(u) => {
                bail!("parent plan node spans across books ({p_from}..{u}); specify a single-book parent")
            }
            None => {
                let ch = opts.chapters.unwrap_or_else(|| (leaves as u32).max(12));
                if ch == 0 {
                    bail!("`chapters` must be 1 or more");
                }
                let end = Position::new(p_from.book, p_from.chapter.saturating_add(ch), 1);
                partition_interval(p_from, end, leaves)?
            }
        }
    } else {
        let ch = opts.chapters.unwrap_or_else(|| (leaves as u32).max(12));
        if ch == 0 {
            bail!("`chapters` must be 1 or more");
        }
        let start = Position::new(opts.book, opts.start_chapter, 1);
        let end = Position::new(opts.book, opts.start_chapter.saturating_add(ch), 1);
        partition_interval(start, end, leaves)?
    };

    // Final invariant check before returning (applies equally to dry_run and write).
    for &(from, until) in &spans {
        if until <= from {
            bail!("template leaf span [{from}, {until}) has non-positive length");
        }
        if let Some(ps) = parent_span {
            if !span_contained(ps, (from, Some(until))) {
                bail!("template leaf span [{from}, {until}) escapes parent span");
            }
        }
    }
    Ok(spans)
}

/// Partition `[start, end)` within one book into `leaves` contiguous,
/// strictly positive-length intervals, always beginning at `start` and ending
/// at `end`.
fn partition_interval(
    start: Position,
    end: Position,
    leaves: usize,
) -> Result<Vec<(Position, Position)>> {
    if end <= start {
        bail!("interval [{start}, {end}) has non-positive length");
    }
    let book = start.book;
    let ch_span = end.chapter.saturating_sub(start.chapter);
    let mut boundaries: Vec<Position> = Vec::with_capacity(leaves + 1);
    boundaries.push(start);

    if (ch_span as usize) >= leaves {
        for i in 1..leaves {
            let c = start.chapter + ((i as u64 * ch_span as u64) / leaves as u64) as u32;
            let p = Position::new(book, c, 1);
            // Guarantee strict monotonicity even if start.scene > 1 in start.chapter.
            let prev = *boundaries.last().unwrap();
            if p <= prev {
                boundaries.push(Position::new(
                    book,
                    prev.chapter,
                    prev.scene.saturating_add(1),
                ));
            } else {
                boundaries.push(p);
            }
        }
    } else {
        // Fewer chapters than leaves: subdivide using scene ordinals starting at start.scene.
        let eff_ch = ch_span.max(1) as usize;
        let per_ch = leaves.div_ceil(eff_ch).max(1) as u16;
        for i in 1..leaves {
            let ch_off = (i / per_ch as usize) as u32;
            let sc_off = (i % per_ch as usize) as u16;
            let ch = start.chapter + ch_off;
            let base_sc = if ch == start.chapter { start.scene } else { 1 };
            let candidate = Position::new(book, ch, base_sc.saturating_add(sc_off));
            let prev = *boundaries.last().unwrap();
            if candidate <= prev {
                boundaries.push(Position::new(
                    book,
                    prev.chapter,
                    prev.scene.saturating_add(1),
                ));
            } else {
                boundaries.push(candidate);
            }
        }
    }
    boundaries.push(end);

    let mut out = Vec::with_capacity(leaves);
    for w in boundaries.windows(2) {
        if w[1] <= w[0] {
            bail!(
                "interval [{start}, {end}) cannot be subdivided into {leaves} positive-length leaves"
            );
        }
        out.push((w[0], w[1]));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn emit_node(
    spec: &NodeSpec,
    parent: Option<NodeId>,
    order: u32,
    path_key: &str,
    seed_prefix: &str,
    leaf_spans: &[(Position, Position)],
    leaf_cursor: &mut usize,
    out: &mut Vec<PlanNode>,
) -> (Position, Position) {
    let id = derived_node_id(&format!(
        "{seed_prefix}\u{1f}{path_key}\u{1f}{}",
        spec.label
    ));
    if spec.children.is_empty() {
        let (from, until) = leaf_spans[*leaf_cursor];
        *leaf_cursor += 1;
        out.push(PlanNode {
            id,
            parent,
            order,
            label: spec.label.to_string(),
            span: (from, Some(until)),
            // CRITICAL (#81): templates always seed empty summaries.
            summary: String::new(),
            synopsis: None,
            synopsis_provenance: None,
            threads: Vec::new(),
            facts_to_establish: Vec::new(),
            facts_to_plant: Vec::new(),
            status: NodeStatus::Planned,
        });
        return (from, until);
    }

    // Reserve our slot BEFORE children so parent always precedes children in `out`.
    let my_index = out.len();
    out.push(PlanNode {
        id: id.clone(),
        parent,
        order,
        label: spec.label.to_string(),
        span: (Position::new(1, 1, 1), None),
        summary: String::new(),
        synopsis: None,
        synopsis_provenance: None,
        threads: Vec::new(),
        facts_to_establish: Vec::new(),
        facts_to_plant: Vec::new(),
        status: NodeStatus::Planned,
    });

    let mut first_from = None;
    let mut last_until = None;
    for (ci, child) in spec.children.iter().enumerate() {
        let child_path = format!("{path_key}.{ci}");
        let (cf, cu) = emit_node(
            child,
            Some(id.clone()),
            ci as u32,
            &child_path,
            seed_prefix,
            leaf_spans,
            leaf_cursor,
            out,
        );
        if first_from.is_none() {
            first_from = Some(cf);
        }
        last_until = Some(cu);
    }
    let from = first_from.expect("non-empty children");
    let until = last_until.expect("non-empty children");
    out[my_index].span = (from, Some(until));
    (from, until)
}

fn derived_node_id(key: &str) -> NodeId {
    let h = chunker::chunk_id_for(&SceneId::from_string("byron_formats_template"), 0, key);
    NodeId::from_string(format!("node_{}", h.as_str().trim_start_matches("ch_")))
}

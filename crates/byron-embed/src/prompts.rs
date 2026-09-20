//! EmbeddingGemma's trained prompt templates (issue #62). The model was
//! trained with task prefixes — encoding a chunk and a query with the same
//! prompt is a silent quality regression, so the two entry points live here.
//!
//! From the model card:
//!   retrieval query:    `task: search result | query: {content}`
//!   retrieval document: `title: {title | "none"} | text: {content}`

/// Trained query-side prefix for retrieval.
pub const QUERY_PROMPT_PREFIX: &str = "task: search result | query: ";

/// Trained document-side template; `{}` is replaced by the title or `none`.
pub const DOCUMENT_PROMPT_TEMPLATE: &str = "title: {} | text: ";

/// Render a query for the semantic leg.
pub fn query_prompt(query: &str) -> String {
    format!("{QUERY_PROMPT_PREFIX}{query}")
}

/// Render a chunk for the corpus leg. `title` is the scene/chapter title when
/// known — the model was trained to use it; `none` when it is not.
pub fn document_prompt(title: Option<&str>, text: &str) -> String {
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("none");
    format!("title: {title} | text: {text}")
}

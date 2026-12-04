//! Roles, bindings and settings. Everything here is serializable and
//! safe to persist: an API key value never appears in any of these
//! types — only an optional *reference* to an OS-keychain entry.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Author-facing pipeline roles. Serialized snake_case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Planner,
    Drafter,
    Critic,
    Checker,
    Extractor,
    Ask,
    Embedder,
}

/// Sampling parameters a role binding may override.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SamplingParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
}
/// Which provider kind a configuration entry describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Any OpenAI-compatible chat-completions server (OpenAI, ai&-style
    /// gateways, OpenRouter, vLLM, LM Studio, Ollama's `/v1`).
    OpenAiCompatible,
    /// Ollama's native API (reserved; the compatible `/v1` adapter is the
    /// supported path in this phase).
    Ollama,
    /// Anthropic's native Messages API (`/v1/messages`).
    Anthropic,
}

/// A named provider configuration. `key_ref` names an entry in the OS
/// keychain (see the `keyring` feature); it is never a key value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_ref: Option<String>,
    /// Optional usable context window in tokens, for budgeting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
}

/// Binds a pipeline role to a provider, model and token budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleBinding {
    pub role: Role,
    pub provider: String,
    pub model: String,
    pub budget_tokens: u32,
    #[serde(default)]
    pub params: SamplingParams,
}

/// Persistable role/provider settings. The whole structure serializes
/// without secret material by construction.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RoleSettings {
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub bindings: BTreeMap<Role, RoleBinding>,
}

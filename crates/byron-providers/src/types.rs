//! Core request/response types and the async `Provider` trait.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// One chat message. Roles are provider-agnostic strings (`system`,
/// `user`, `assistant`) so callers can express any provider's vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

/// A completion request. `max_output_tokens` is always sent;
/// `temperature` is omitted from the wire format when unset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub messages: Vec<Message>,
    pub max_output_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
}

/// A completion response. Token counts are reported when the provider
/// includes usage information. Never carries credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionResponse {
    pub text: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
}

/// Role-agnostic provider surface. Implementations own their transport,
/// auth and error mapping; callers supply requests without credentials
/// being part of the shared vocabulary.
#[async_trait]
pub trait Provider: Send + Sync {
    async fn complete(&self, request: CompletionRequest) -> anyhow::Result<CompletionResponse>;
    async fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>>;
    /// The configured usable context window for `model`, when known.
    fn context_window(&self, _model: &str) -> Option<u32> {
        None
    }
}

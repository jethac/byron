//! Provider abstraction for Byron: a role-agnostic async `Provider`
//! trait, OpenAI-compatible and Ollama adapters, role bindings without
//! key material, and optional OS-keychain helpers.
//!
//! Error discipline: response bodies are provider-controlled data and may
//! contain customer content, so they never become part of an error value —
//! errors carry protocol metadata only (status codes, response shape).
//! API keys are held in a non-Debug-redacted wrapper, appear in no error
//! or log text, and are sent exactly once, as an `Authorization: Bearer`
//! header.

pub mod anthropic;
pub mod keychain;
pub mod roles;
pub mod types;

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

pub use anthropic::{AnthropicProvider, ANTHROPIC_BASE_URL, ANTHROPIC_VERSION};
pub use roles::{ProviderConfig, ProviderKind, Role, RoleBinding, RoleSettings, SamplingParams};
pub use types::{CompletionRequest, CompletionResponse, Message, Provider};

/// Ollama's OpenAI-compatible endpoint root. Local Ollama needs no API key,
/// so it is fully supported through `OpenAiCompatibleProvider` with this
/// base URL — one adapter, no separate native implementation, and no
/// hardcoded (paid) model anywhere.
pub const OLLAMA_BASE_URL: &str = "http://localhost:11434/v1";

/// Default request timeout for provider calls.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// API-key holder that refuses to leak through Debug output, errors or
/// serialization: no `Display`, no `Serialize`, and a Debug impl that
/// reports only whether a key is present.
#[derive(Clone, Default)]
struct ApiKey(Option<String>);

impl ApiKey {
    fn header_value(&self) -> Option<String> {
        self.0
            .as_deref()
            .filter(|key| !key.is_empty())
            .map(|key| format!("Bearer {key}"))
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.as_deref() {
            Some(key) if !key.is_empty() => f.write_str("api-key: set (redacted)"),
            _ => f.write_str("api-key: unset"),
        }
    }
}

/// OpenAI-compatible chat-completions provider. Covers OpenAI, ai&-style
/// gateways, OpenRouter, vLLM, LM Studio, and local Ollama via its
/// compatible `/v1` endpoints.
pub struct OpenAiCompatibleProvider {
    base_url: String,
    model: String,
    embedding_model: Option<String>,
    api_key: ApiKey,
    timeout: Duration,
    client: reqwest::Client,
}

impl std::fmt::Debug for OpenAiCompatibleProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatibleProvider")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("embedding_model", &self.embedding_model)
            .field("api_key", &self.api_key)
            .finish()
    }
}

fn build_client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|err| anyhow::anyhow!("failed to build HTTP client: {err}"))
}

/// Validate and normalize an OpenAI-compatible base URL: http(s) with a
/// host, an optional port and an optional path (for example `/v1`).
/// Userinfo, query strings and fragments are refused — a URL cannot be
/// trusted to carry credentials safely. Every error message is generic and
/// never repeats the caller's input.
fn parse_base_url(input: &str) -> anyhow::Result<String> {
    let parsed = url::Url::parse(input.trim())
        .map_err(|_| anyhow::anyhow!("provider base_url must be a valid http(s) URL"))?;
    anyhow::ensure!(
        parsed.scheme() == "http" || parsed.scheme() == "https",
        "provider base_url must start with http:// or https://"
    );
    anyhow::ensure!(
        parsed.host_str().is_some(),
        "provider base_url must contain a host"
    );
    anyhow::ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "provider base_url must not contain username or password; pass the API key separately"
    );
    anyhow::ensure!(
        parsed.query().is_none() && parsed.fragment().is_none(),
        "provider base_url must not contain a query string or fragment"
    );
    Ok(parsed.to_string())
}

impl OpenAiCompatibleProvider {
    /// Create a provider for an OpenAI-compatible endpoint.
    ///
    /// `base_url` must be a valid `http://` or `https://` URL with a host
    /// and an optional path such as `/v1`; trailing slashes and surrounding
    /// whitespace are tolerated. Userinfo, query strings and fragments are
    /// rejected: credentials belong in the explicit API key, never in the
    /// URL. Validation errors are generic and never echo the offending
    /// input. `api_key` is optional — local servers such as Ollama need
    /// none — and is stored privately, never surfacing in Debug output,
    /// errors or logs.
    pub fn new(base_url: &str, model: &str, api_key: Option<String>) -> anyhow::Result<Self> {
        let normalized = parse_base_url(base_url)?;
        let base_url = normalized.trim_end_matches('/').to_string();
        anyhow::ensure!(!model.trim().is_empty(), "provider model must be non-empty");

        let timeout = DEFAULT_TIMEOUT;
        Ok(Self {
            base_url,
            model: model.to_string(),
            embedding_model: None,
            api_key: ApiKey(api_key),
            timeout,
            client: build_client(timeout)?,
        })
    }

    /// Override the request timeout (useful for tests and slow local
    /// models). Returns the provider for chaining.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        if let Ok(client) = build_client(timeout) {
            self.client = client;
        }
        self
    }

    /// Use a dedicated model for embeddings (for example a text-embedding
    /// model distinct from the chat model). Defaults to the chat model.
    pub fn with_embedding_model(mut self, model: &str) -> Self {
        self.embedding_model = Some(model.to_string());
        self
    }

    fn embedding_model(&self) -> &str {
        self.embedding_model.as_deref().unwrap_or(&self.model)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    async fn send(&self, path: &str, body: serde_json::Value) -> anyhow::Result<reqwest::Response> {
        let mut request = self.client.post(self.url(path)).json(&body);
        if let Some(header) = self.api_key.header_value() {
            request = request.header("Authorization", header);
        }
        let response = request.send().await.map_err(|err| {
            if err.is_timeout() {
                anyhow::anyhow!(
                    "provider request timed out after {} seconds",
                    self.timeout.as_secs()
                )
            } else {
                anyhow::anyhow!("provider request failed: transport error")
            }
        })?;

        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            anyhow::bail!("provider authentication failed with HTTP status {status}");
        }
        if !status.is_success() {
            // Status only: the body may carry provider-side or customer
            // content and must never surface in error text.
            anyhow::bail!("provider request failed with HTTP status {status}");
        }
        Ok(response)
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<ChatUsage>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatMessage>,
}

#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}

#[derive(Deserialize)]
struct ChatUsage {
    #[serde(default)]
    prompt_tokens: Option<u64>,
    #[serde(default)]
    completion_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct EmbeddingsResponse {
    #[serde(default)]
    data: Vec<EmbeddingData>,
}

#[derive(Deserialize)]
struct EmbeddingData {
    index: usize,
    embedding: Vec<f32>,
}

#[async_trait]
impl Provider for OpenAiCompatibleProvider {
    async fn complete(&self, request: CompletionRequest) -> anyhow::Result<CompletionResponse> {
        anyhow::ensure!(
            !request.messages.is_empty(),
            "completion request must contain at least one message"
        );

        let mut body = serde_json::json!({
            "model": self.model,
            "messages": request.messages,
            "max_tokens": request.max_output_tokens,
        });
        if let Some(temperature) = request.temperature {
            body["temperature"] = serde_json::json!(temperature);
        }

        let response = self.send("/chat/completions", body).await?;
        let parsed: ChatResponse = response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("provider returned a malformed response"))?;

        let choice = parsed
            .choices
            .first()
            .ok_or_else(|| anyhow::anyhow!("provider returned no choices"))?;
        let content = choice
            .message
            .as_ref()
            .map(|message| message.content.clone())
            .ok_or_else(|| anyhow::anyhow!("provider returned a malformed response"))?;
        anyhow::ensure!(
            !parsed.choices.is_empty() && choice.message.is_some(),
            "provider returned an empty response"
        );

        Ok(CompletionResponse {
            text: content,
            model: parsed.model.unwrap_or_else(|| self.model.clone()),
            input_tokens: parsed.usage.as_ref().and_then(|usage| usage.prompt_tokens),
            output_tokens: parsed
                .usage
                .as_ref()
                .and_then(|usage| usage.completion_tokens),
        })
    }

    async fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let body = serde_json::json!({
            "model": self.embedding_model(),
            "input": texts,
        });

        let response = self.send("/embeddings", body).await?;
        let parsed: EmbeddingsResponse = response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("provider returned a malformed response"))?;

        anyhow::ensure!(
            parsed.data.len() == texts.len(),
            "provider returned {} embeddings for {} inputs",
            parsed.data.len(),
            texts.len()
        );

        let mut ordered: Vec<EmbeddingData> = parsed.data;
        ordered.sort_by_key(|item| item.index);
        anyhow::ensure!(
            ordered
                .iter()
                .enumerate()
                .all(|(position, item)| item.index == position),
            "provider returned non-contiguous embedding indexes"
        );

        let dimension = ordered
            .first()
            .map(|item| item.embedding.len())
            .unwrap_or_default();
        anyhow::ensure!(dimension > 0, "provider returned an empty embedding");
        anyhow::ensure!(
            ordered.iter().all(|item| item.embedding.len() == dimension),
            "provider returned inconsistent embedding dimensions"
        );

        Ok(ordered.into_iter().map(|item| item.embedding).collect())
    }
}

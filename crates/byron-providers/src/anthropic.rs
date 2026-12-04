//! Native Anthropic Messages API provider.
//!
//! `POST <base>/v1/messages` with `x-api-key` and
//! `anthropic-version: 2023-06-01`. System messages are lifted into the
//! top-level `system` field; the remaining turns keep their order in
//! `messages`. Response `content[]` text blocks are concatenated.
//!
//! The same error discipline as the OpenAI-compatible adapter applies:
//! response bodies never enter an error value, and the API key is sent
//! only in `x-api-key`, never in Debug output or logs.

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    parse_base_url, ApiKey, CompletionRequest, CompletionResponse, Message, Provider,
    DEFAULT_TIMEOUT,
};

/// Anthropic's hosted API root. The Messages path is appended as
/// `/v1/messages` unless the supplied base already ends in `/v1`.
pub const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
/// The API version header required by the Messages API.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

fn build_anthropic_client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| anyhow::anyhow!("failed to build HTTP client: {err}"))
}

fn is_loopback_http(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address == std::net::Ipv4Addr::new(127, 0, 0, 1),
        Some(url::Host::Ipv6(address)) => address == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

pub struct AnthropicProvider {
    base_url: String,
    model: String,
    api_key: ApiKey,
    timeout: Duration,
    context_window: Option<u32>,
    client: reqwest::Client,
}

impl std::fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key)
            .field("context_window", &self.context_window)
            .finish()
    }
}

impl AnthropicProvider {
    /// Create a provider for an Anthropic Messages endpoint.
    ///
    /// `base_url` is normally [`ANTHROPIC_BASE_URL`]; a proxy or loopback
    /// test server may replace it. A trailing `/v1` is accepted and does
    /// not produce a doubled path.
    pub fn new(base_url: &str, model: &str, api_key: Option<String>) -> anyhow::Result<Self> {
        let base_url = if base_url.trim().is_empty() {
            ANTHROPIC_BASE_URL
        } else {
            base_url
        };
        let normalized = parse_base_url(base_url)?;
        let parsed = url::Url::parse(&normalized)?;
        let api_key = ApiKey(api_key);
        if api_key.0.as_deref().is_some_and(|key| !key.is_empty())
            && parsed.scheme() == "http"
            && !is_loopback_http(&parsed)
        {
            anyhow::bail!(
                "provider base_url must use https:// unless it is loopback when an API key is set"
            );
        }
        let base_url = normalized.trim_end_matches('/').to_string();
        anyhow::ensure!(!model.trim().is_empty(), "provider model must be non-empty");
        let timeout = DEFAULT_TIMEOUT;
        Ok(Self {
            base_url,
            model: model.to_string(),
            api_key,
            timeout,
            context_window: None,
            client: build_anthropic_client(timeout)?,
        })
    }

    /// Use the hosted Anthropic endpoint.
    pub fn with_default_base(model: &str, api_key: Option<String>) -> anyhow::Result<Self> {
        Self::new(ANTHROPIC_BASE_URL, model, api_key)
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        if let Ok(client) = build_anthropic_client(timeout) {
            self.client = client;
        }
        self
    }

    /// Record the model's usable context window, when the configuration
    /// knows it. The provider reports it; budgeting stays with the caller.
    pub fn with_context_window(mut self, context_window: impl Into<Option<u32>>) -> Self {
        self.context_window = context_window.into();
        self
    }

    pub fn context_window(&self) -> Option<u32> {
        self.context_window
    }

    fn messages_url(&self) -> String {
        if self.base_url.ends_with("/v1") {
            format!("{}/messages", self.base_url)
        } else {
            format!("{}/v1/messages", self.base_url)
        }
    }

    async fn send(&self, body: Value) -> anyhow::Result<reqwest::Response> {
        let mut request = self
            .client
            .post(self.messages_url())
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json")
            .json(&body);
        if let Some(key) = self.api_key.0.as_deref().filter(|key| !key.is_empty()) {
            request = request.header("x-api-key", key);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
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
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            anyhow::bail!("provider rate limited the request with HTTP status {status}");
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
struct MessagesResponse {
    #[serde(default)]
    content: Vec<ContentBlock>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<MessagesUsage>,
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct MessagesUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
}

#[async_trait]
impl Provider for AnthropicProvider {
    async fn complete(&self, request: CompletionRequest) -> anyhow::Result<CompletionResponse> {
        anyhow::ensure!(
            !request.messages.is_empty(),
            "completion request must contain at least one message"
        );
        let mut system: Vec<&str> = Vec::new();
        let mut messages: Vec<&Message> = Vec::new();
        for message in &request.messages {
            if message.role == "system" {
                system.push(message.content.as_str());
            } else {
                messages.push(message);
            }
        }
        anyhow::ensure!(
            !messages.is_empty(),
            "completion request must contain a non-system message"
        );

        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "max_tokens": request.max_output_tokens,
        });
        if !system.is_empty() {
            body["system"] = json!(system.join("\n\n"));
        }
        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
        }

        let response = self.send(body).await?;
        let parsed: MessagesResponse = response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("provider returned a malformed response"))?;
        let text: String = parsed
            .content
            .iter()
            .filter_map(|block| block.text.as_deref())
            .collect();
        anyhow::ensure!(
            !parsed.content.is_empty(),
            "provider returned no content blocks"
        );
        anyhow::ensure!(!text.is_empty(), "provider returned no text content");

        Ok(CompletionResponse {
            text,
            model: parsed.model.unwrap_or_else(|| self.model.clone()),
            input_tokens: parsed.usage.as_ref().and_then(|usage| usage.input_tokens),
            output_tokens: parsed.usage.as_ref().and_then(|usage| usage.output_tokens),
        })
    }

    async fn embed(&self, _texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        anyhow::bail!("Anthropic does not provide embeddings; configure an embedding provider")
    }

    fn context_window(&self, _model: &str) -> Option<u32> {
        self.context_window
    }
}

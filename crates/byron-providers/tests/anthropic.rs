//! Native Anthropic Messages API loopback conformance tests.

#[allow(dead_code)]
mod mock;

use mock::MockServer;
use serde_json::json;

use byron_providers::{
    AnthropicProvider, CompletionRequest, Message, Provider, ProviderConfig, ProviderKind,
    ANTHROPIC_BASE_URL, ANTHROPIC_VERSION,
};

fn provider(server: &MockServer, key: Option<&str>) -> AnthropicProvider {
    AnthropicProvider::new(&server.base_url, "claude-test", key.map(str::to_string))
        .expect("provider construction")
}

fn request() -> CompletionRequest {
    CompletionRequest {
        messages: vec![
            Message {
                role: "system".to_string(),
                content: "You are the continuity checker.".to_string(),
            },
            Message {
                role: "user".to_string(),
                content: "What did Mira know?".to_string(),
            },
            Message {
                role: "assistant".to_string(),
                content: "She knew the tide.".to_string(),
            },
            Message {
                role: "user".to_string(),
                content: "And after that?".to_string(),
            },
        ],
        max_output_tokens: 512,
        temperature: Some(0.25),
    }
}

fn ok_response() -> String {
    json!({
        "id": "msg_test",
        "type": "message",
        "role": "assistant",
        "model": "claude-test-2026",
        "content": [
            {"type": "text", "text": "The harbour "},
            {"type": "text", "text": "was empty."}
        ],
        "usage": {"input_tokens": 17, "output_tokens": 9}
    })
    .to_string()
}

#[tokio::test]
async fn sends_anthropic_headers_system_and_message_turns() {
    let server = MockServer::start(|_| (200, ok_response()));
    let provider = provider(&server, Some("sk-ant-test-key"));

    let response = provider.complete(request()).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let req = &requests[0];
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/v1/messages");
    assert_eq!(req.header("x-api-key"), Some("sk-ant-test-key"));
    assert_eq!(req.header("anthropic-version"), Some(ANTHROPIC_VERSION));
    assert_eq!(req.header("content-type"), Some("application/json"));
    assert!(
        req.header("Authorization").is_none(),
        "Anthropic uses x-api-key, not bearer auth"
    );

    let body = req.json();
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["max_tokens"], 512);
    assert_eq!(body["system"], "You are the continuity checker.");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "system turns are lifted out");
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[2]["role"], "user");
    assert!(messages.iter().all(|message| message["role"] != "system"));

    assert_eq!(response.text, "The harbour was empty.");
    assert_eq!(response.model, "claude-test-2026");
    assert_eq!(response.input_tokens, Some(17));
    assert_eq!(response.output_tokens, Some(9));
}

#[tokio::test]
async fn joins_multiple_system_messages_and_omits_unset_temperature() {
    let server = MockServer::start(|_| (200, ok_response()));
    let provider = provider(&server, None);
    let mut request = request();
    request.messages.insert(
        0,
        Message {
            role: "system".to_string(),
            content: "Second system.".to_string(),
        },
    );
    request.temperature = None;

    provider.complete(request).await.unwrap();

    let req = &server.requests()[0];
    assert_eq!(
        req.json()["system"],
        "Second system.\n\nYou are the continuity checker."
    );
    assert!(req.json().get("temperature").is_none());
    assert!(
        req.header("x-api-key").is_none(),
        "no key means no x-api-key header"
    );
}

#[tokio::test]
async fn maps_auth_rate_limit_and_server_errors_without_body_leaks() {
    for status in [401, 403] {
        let server = MockServer::start(move |_| {
            (status, "{\"error\":\"secret provider detail\"}".to_string())
        });
        let provider = provider(&server, Some("sk-ant-wrong"));
        let rendered = provider
            .complete(request())
            .await
            .unwrap_err()
            .to_string()
            .to_lowercase();
        assert!(rendered.contains("auth"), "{status}: {rendered}");
        assert!(!rendered.contains("secret provider detail"));
        assert!(!rendered.contains("sk-ant-wrong"));
    }

    let limited = MockServer::start(|_| (429, "{\"error\":\"slow down\"}".to_string()));
    let limited_provider = provider(&limited, Some("sk-ant-test"));
    let rendered = limited_provider
        .complete(request())
        .await
        .unwrap_err()
        .to_string()
        .to_lowercase();
    assert!(
        rendered.contains("429") && rendered.contains("rate"),
        "{rendered}"
    );

    let failed = MockServer::start(|_| (500, "top-secret-provider-body".to_string()));
    let failed_provider = provider(&failed, Some("sk-ant-test"));
    let rendered = failed_provider
        .complete(request())
        .await
        .unwrap_err()
        .to_string();
    assert!(rendered.contains("500"));
    assert!(!rendered.contains("top-secret-provider-body"));
}

#[tokio::test]
async fn rejects_empty_or_malformed_content_without_leaking_it() {
    let malformed = MockServer::start(|_| (200, "not json at all".to_string()));
    let malformed_provider = provider(&malformed, None);
    let rendered = malformed_provider
        .complete(request())
        .await
        .unwrap_err()
        .to_string();
    assert!(rendered.contains("malformed"), "{rendered}");
    assert!(!rendered.contains("not json at all"));

    let empty = MockServer::start(|_| (200, json!({"content": []}).to_string()));
    let empty_provider = provider(&empty, None);
    let rendered = empty_provider
        .complete(request())
        .await
        .unwrap_err()
        .to_string();
    assert!(rendered.contains("no content"), "{rendered}");
}

#[test]
fn base_url_defaults_and_context_window_round_trip() {
    assert_eq!(ANTHROPIC_BASE_URL, "https://api.anthropic.com");
    let provider = AnthropicProvider::new("", "claude-test", None)
        .unwrap()
        .with_context_window(200_000);
    assert_eq!(provider.context_window(), Some(200_000));
    let provider = AnthropicProvider::with_default_base("claude-test", None)
        .unwrap()
        .with_context_window(200_000);
    assert_eq!(provider.context_window(), Some(200_000));
    assert_eq!(
        Provider::context_window(&provider, "claude-test"),
        Some(200_000)
    );

    let config = ProviderConfig {
        name: "anthropic".into(),
        kind: ProviderKind::Anthropic,
        base_url: ANTHROPIC_BASE_URL.into(),
        model: "claude-test".into(),
        key_ref: Some("anthropic-key".into()),
        context_window: Some(200_000),
    };
    let value = serde_json::to_value(&config).unwrap();
    assert_eq!(value["kind"], "anthropic");
    assert_eq!(value["context_window"], 200_000);
    assert!(!value.to_string().contains("api-key"));
    let parsed: ProviderConfig = serde_json::from_value(value).unwrap();
    assert_eq!(parsed, config);

    let without = ProviderConfig {
        context_window: None,
        ..config
    };
    assert!(serde_json::to_value(without)
        .unwrap()
        .get("context_window")
        .is_none());
}

#[test]
fn api_key_requires_https_for_non_loopback_base_urls() {
    for base in [
        "http://example.com",
        "http://192.168.1.20:8080",
        "http://127.0.0.2:8080",
    ] {
        let error = AnthropicProvider::new(base, "claude-test", Some("sk-ant-test".into()))
            .unwrap_err()
            .to_string();
        assert!(error.contains("https://"), "{base}: {error}");
    }

    for base in [
        ANTHROPIC_BASE_URL,
        "https://example.com/v1",
        "http://localhost:8080",
        "http://LOCALHOST:8080/v1",
        "http://127.0.0.1:9000",
        "http://[::1]:8080/v1",
    ] {
        assert!(
            AnthropicProvider::new(base, "claude-test", Some("sk-ant-test".into())).is_ok(),
            "{base} should be accepted"
        );
    }

    assert!(
        AnthropicProvider::new("http://example.com", "claude-test", None).is_ok(),
        "a keyless local/proxy endpoint may use http"
    );
    assert!(
        AnthropicProvider::new("http://example.com", "claude-test", Some(String::new())).is_ok(),
        "an empty key is not configured"
    );
}

#[tokio::test]
async fn redirect_does_not_forward_the_api_key_to_another_origin() {
    let target = MockServer::start(|_| (200, ok_response()));
    let redirect = MockServer::start_redirect(format!("{}/messages", target.base_url));
    let provider = AnthropicProvider::new(
        &redirect.base_url,
        "claude-test",
        Some("sk-ant-secret".to_string()),
    )
    .unwrap();

    let error = provider.complete(request()).await.unwrap_err().to_string();
    assert!(error.contains("302"), "{error}");
    assert!(
        target.requests().is_empty(),
        "the redirect must not be followed"
    );
    let requests = redirect.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("x-api-key"), Some("sk-ant-secret"));
}

#[tokio::test]
async fn debug_output_never_contains_the_anthropic_key() {
    let server = MockServer::start(|_| (200, ok_response()));
    let provider = AnthropicProvider::new(
        &server.base_url,
        "claude-test",
        Some("sk-ant-super-secret".to_string()),
    )
    .unwrap();
    let rendered = format!("{provider:?}");
    assert!(!rendered.contains("sk-ant-super-secret"), "{rendered}");
    assert!(rendered.contains("base_url"), "{rendered}");
}

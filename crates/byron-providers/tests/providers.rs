//! Behavior tests for the provider layer.
//!
//! All network behavior runs against a local mock HTTP server — no real
//! model is ever called. Tests pin the OpenAI-compatible wire format, the
//! Authorization handling, error classes (HTTP status, timeouts, empty and
//! malformed responses), embedding ordering and dimensions, and the rule
//! that API keys never surface in Debug output or error text.

mod mock;

use mock::MockServer;
use serde_json::json;

use byron_providers::{
    CompletionRequest, Message, OpenAiCompatibleProvider, Provider, Role, RoleBinding,
    RoleSettings, SamplingParams, OLLAMA_BASE_URL,
};

fn provider(server: &MockServer, key: Option<&str>) -> OpenAiCompatibleProvider {
    OpenAiCompatibleProvider::new(&server.base_url, "test-model", key.map(str::to_string))
        .expect("provider construction")
}

fn request(max_tokens: u32, temperature: Option<f32>) -> CompletionRequest {
    CompletionRequest {
        messages: vec![
            Message {
                role: "system".to_string(),
                content: "You are a drafter.".to_string(),
            },
            Message {
                role: "user".to_string(),
                content: "Write a scene.".to_string(),
            },
        ],
        max_output_tokens: max_tokens,
        temperature,
    }
}

fn chat_response() -> String {
    json!({
        "choices": [{"message": {"role": "assistant", "content": "The night was long."}}],
        "model": "test-model-actual",
        "usage": {"prompt_tokens": 12, "completion_tokens": 34}
    })
    .to_string()
}

#[tokio::test]
async fn complete_sends_openai_wire_format_and_parses_response() {
    let server = MockServer::start(|_| (200, chat_response()));
    let p = provider(&server, Some("sk-test-key-123"));

    let response = p.complete(request(256, Some(0.7))).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let req = &requests[0];
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/v1/chat/completions");
    assert_eq!(req.header("Authorization"), Some("Bearer sk-test-key-123"));

    let body = req.json();
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["max_tokens"], 256);
    let sent_temperature = body["temperature"].as_f64().unwrap();
    assert!(
        (sent_temperature - 0.7).abs() < 1e-6,
        "temperature 0.7 sent, got {sent_temperature}"
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], "You are a drafter.");
    assert_eq!(messages[1]["role"], "user");

    assert_eq!(response.text, "The night was long.");
    assert_eq!(response.model, "test-model-actual");
    assert_eq!(response.input_tokens, Some(12));
    assert_eq!(response.output_tokens, Some(34));
}

#[tokio::test]
async fn complete_omits_temperature_when_unset_and_max_tokens_is_always_sent() {
    let server = MockServer::start(|_| (200, chat_response()));
    let p = provider(&server, None);

    p.complete(request(64, None)).await.unwrap();

    let body = server.requests()[0].json();
    assert_eq!(body["max_tokens"], 64);
    assert!(
        body.get("temperature").is_none(),
        "unset temperature must not be sent"
    );
    assert!(
        server.requests()[0].header("Authorization").is_none(),
        "no key means no Authorization header (local Ollama style)"
    );
}

#[tokio::test]
async fn complete_reports_http_errors_without_leaking_response_bodies() {
    let leaky_body = "HTTP 500 detail: request id=1 top-secret-payload".to_string();
    let server = MockServer::start(move |_| (500, leaky_body.clone()));
    let p = provider(&server, Some("sk-test-key-123"));

    let err = p.complete(request(64, None)).await.unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.contains("500"), "status is reported: {rendered}");
    assert!(
        !rendered.contains("top-secret-payload"),
        "body never leaks: {rendered}"
    );
    assert!(
        !rendered.contains("sk-test-key-123"),
        "key never leaks: {rendered}"
    );
}

#[tokio::test]
async fn complete_flags_authentication_failures() {
    let server = MockServer::start(|_| (401, json!({"error": "bad key"}).to_string()));
    let p = provider(&server, Some("sk-wrong"));

    let err = p.complete(request(64, None)).await.unwrap_err();
    let rendered = err.to_string().to_lowercase();
    assert!(
        rendered.contains("auth"),
        "401 is reported as auth failure: {rendered}"
    );
}

#[tokio::test]
async fn complete_rejects_empty_choices() {
    let server = MockServer::start(|_| (200, json!({"choices": []}).to_string()));
    let p = provider(&server, None);

    let err = p.complete(request(64, None)).await.unwrap_err();
    assert!(err.to_string().contains("no choices"), "{}", err);
}

#[tokio::test]
async fn complete_rejects_malformed_json() {
    let server = MockServer::start(|_| (200, "this is not json".to_string()));
    let p = provider(&server, None);

    let err = p.complete(request(64, None)).await.unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.contains("malformed"), "{rendered}");
    assert!(
        !rendered.contains("not json"),
        "response body never leaks: {rendered}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn complete_times_out_when_the_server_never_responds() {
    let server = MockServer::start_stalling();
    let p = OpenAiCompatibleProvider::new(&server.base_url, "test-model", None)
        .unwrap()
        .with_timeout(std::time::Duration::from_millis(150));

    let err = p.complete(request(64, None)).await.unwrap_err();
    let rendered = err.to_string().to_lowercase();
    assert!(
        rendered.contains("timed out"),
        "timeout is reported: {rendered}"
    );
}

#[tokio::test]
async fn embed_returns_vectors_in_requested_order_and_dimension() {
    let server = MockServer::start(|_| {
        (
            200,
            json!({
                "data": [
                    {"index": 1, "embedding": [4.0, 5.0, 6.0, 7.0]},
                    {"index": 0, "embedding": [0.0, 1.0, 2.0, 3.0]}
                ]
            })
            .to_string(),
        )
    });
    let p = provider(&server, None);

    let vectors = p
        .embed(&["first".to_string(), "second".to_string()])
        .await
        .unwrap();

    assert_eq!(vectors.len(), 2);
    assert_eq!(
        vectors[0],
        vec![0.0, 1.0, 2.0, 3.0],
        "ordered by index, not arrival"
    );
    assert_eq!(vectors[1], vec![4.0, 5.0, 6.0, 7.0]);

    let body = server.requests()[0].json();
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["input"], json!(["first", "second"]));
    assert_eq!(server.requests()[0].path, "/v1/embeddings");
}

#[tokio::test]
async fn embed_uses_the_dedicated_embedding_model_when_configured() {
    let server = MockServer::start(|_| {
        (
            200,
            json!({"data": [{"index": 0, "embedding": [1.0, 2.0]}]}).to_string(),
        )
    });
    let p = provider(&server, None).with_embedding_model("text-embedder-v1");

    p.embed(&["hello".to_string()]).await.unwrap();

    let body = server.requests()[0].json();
    assert_eq!(body["model"], "text-embedder-v1");
}

#[tokio::test]
async fn embed_rejects_inconsistent_dimensions() {
    let server = MockServer::start(|_| {
        (
            200,
            json!({
                "data": [
                    {"index": 0, "embedding": [1.0, 2.0]},
                    {"index": 1, "embedding": [1.0, 2.0, 3.0]}
                ]
            })
            .to_string(),
        )
    });
    let p = provider(&server, None);

    let err = p
        .embed(&["a".to_string(), "b".to_string()])
        .await
        .unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.contains("dimension"), "{rendered}");
}

#[tokio::test]
async fn embed_with_no_texts_makes_no_request() {
    let server = MockServer::start(|_| (200, json!({"data": []}).to_string()));
    let p = provider(&server, None);

    let vectors = p.embed(&[]).await.unwrap();
    assert!(vectors.is_empty());
    assert!(server.requests().is_empty(), "no HTTP call for empty input");
}

#[tokio::test]
async fn ollama_adapter_reuses_the_compatible_wire_format_without_auth() {
    assert_eq!(OLLAMA_BASE_URL, "http://localhost:11434/v1");

    let server = MockServer::start(|_| (200, chat_response()));
    let p = OpenAiCompatibleProvider::new(&server.base_url, "llama3.2", None).unwrap();

    let response = p.complete(request(128, None)).await.unwrap();
    assert_eq!(response.text, "The night was long.");
    assert!(server.requests()[0].header("Authorization").is_none());
}

#[test]
fn base_url_validation_rejects_non_http_schemes() {
    assert!(OpenAiCompatibleProvider::new("ftp://example.com", "m", None).is_err());
    assert!(OpenAiCompatibleProvider::new("", "m", None).is_err());
    assert!(OpenAiCompatibleProvider::new("example.com", "m", None).is_err());
}

#[test]
fn malformed_base_urls_are_rejected() {
    for bad in [
        "http://",
        "https:///",
        "http:////",
        "http://exa mple.com/v1",
        "http://host:not-a-port/v1",
    ] {
        let err = OpenAiCompatibleProvider::new(bad, "m", None)
            .err()
            .unwrap_or_else(|| panic!("'{bad}' must be rejected"));
        let rendered = format!("{err:#}");
        assert!(
            !rendered.contains(bad),
            "error must not echo the offending input: {rendered}"
        );
    }
}

#[test]
fn base_url_with_embedded_userinfo_is_rejected_without_echo() {
    for bad in [
        "http://user:secret-pw@example.com/v1",
        "http://apikey123@example.com/v1",
        "https://admin:hunter2@localhost:8080/v1",
    ] {
        let err = OpenAiCompatibleProvider::new(bad, "m", None)
            .err()
            .unwrap_or_else(|| panic!("'{bad}' must be rejected"));
        let rendered = format!("{err:#}");
        assert!(
            !rendered.contains("secret-pw"),
            "userinfo must never leak: {rendered}"
        );
        assert!(
            !rendered.contains("apikey123"),
            "userinfo must never leak: {rendered}"
        );
        assert!(
            !rendered.contains("hunter2"),
            "password must never leak: {rendered}"
        );
        assert!(
            !rendered.contains(bad),
            "error must not echo the offending input: {rendered}"
        );
    }
}

#[test]
fn base_url_with_query_or_fragment_is_rejected() {
    for bad in [
        "http://example.com/v1?api_key=abc123",
        "http://example.com/v1#private-fragment",
        "https://example.com/v1?token=top&other=1",
    ] {
        let err = OpenAiCompatibleProvider::new(bad, "m", None)
            .err()
            .unwrap_or_else(|| panic!("'{bad}' must be rejected"));
        let rendered = format!("{err:#}");
        assert!(
            !rendered.contains("abc123") && !rendered.contains("api_key=abc123"),
            "query must never leak: {rendered}"
        );
        assert!(
            !rendered.contains("private-fragment") && !rendered.contains("top&other"),
            "query/fragment must never leak: {rendered}"
        );
        assert!(
            !rendered.contains(bad),
            "error must not echo the offending input: {rendered}"
        );
    }
}

#[test]
fn unicode_and_ipv6_hosts_are_accepted() {
    OpenAiCompatibleProvider::new("http://[::1]:11434/v1", "m", None).expect("IPv6 loopback host");
    OpenAiCompatibleProvider::new("http://127.0.0.1:8080/v1", "m", None)
        .expect("IPv4 host with port");
    OpenAiCompatibleProvider::new("http://héllo.example/v1", "m", None)
        .expect("internationalized host");
}

#[test]
fn valid_base_urls_tolerate_paths_whitespace_and_trailing_slashes() {
    OpenAiCompatibleProvider::new("  http://example.com/v1/  ", "m", None)
        .expect("surrounding whitespace and trailing slash");
    OpenAiCompatibleProvider::new("http://example.com", "m", None).expect("bare host");
    OpenAiCompatibleProvider::new("https://api.example.com/v2/", "m", None).expect("custom path");
}

#[tokio::test]
async fn debug_output_never_contains_the_api_key() {
    let server = MockServer::start(|_| (200, chat_response()));
    let p = provider(&server, Some("sk-super-secret-value"));

    let rendered = format!("{p:?}");
    assert!(!rendered.contains("sk-super-secret-value"), "{rendered}");
    assert!(
        rendered.contains("base_url"),
        "debug still names useful fields: {rendered}"
    );
}

#[test]
fn roles_and_bindings_roundtrip_in_snake_case_without_key_values() {
    let binding = RoleBinding {
        role: Role::Drafter,
        provider: "local-ollama".to_string(),
        model: "llama3.2:latest".to_string(),
        budget_tokens: 4096,
        params: SamplingParams {
            temperature: Some(0.8),
            top_p: None,
        },
    };
    let settings = RoleSettings {
        providers: Default::default(),
        bindings: serde_json::from_value(json!({
            "drafter": {
                "role": "drafter",
                "provider": "local-ollama",
                "model": "llama3.2:latest",
                "budget_tokens": 4096,
                "params": {"temperature": 0.8}
            }
        }))
        .unwrap(),
    };

    let rendered = serde_json::to_string(&settings).unwrap();
    assert!(
        rendered.contains("\"drafter\""),
        "snake_case role: {rendered}"
    );
    assert!(
        !rendered.contains("api_key"),
        "settings never carry key values: {rendered}"
    );

    let parsed: RoleSettings = serde_json::from_str(&rendered).unwrap();
    assert_eq!(parsed.bindings.get(&Role::Drafter), Some(&binding));
}

#[test]
fn all_roles_serialize_to_snake_case() {
    for (role, name) in [
        (Role::Planner, "planner"),
        (Role::Drafter, "drafter"),
        (Role::Critic, "critic"),
        (Role::Checker, "checker"),
        (Role::Extractor, "extractor"),
        (Role::Ask, "ask"),
        (Role::Embedder, "embedder"),
    ] {
        assert_eq!(serde_json::to_value(role).unwrap(), json!(name));
        let parsed: Role = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(parsed, role);
    }
}

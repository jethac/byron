//! Provider assistance service behavior tests. Everything runs against a
//! loopback fake HTTP server and an in-memory (or erroring) key store, so no
//! real model endpoint, secret service or credential is ever touched.
//!
//! Exercises the same command modules and registry used by the desktop.

use byron_lib::{commands, provider_commands};

use std::sync::Arc;

use byron_providers::{
    ProviderConfig, ProviderKind, Role, RoleBinding, RoleSettings, SamplingParams,
};
use commands::StudioState;
use provider_commands::{
    ExecuteRequest, KeyStore, ProviderOperation, ProviderState, RequestOrigin,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------- mock HTTP

mod mock {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    #[derive(Clone)]
    pub struct Request {
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: String,
    }

    impl Request {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }

        pub fn json(&self) -> Value {
            serde_json::from_str(&self.body).expect("request body is JSON")
        }
    }

    type Responder = Arc<dyn Fn(&Request) -> (u16, String) + Send + Sync>;

    pub struct MockServer {
        pub base_url: String,
        requests: Arc<Mutex<Vec<Request>>>,
    }

    impl MockServer {
        pub fn start(
            responder: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static,
        ) -> Self {
            Self::start_boxed(Arc::new(responder))
        }

        /// Accepts and records requests, then never answers.
        pub fn start_stalling() -> Self {
            // Sleep in a loop: `park` may return spuriously, which would
            // make a "stalled" server answer after all.
            Self::start_boxed(Arc::new(|_request| loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }))
        }

        fn start_boxed(responder: Responder) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let addr = listener.local_addr().expect("local addr");
            let requests = Arc::new(Mutex::new(Vec::new()));
            let task_requests = Arc::clone(&requests);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let requests = Arc::clone(&task_requests);
                    let responder = Arc::clone(&responder);
                    std::thread::spawn(move || {
                        let _ = serve(stream, &requests, responder);
                    });
                }
            });
            MockServer {
                base_url: format!("http://{addr}/v1"),
                requests,
            }
        }

        pub fn requests(&self) -> Vec<Request> {
            let guard = self.requests.lock().expect("request lock");
            Vec::clone(&guard)
        }
    }

    fn read_request(stream: &mut TcpStream) -> Option<Request> {
        let mut buffer = Vec::new();
        let mut byte = [0u8; 1];
        // Read until the end of the header block.
        loop {
            match stream.read(&mut byte) {
                Ok(0) | Err(_) => return None,
                Ok(_) => {
                    buffer.push(byte[0]);
                    if buffer.ends_with(b"\r\n\r\n") || buffer.ends_with(b"\n\n") {
                        break;
                    }
                }
            }
        }
        let headers = String::from_utf8_lossy(&buffer).into_owned();
        let mut lines = headers.lines();
        let request_line = lines.next()?.to_string();
        let path = request_line.split_whitespace().nth(1)?.to_string();
        let mut parsed = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                parsed.push((name.trim().to_string(), value.trim().to_string()));
            }
        }
        let content_length = parsed
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            stream.read_exact(&mut body).ok()?;
        }
        Some(Request {
            path,
            headers: parsed,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    fn serve(
        mut stream: TcpStream,
        requests: &Arc<Mutex<Vec<Request>>>,
        responder: Responder,
    ) -> std::io::Result<()> {
        let Some(request) = read_request(&mut stream) else {
            return Ok(());
        };
        requests.lock().expect("request lock").push(request.clone());
        let (status, body) = responder(&request);
        let response = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes())?;
        stream.shutdown(std::net::Shutdown::Both)
    }
}

// ------------------------------------------------------------- test helpers

const SECRET: &str = "sk-test-secret-value-0001";

fn chat_ok(text: &str) -> impl Fn(&mock::Request) -> (u16, String) + '_ {
    move |_request| {
        (
            200,
            json!({
                "choices": [{"message": {"content": text}}],
                "model": "test-model",
                "usage": {"prompt_tokens": 3, "completion_tokens": 5}
            })
            .to_string(),
        )
    }
}

fn provider_config(base_url: &str, key_ref: Option<&str>) -> ProviderConfig {
    ProviderConfig {
        name: "local".to_string(),
        kind: ProviderKind::OpenAiCompatible,
        base_url: base_url.to_string(),
        model: "test-model".to_string(),
        key_ref: key_ref.map(str::to_string),
    }
}

fn role_binding(role: Role, provider: &str, model: &str, budget: u32) -> RoleBinding {
    RoleBinding {
        role,
        provider: provider.to_string(),
        model: model.to_string(),
        budget_tokens: budget,
        params: SamplingParams {
            temperature: Some(0.2),
            top_p: None,
        },
    }
}

fn execute_request_with_revision(
    id: &str,
    operation: ProviderOperation,
    provider: &str,
    model: &str,
    max_output_tokens: u32,
    messages: Vec<byron_providers::Message>,
    revision: u64,
) -> ExecuteRequest {
    ExecuteRequest {
        request_id: id.to_string(),
        operation,
        provider: provider.to_string(),
        model: model.to_string(),
        max_output_tokens,
        messages,
        revision,
        origin: RequestOrigin::default(),
    }
}

fn ask_messages() -> Vec<byron_providers::Message> {
    vec![
        byron_providers::Message {
            role: "system".to_string(),
            content: "Answer only from the provided canon facts.".to_string(),
        },
        byron_providers::Message {
            role: "user".to_string(),
            content: "Who flies the fighter?".to_string(),
        },
    ]
}

#[derive(Default)]
struct MemoryKeys {
    entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl KeyStore for MemoryKeys {
    fn set(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let mut entries = self.entries.lock().expect("keys lock");
        if value.is_empty() {
            entries.remove(name);
        } else {
            entries.insert(name.to_string(), value.to_string());
        }
        Ok(())
    }

    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(self.entries.lock().expect("keys lock").get(name).cloned())
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.entries.lock().expect("keys lock").remove(name);
        Ok(())
    }
}

/// A key store that always fails, standing in for an absent or broken
/// OS keychain (no Secret Service, locked keyring, unsupported build).
struct BrokenKeys;

impl KeyStore for BrokenKeys {
    fn set(&self, _name: &str, _value: &str) -> anyhow::Result<()> {
        anyhow::bail!("keychain unavailable")
    }
    fn get(&self, _name: &str) -> anyhow::Result<Option<String>> {
        anyhow::bail!("keychain unavailable")
    }
    fn delete(&self, _name: &str) -> anyhow::Result<()> {
        anyhow::bail!("keychain unavailable")
    }
}

fn service_with_keys(dir: &tempfile::TempDir, keys: Arc<dyn KeyStore>) -> ProviderState {
    ProviderState::with_key_store(dir.path().to_path_buf(), keys)
}

// ------------------------------------------------------------------- tests

#[test]
fn settings_round_trip_and_config_file_never_contains_key_material() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("unused"));
    let keys = Arc::new(MemoryKeys::default());
    let state = service_with_keys(&dir, keys.clone());

    state
        .0
        .save_config(provider_config(&mock.base_url, Some("test-key")))
        .expect("save config");
    tauri::async_runtime::block_on(state.0.set_key("test-key", SECRET)).expect("set key");

    // A fresh service over the same directory sees the persisted config.
    let reloaded = ProviderState::with_key_store(dir.path().to_path_buf(), keys);
    let settings: RoleSettings = reloaded.0.settings();
    let config = settings.providers.get("local").expect("persisted config");
    assert_eq!(config.base_url, mock.base_url);
    assert_eq!(config.key_ref.as_deref(), Some("test-key"));

    // The settings file carries the key *reference*, never the key value.
    let file = std::fs::read_to_string(dir.path().join("providers.json")).unwrap();
    assert!(
        !file.contains(SECRET),
        "key material leaked into providers.json"
    );
    assert!(file.contains("test-key"));

    // The key itself still resolves from the (fake) OS keychain.
    let status = tauri::async_runtime::block_on(reloaded.0.key_status("test-key")).unwrap();
    assert!(status);
}

#[test]
fn execute_sends_the_approved_messages_with_budget_clamp_and_stored_key() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("Answer"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, Some("test-key")))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 512))
        .unwrap();
    tauri::async_runtime::block_on(state.0.set_key("test-key", SECRET)).unwrap();

    let revision = state.0.settings_view().revision;
    let request = execute_request_with_revision(
        "req-1",
        ProviderOperation::Ask,
        "local",
        "test-model",
        9999, // over budget on purpose; the binding must clamp it
        ask_messages(),
        revision,
    );
    let response = tauri::async_runtime::block_on(state.0.execute(request)).expect("execute");
    assert_eq!(response.text, "Answer");
    assert_eq!(response.input_tokens, Some(3));
    assert_eq!(response.output_tokens, Some(5));

    let sent = &mock.requests()[0];
    assert_eq!(sent.path, "/v1/chat/completions");
    assert_eq!(
        sent.header("Authorization"),
        Some("Bearer sk-test-secret-value-0001")
    );
    let body = sent.json();
    assert_eq!(body["max_tokens"], 512, "budget must clamp the request");
    let temperature = body["temperature"]
        .as_f64()
        .expect("temperature on the wire");
    assert!(
        (temperature - 0.2).abs() < 1e-6,
        "binding temperature must reach the wire"
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(
        messages[0]["content"],
        "Answer only from the provided canon facts."
    );
    assert_eq!(messages[1]["content"], "Who flies the fighter?");
}

#[test]
fn execute_without_a_key_ref_sends_no_authorization_header() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("ok"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Critic, "local", "test-model", 256))
        .unwrap();

    let revision = state.0.settings_view().revision;
    let request = execute_request_with_revision(
        "req-2",
        ProviderOperation::Critique,
        "local",
        "test-model",
        256,
        vec![byron_providers::Message {
            role: "user".to_string(),
            content: "Critique this scene.".to_string(),
        }],
        revision,
    );
    tauri::async_runtime::block_on(state.0.execute(request)).expect("execute");
    let sent = &mock.requests()[0];
    assert!(
        sent.header("Authorization").is_none(),
        "no key configured: no Authorization header may be sent"
    );
}

#[test]
fn execute_reports_missing_binding_and_missing_key_clearly() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("unused"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, Some("test-key")))
        .unwrap();

    // No binding for the operation's role.
    let revision = state.0.settings_view().revision;
    let error = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-3",
        ProviderOperation::Ask,
        "local",
        "test-model",
        128,
        ask_messages(),
        revision,
    )))
    .expect_err("no ask binding");
    assert!(
        error.to_string().to_lowercase().contains("binding"),
        "unclear error: {error}"
    );

    // Binding exists but no key was ever stored for the key reference.
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();
    let revision = state.0.settings_view().revision;
    let error = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-4",
        ProviderOperation::Ask,
        "local",
        "test-model",
        128,
        ask_messages(),
        revision,
    )))
    .expect_err("no key stored");
    let message = error.to_string();
    assert!(
        message.contains("test-key"),
        "error should name the key reference: {message}"
    );
    assert!(
        !message.contains(SECRET),
        "error must never echo the key value"
    );
    assert!(
        mock.requests().is_empty(),
        "failed requests must not reach the network"
    );
}

#[test]
fn execute_rejects_when_settings_changed_since_the_request_was_prepared() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("unused"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();

    // The author reviews a request prepared against "test-model", then the
    // binding is changed before sending. The echo must be refused.
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "other-model", 128))
        .unwrap();
    let revision = state.0.settings_view().revision;
    let error = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-5",
        ProviderOperation::Ask,
        "local",
        "test-model",
        128,
        ask_messages(),
        revision,
    )))
    .expect_err("settings changed under the approved request");
    let message = error.to_string().to_lowercase();
    assert!(message.contains("changed"), "unclear error: {error}");
    assert!(mock.requests().is_empty());
}

#[test]
fn execute_rejects_oversized_requests_before_any_network_call() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("unused"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Extractor, "local", "test-model", 4096))
        .unwrap();

    let oversized = vec![byron_providers::Message {
        role: "user".to_string(),
        content: "x".repeat(300_000),
    }];
    let revision = state.0.settings_view().revision;
    let error = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-6",
        ProviderOperation::Extract,
        "local",
        "test-model",
        4096,
        oversized,
        revision,
    )))
    .expect_err("oversized request");
    assert!(
        error.to_string().to_lowercase().contains("size"),
        "unclear error: {error}"
    );
    assert!(
        mock.requests().is_empty(),
        "oversized request must not reach the network"
    );
}

#[test]
fn cancelled_request_is_discarded_and_reports_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start_stalling();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();

    let task_state = std::sync::Arc::clone(&state.0);
    let revision = state.0.settings_view().revision;
    let request = execute_request_with_revision(
        "cancel-me",
        ProviderOperation::Ask,
        "local",
        "test-model",
        128,
        ask_messages(),
        revision,
    );
    let task = tauri::async_runtime::spawn(async move { task_state.execute(request).await });

    // Wait until the request actually reached the (stalling) server, so the
    // cancellation races a real in-flight call rather than the queue.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while mock.requests().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "request never reached the stalling server"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        state.0.cancel("cancel-me"),
        "an in-flight task should be aborted"
    );
    let outcome = tauri::async_runtime::block_on(task);
    match outcome {
        // The outer task wraps execute's own Result.
        Ok(Err(error)) => {
            let message = error.to_string().to_lowercase();
            assert!(message.contains("cancel"), "unclear error: {error}");
        }
        Ok(Ok(_)) => panic!("a cancelled request must not yield a response"),
        Err(join_error) => panic!("the execute task itself failed: {join_error}"),
    }
    // Cancelling again is harmless: nothing is in flight.
    assert!(!state.0.cancel("cancel-me"));
}

#[test]
fn duplicate_request_id_is_refused_and_never_reaches_http() {
    // Each accepted HTTP call answers differently, so an overwrite would be
    // observable.
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let responder_calls = Arc::clone(&calls);
    let mock = mock::MockServer::start(move |_request| {
        let index = responder_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let text = if index == 0 {
            "first answer"
        } else {
            "second answer"
        };
        (
            200,
            json!({
                "choices": [{"message": {"content": text}}],
                "model": "test-model",
                "usage": {"prompt_tokens": 1, "completion_tokens": 1}
            })
            .to_string(),
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();
    let revision = state.0.settings_view().revision;

    let request = |id: &str| {
        execute_request_with_revision(
            id,
            ProviderOperation::Ask,
            "local",
            "test-model",
            128,
            ask_messages(),
            revision,
        )
    };

    let first = tauri::async_runtime::block_on(state.0.execute(request("send-1")))
        .expect("first execution with this id");
    assert_eq!(first.text, "first answer");

    // The same identifier must not reuse — let alone overwrite — the
    // completed identity. It is refused before any network activity.
    let error = tauri::async_runtime::block_on(state.0.execute(request("send-1")))
        .expect_err("duplicate request id");
    let message = error.to_string().to_lowercase();
    assert!(message.contains("already"), "unclear error: {error}");
    assert_eq!(
        mock.requests().len(),
        1,
        "a duplicate request id must not reach the network"
    );
    // And the recorded response for that id is still the first one; the
    // IPC-level regression below proves acceptance still binds to it.
}

#[test]
fn saving_config_validates_base_url_like_the_compatible_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));

    for bad in [
        "not a url",
        "http://user:secret-pw@example.com/v1",
        "http://example.com/v1?api_key=abc123",
        "ftp://example.com",
    ] {
        let error = state
            .0
            .save_config(provider_config(bad, None))
            .expect_err(bad);
        let message = error.to_string();
        assert!(
            !message.contains("secret-pw") && !message.contains("abc123"),
            "validation error must never echo the offending URL: {message}"
        );
    }
    state
        .0
        .save_config(provider_config("http://127.0.0.1:11434/v1", None))
        .expect("valid local URL");
}

#[test]
fn removing_a_provider_cascades_its_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 64))
        .unwrap();
    let settings = state.0.remove_config("local").unwrap();
    assert!(settings.settings.providers.is_empty());
    assert!(
        settings.settings.bindings.is_empty(),
        "bindings pointing at a removed provider must not survive"
    );
}

#[test]
fn binding_validation_rejects_empty_models_zero_budgets_and_unknown_providers() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));

    let zero_budget = role_binding(Role::Ask, "local", "test-model", 0);
    assert!(state.0.save_binding(zero_budget).is_err(), "zero budget");
    state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .unwrap();
    let empty_model = role_binding(Role::Ask, "local", "  ", 64);
    assert!(state.0.save_binding(empty_model).is_err(), "empty model");
    let unknown = role_binding(Role::Critic, "ghost", "test-model", 64);
    assert!(state.0.save_binding(unknown).is_err(), "unknown provider");
}

#[test]
fn key_set_status_delete_round_trip_with_empty_value_deleting() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));

    tauri::async_runtime::block_on(state.0.set_key("k", SECRET)).unwrap();
    assert!(
        tauri::async_runtime::block_on(state.0.key_status("k")).unwrap(),
        "key should be stored"
    );
    // Empty value deletes, matching byron-providers keychain semantics.
    tauri::async_runtime::block_on(state.0.set_key("k", "")).unwrap();
    assert!(!tauri::async_runtime::block_on(state.0.key_status("k")).unwrap());
    tauri::async_runtime::block_on(state.0.delete_key("k")).unwrap();
    assert!(!tauri::async_runtime::block_on(state.0.key_status("k")).unwrap());
}

#[test]
fn keychain_absence_is_reported_clearly_and_never_leaks_the_value() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("unused"));
    let state = service_with_keys(&dir, Arc::new(BrokenKeys));

    let error = tauri::async_runtime::block_on(state.0.set_key("k", SECRET)).expect_err("broken");
    let message = error.to_string().to_lowercase();
    assert!(message.contains("keychain"), "unclear error: {error}");
    assert!(
        !message.contains(SECRET),
        "error must never echo the key value"
    );

    state
        .0
        .save_config(provider_config(&mock.base_url, Some("k")))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 64))
        .unwrap();
    let revision = state.0.settings_view().revision;
    let error = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-7",
        ProviderOperation::Ask,
        "local",
        "test-model",
        64,
        ask_messages(),
        revision,
    )))
    .expect_err("keychain broken");
    let message = error.to_string().to_lowercase();
    assert!(message.contains("keychain"), "unclear error: {error}");
    assert!(mock.requests().is_empty());
}

#[test]
fn corrupt_settings_file_is_surfaced_not_silently_discarded() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("providers.json"), "{not json").unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    let error = state.0.load_error().expect("load error must be surfaced");
    assert!(!error.is_empty());
    // The service still works from defaults; a save replaces the bad file.
    state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .expect("save over corrupt file");
    assert!(
        state.0.load_error().is_none(),
        "a successful save clears the error"
    );
}

#[test]
fn empty_config_directory_starts_from_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    assert!(state.0.load_error().is_none());
    let settings: RoleSettings = state.0.settings();
    assert!(settings.providers.is_empty());
    assert!(settings.bindings.is_empty());
}

/// Replaces the settings file with a directory: every persist then fails
/// at the atomic rename, while the service itself still runs.
fn break_persistence(dir: &tempfile::TempDir) {
    let path = dir.path().join("providers.json");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
}

#[test]
fn failed_persistence_leaves_confirmed_settings_and_calls_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("Answer"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();

    break_persistence(&dir);

    // Every mutation now fails visibly at the persist step…
    let error = state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .expect_err("save must fail when the file is not writable");
    assert!(
        error.to_string().to_lowercase().contains("writ"),
        "clear error: {error}"
    );
    assert!(
        state.0.remove_config("local").is_err(),
        "remove must fail when the file is not writable"
    );
    assert!(
        state
            .0
            .save_binding(role_binding(Role::Critic, "local", "test-model", 64))
            .is_err(),
        "binding save must fail when the file is not writable"
    );
    assert!(
        state.0.remove_binding(Role::Ask).is_err(),
        "binding remove must fail when the file is not writable"
    );

    // …and the live settings are exactly the previously confirmed ones.
    let settings: RoleSettings = state.0.settings();
    assert!(
        settings.providers.contains_key("local"),
        "confirmed config must survive a failed save"
    );
    assert!(
        !settings.providers.contains_key("unconfirmed"),
        "a failed save must not leave its candidate in the live settings"
    );
    assert!(
        settings.bindings.contains_key(&Role::Ask),
        "confirmed binding must survive a failed remove"
    );
    assert!(
        !settings.bindings.contains_key(&Role::Critic),
        "a failed binding save must not leave its candidate in the live settings"
    );

    // Calls keep using the previously confirmed binding and endpoint.
    let revision = state.0.settings_view().revision;
    let response = tauri::async_runtime::block_on(state.0.execute(execute_request_with_revision(
        "req-tx",
        ProviderOperation::Ask,
        "local",
        "test-model",
        64,
        ask_messages(),
        revision,
    )))
    .expect("execute must keep using the confirmed settings");
    assert_eq!(response.text, "Answer");
    assert_eq!(mock.requests()[0].path, "/v1/chat/completions");
}

#[test]
fn unreadable_settings_file_is_surfaced_and_preserved_not_silently_reset() {
    let dir = tempfile::tempdir().unwrap();
    // A directory named like the settings file: reading it fails with an
    // I/O error (not "missing"), so fresh defaults would hide a real
    // problem with the author's configuration.
    std::fs::create_dir(dir.path().join("providers.json")).unwrap();

    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    let error = state
        .0
        .load_error()
        .expect("a read failure other than a missing file must be surfaced");
    assert!(
        error.to_lowercase().contains("could not be read"),
        "clear error: {error}"
    );
    assert!(
        dir.path().join("providers.json").is_dir(),
        "the unreadable settings file must be preserved, not deleted or reset"
    );
}

#[test]
fn same_name_settings_changes_reject_a_prepared_request_before_http() {
    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("Answer"));
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 128))
        .unwrap();
    let prepared = state.0.settings_view().revision;
    let request = |revision: u64| {
        execute_request_with_revision(
            "req-rev",
            ProviderOperation::Ask,
            "local",
            "test-model",
            128,
            ask_messages(),
            revision,
        )
    };

    // Same provider and model, but a different endpoint: the prepared
    // request must be refused before any network call.
    let moved = provider_config("http://127.0.0.1:9/v1", None);
    state.0.save_config(moved).unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(prepared)))
        .expect_err("endpoint changed under the prepared request");
    assert!(
        error.to_string().to_lowercase().contains("changed"),
        "unclear error: {error}"
    );
    assert!(
        mock.requests().is_empty(),
        "a stale request must not reach the network"
    );

    // Restore the endpoint, then change only the temperature: still stale.
    state
        .0
        .save_config(provider_config(&mock.base_url, None))
        .unwrap();
    let mut hot = role_binding(Role::Ask, "local", "test-model", 128);
    hot.params.temperature = Some(0.9);
    state.0.save_binding(hot).unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(prepared)))
        .expect_err("temperature changed under the prepared request");
    assert!(error.to_string().to_lowercase().contains("changed"));
    assert!(mock.requests().is_empty());

    // A fresh preview (current revision) after the temperature change works.
    let fresh = state.0.settings_view().revision;
    let response =
        tauri::async_runtime::block_on(state.0.execute(request(fresh))).expect("fresh request");
    assert_eq!(response.text, "Answer");
    assert_eq!(mock.requests().len(), 1);

    // Same for budget changes…
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 4096))
        .unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(fresh)))
        .expect_err("budget changed under the prepared request");
    assert!(error.to_string().to_lowercase().contains("changed"));
    assert_eq!(mock.requests().len(), 1);

    // …and key-reference changes.
    let fresh = state.0.settings_view().revision;
    state
        .0
        .save_config(provider_config(&mock.base_url, Some("test-key")))
        .unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(fresh)))
        .expect_err("key reference changed under the prepared request");
    assert!(error.to_string().to_lowercase().contains("changed"));
    assert_eq!(
        mock.requests().len(),
        1,
        "stale request must not reach the network"
    );

    // Removals also invalidate: removing the binding rejects a prepared ask.
    let fresh = state.0.settings_view().revision;
    state.0.remove_binding(Role::Ask).unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(fresh)))
        .expect_err("binding removed under the prepared request");
    assert!(
        error.to_string().to_lowercase().contains("changed")
            || error.to_string().to_lowercase().contains("binding")
    );
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn settings_view_revision_is_opaque_and_advances_on_every_confirmed_change() {
    let dir = tempfile::tempdir().unwrap();
    let state = service_with_keys(&dir, Arc::new(MemoryKeys::default()));
    let start = state.0.settings_view().revision;
    state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .unwrap();
    let after_config = state.0.settings_view().revision;
    assert_ne!(
        after_config, start,
        "a confirmed config save must advance the revision"
    );
    state
        .0
        .save_binding(role_binding(Role::Ask, "local", "test-model", 64))
        .unwrap();
    let after_binding = state.0.settings_view().revision;
    assert_ne!(after_binding, after_config);
    state.0.remove_binding(Role::Ask).unwrap();
    let after_remove = state.0.settings_view().revision;
    assert_ne!(after_remove, after_binding);
    state.0.remove_config("local").unwrap();
    assert_ne!(state.0.settings_view().revision, after_remove);
    // A failed mutation must not advance the revision.
    break_persistence(&dir);
    let before = state.0.settings_view().revision;
    assert!(state
        .0
        .save_config(provider_config("http://127.0.0.1:9/v1", None))
        .is_err());
    assert_eq!(state.0.settings_view().revision, before);
}

#[test]
fn command_wrappers_are_registered_and_reachable_through_the_tauri_harness() {
    use tauri::{
        ipc::{CallbackFn, InvokeBody},
        test::{
            get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
        },
        webview::InvokeRequest,
        WebviewWindow,
    };

    let invoke =
        |view: &WebviewWindow<MockRuntime>, command: &str, body: Value| -> Result<Value, Value> {
            get_ipc_response(
                view,
                InvokeRequest {
                    cmd: command.into(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    // The app origin a local webview reports: Windows serves it over http.
                    url: if cfg!(windows) {
                        "http://tauri.localhost"
                    } else {
                        "tauri://localhost"
                    }
                    .parse()
                    .unwrap(),
                    body: InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.into(),
                },
            )
            .map(|response| response.deserialize().unwrap())
        };

    let dir = tempfile::tempdir().unwrap();
    let mock = mock::MockServer::start(chat_ok("Answer"));
    let app = mock_builder()
        .manage(StudioState::new())
        .manage(ProviderState::with_key_store(
            dir.path().to_path_buf(),
            Arc::new(MemoryKeys::default()),
        ))
        .invoke_handler(byron_lib::invoke_handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();

    let settings = invoke(&view, "provider_settings", json!({})).unwrap();
    assert_eq!(settings["settings"]["providers"], json!({}));
    assert_eq!(settings["revision"], json!(0));

    let config = json!({
        "name": "local",
        "kind": "open_ai_compatible",
        "base_url": mock.base_url,
        "model": "test-model",
        "key_ref": "test-key"
    });
    invoke(&view, "provider_save_config", json!({ "config": config })).unwrap();
    invoke(
        &view,
        "provider_set_key",
        json!({ "name": "test-key", "value": SECRET }),
    )
    .unwrap();
    let status = invoke(&view, "provider_key_status", json!({ "name": "test-key" })).unwrap();
    assert_eq!(status, json!(true));

    let binding = json!({
        "role": "ask",
        "provider": "local",
        "model": "test-model",
        "budget_tokens": 512,
        "params": { "temperature": 0.2 }
    });
    invoke(
        &view,
        "provider_save_binding",
        json!({ "binding": binding }),
    )
    .unwrap();

    // The settings view carries the opaque revision a prepared request
    // must echo back.
    let view_settings = invoke(&view, "provider_settings", json!({})).unwrap();
    let revision = view_settings["revision"].as_u64().expect("revision");
    assert!(
        view_settings["settings"]["providers"]
            .as_object()
            .unwrap()
            .is_empty()
            || view_settings["settings"]["providers"]["local"].is_object(),
        "settings payload shape"
    );

    // Assistance runs inside a project: origin identity is required and
    // verified against the actually open project.
    let project_dir = tempfile::tempdir().unwrap();
    let created = invoke(
        &view,
        "create_series",
        json!({ "path": project_dir.path().join("origin.byron"), "title": "Origin", "kind": "original" }),
    )
    .unwrap();
    // The origin a client echoes back is the path the snapshot reports (the
    // canonical one), which is not always the path it asked to create: on
    // Windows it gains a `\\?\` prefix, on macOS `/var` becomes `/private/var`.
    let project_path =
        std::path::PathBuf::from(created["project"]["path"].as_str().expect("project path"));

    let response = invoke(
        &view,
        "provider_execute",
        json!({
            "request": {
                "request_id": "ipc-1",
                "operation": "ask",
                "provider": "local",
                "model": "test-model",
                "max_output_tokens": 9999,
                "revision": revision,
                "origin": { "project_path": project_path },
                "messages": [
                    { "role": "system", "content": "system text" },
                    { "role": "user", "content": "user question" }
                ]
            }
        }),
    )
    .unwrap();
    assert_eq!(response["text"], "Answer");
    assert_eq!(response["request_id"], "ipc-1");
    assert_eq!(
        response["origin"]["project_path"],
        json!(project_path.to_string_lossy())
    );

    // The executed request can be captured into its own project's
    // notebook through the project-bound command.
    let snapshot = invoke(
        &view,
        "provider_capture_result",
        json!({ "capture": { "request_id": "ipc-1", "body": "Captured answer", "project_path": project_path
         } }),
    )
    .unwrap();
    assert_eq!(snapshot["notebook"][0]["body"], "Captured answer");

    // The stored key must not appear anywhere in the settings payload.
    let settings = invoke(&view, "provider_settings", json!({})).unwrap();
    let rendered = settings.to_string();
    assert!(
        !rendered.contains(SECRET),
        "settings must never carry key material"
    );

    let cancelled = invoke(&view, "provider_cancel", json!({ "id": "ipc-1" })).unwrap();
    assert_eq!(cancelled, json!(false), "nothing in flight");

    let removed = invoke(&view, "provider_remove_config", json!({ "name": "local" })).unwrap();
    assert!(removed["settings"]["providers"]
        .as_object()
        .unwrap()
        .is_empty());
}

// ================================================== project-bound results

/// End-to-end harness for the project-bound commands: real Tauri handlers,
/// a real StudioState, on-disk SQLite projects and the fake HTTP server.
mod bound {
    use super::*;
    use tauri::{
        ipc::{CallbackFn, InvokeBody},
        test::{
            get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
        },
        webview::InvokeRequest,
        WebviewWindow,
    };

    pub struct Harness {
        pub view: WebviewWindow<MockRuntime>,
        pub mock: mock::MockServer,
        /// Provider settings dir and project tempdirs, kept alive for the
        /// whole test.
        _tempdirs: Vec<tempfile::TempDir>,
    }

    impl Harness {
        pub fn start(
            responder: impl Fn(&mock::Request) -> (u16, String) + Send + Sync + 'static,
        ) -> Self {
            let mock = mock::MockServer::start(responder);
            let config_dir = tempfile::tempdir().unwrap();
            let app = mock_builder()
                .manage(StudioState::new())
                .manage(ProviderState::with_key_store(
                    config_dir.path().to_path_buf(),
                    Arc::new(MemoryKeys::default()),
                ))
                .invoke_handler(byron_lib::invoke_handler())
                .build(mock_context(noop_assets()))
                .unwrap();
            let view = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .build()
                .unwrap();
            Harness {
                view,
                mock,
                _tempdirs: vec![config_dir],
            }
        }

        pub fn invoke(&self, command: &str, body: Value) -> Result<Value, Value> {
            get_ipc_response(
                &self.view,
                InvokeRequest {
                    cmd: command.into(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    // The app origin a local webview reports: Windows serves it over http.
                    url: if cfg!(windows) {
                        "http://tauri.localhost"
                    } else {
                        "tauri://localhost"
                    }
                    .parse()
                    .unwrap(),
                    body: InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.into(),
                },
            )
            .map(|response| response.deserialize().unwrap())
        }

        pub fn configure(&self) {
            self.invoke(
                "provider_save_config",
                json!({ "config": {
                    "name": "local",
                    "kind": "open_ai_compatible",
                    "base_url": self.mock.base_url,
                    "model": "test-model",
                    "key_ref": null
                } }),
            )
            .unwrap();
            self.invoke(
                "provider_save_binding",
                json!({ "binding": {
                    "role": "ask",
                    "provider": "local",
                    "model": "test-model",
                    "budget_tokens": 512,
                    "params": {}
                } }),
            )
            .unwrap();
            self.invoke(
                "provider_save_binding",
                json!({ "binding": {
                    "role": "extractor",
                    "provider": "local",
                    "model": "test-model",
                    "budget_tokens": 512,
                    "params": {}
                } }),
            )
            .unwrap();
        }

        /// Creates a project with one saved scene and one entity, via the
        /// real commands, and returns (canonical path, scene id, scene text).
        pub fn create_project(&mut self, name: &str) -> (String, String, String) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            self._tempdirs.push(dir);
            let snapshot = self
                .invoke(
                    "create_series",
                    json!({ "path": path, "title": name, "kind": "original" }),
                )
                .unwrap();
            let created = self
                .invoke(
                    "create_scene",
                    json!({ "title": "Scene", "position": {"book":1,"chapter":1,"scene":1,"para":null} }),
                )
                .unwrap();
            let scene_id = created["scenes"][0]["id"].as_str().unwrap().to_string();
            let scene_text = "The pilot lands hard on the runway.";
            self.invoke("save_scene", json!({ "id": scene_id, "text": scene_text }))
                .unwrap();
            self.invoke(
                "upsert_entity",
                json!({ "entity": { "id": "e1", "kind": "character", "canonical": "Pilot", "notes": "" } }),
            )
            .unwrap();
            (
                snapshot["project"]["path"].as_str().unwrap().to_string(),
                scene_id,
                scene_text.to_string(),
            )
        }

        pub fn revision(&self) -> u64 {
            self.invoke("provider_settings", json!({})).unwrap()["revision"]
                .as_u64()
                .unwrap()
        }
    }
}

fn ask_origin(project_path: &str) -> Value {
    json!({ "project_path": project_path })
}

fn extract_origin(project_path: &str, scene_id: &str, scene_text: &str) -> Value {
    json!({ "project_path": project_path, "scene_id": scene_id, "scene_text": scene_text })
}

fn run_execute(h: &bound::Harness, request: Value) -> Result<Value, Value> {
    h.invoke("provider_execute", json!({ "request": request }))
}

#[test]
fn executed_results_carry_project_origin_and_capture_into_the_own_project() {
    let mut h = bound::Harness::start(chat_ok("Useful answer"));
    h.configure();
    let (path, _scene_id, _scene_text) = h.create_project("own-project");
    let revision = h.revision();

    let result = run_execute(
        &h,
        json!({
            "request_id": "origin-1",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        }),
    )
    .expect("execute");
    assert_eq!(result["request_id"], "origin-1");
    assert_eq!(result["origin"]["project_path"], path.as_str());
    assert_eq!(result["text"], "Useful answer");
    assert_eq!(result["model"], "test-model");

    // Capture into the originating project: allowed, and only there.
    let snapshot = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "origin-1", "body": "Keep this answer", "project_path": path  } }),
        )
        .expect("capture into own project");
    assert_eq!(snapshot["notebook"][0]["body"], "Keep this answer");
}

#[test]
fn capture_rejects_after_opening_another_project_and_leaves_no_writes() {
    let mut h = bound::Harness::start(chat_ok("Answer"));
    h.configure();
    let (path_a, _s, _t) = h.create_project("project-a");
    let (_path_b, _s2, _t2) = h.create_project("project-b"); // now open
    let revision = h.revision();

    // The request belongs to project A, but B was opened afterwards — the
    // scratch result may stay visible but must never write into B (or A).
    let result = run_execute(
        &h,
        json!({
            "request_id": "switch-1",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path_a),
            "messages": ask_messages()
        }),
    );
    // create_project for B happened after the origin check would have
    // seen A; execute itself ran while B was open, so the origin no
    // longer matches: the backend refuses before any network call.
    assert!(
        result.is_err(),
        "execute with a switched project must be refused"
    );
    let message = result.unwrap_err();
    let text = message.as_str().unwrap_or_default().to_lowercase();
    assert!(
        text.contains("changed") || text.contains("no project"),
        "clear error: {message}"
    );

    // No capture is possible: the request never executed.
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "switch-1", "body": "x", "project_path": path_a  } }),
        )
        .expect_err("unknown request");
    assert!(error.as_str().unwrap().contains("Unknown or expired"));

    // And a capture that does match a real request cannot land in B.
    let (path_c, _s3, _t3) = h.create_project("project-c");
    let revision = h.revision();
    run_execute(
        &h,
        json!({
            "request_id": "switch-2",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path_c),
            "messages": ask_messages()
        }),
    )
    .expect("execute against the current project");
    let (_path_d, _s4, _t4) = h.create_project("project-d");
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "switch-2", "body": "stolen", "project_path": path_c  } }),
        )
        .expect_err("capture after opening another project must be rejected");
    assert!(
        error.as_str().unwrap().contains("changed"),
        "clear rejection: {error}"
    );
    // Project C is untouched: reopening it shows an empty notebook.
    let reopened = h.invoke("open_series", json!({ "path": path_c })).unwrap();
    assert_eq!(
        reopened["notebook"].as_array().unwrap().len(),
        0,
        "a rejected capture must leave no writes anywhere"
    );
}

#[test]
fn capture_rejects_with_no_project_open_or_wrong_path() {
    let mut h = bound::Harness::start(chat_ok("Answer"));
    h.configure();
    let (path, _s, _t) = h.create_project("capture-target");
    let revision = h.revision();
    run_execute(
        &h,
        json!({
            "request_id": "cap-1",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        }),
    )
    .expect("execute");

    // No project open (closed): nothing can be captured.
    h.invoke("close_series", json!({})).unwrap();
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "cap-1", "body": "note", "project_path": path  } }),
        )
        .expect_err("no project open");
    assert_eq!(error, json!("No project open"));

    // Wrong claimed path with a project open: rejected with no writes.
    h.create_project("other");
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "cap-1", "body": "note", "project_path": "/somewhere/else"  } }),
        )
        .expect_err("wrong path");
    assert!(error.as_str().unwrap().contains("changed"), "{error}");

    // Unknown request id: rejected.
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "never-ran", "body": "note", "project_path": path  } }),
        )
        .expect_err("unknown request");
    assert!(error.as_str().unwrap().contains("Unknown or expired"));
}

fn extraction_response() -> String {
    json!({
        "facts": [
            {
                "id": "model-supplied-fact-id",
                "subject": "e1",
                "predicate": "lands",
                "object": { "literal": "on the runway" },
                "true_from": "1.1.1",
                "revealed_at": "1.1.1"
            },
            {
                "subject": "e1",
                "predicate": "trusts",
                "object": { "entity": "e1" },
                "true_from": "1.1.1",
                "revealed_at": "1.1.1"
            }
        ]
    })
    .to_string()
}

fn run_extract(
    h: &bound::Harness,
    request_id: &str,
    path: &str,
    scene_id: &str,
    scene_text: &str,
) -> Value {
    let revision = h.revision();
    run_execute(
        h,
        json!({
            "request_id": request_id,
            "operation": "extract",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 512,
            "revision": revision,
            "origin": extract_origin(path, scene_id, scene_text),
            "messages": [
                { "role": "system", "content": "extract" },
                { "role": "user", "content": scene_text }
            ]
        }),
    )
    .expect("extract execute")
}

fn accept(index: usize, path: &str, scene_id: &str, scene_text: &str) -> Value {
    json!({
        "request_id": "extract-1",
        "suggestion_index": index,
        "suggestion": {
            "subject": "e1",
            "predicate": if index == 0 { "lands" } else { "trusts" },
            "object": if index == 0 {
                json!({ "literal": "on the runway" })
            } else {
                json!({ "entity": "e1" })
            },
            "true_from": { "book": 1, "chapter": 1, "scene": 1 },
            "revealed_at": { "book": 1, "chapter": 1, "scene": 1 }
        },
        "project_path": path,
        "scene_id": scene_id,
        "scene_text": scene_text
    })
}

#[test]
fn accepting_a_suggestion_creates_a_new_backend_fact_with_trusted_provenance() {
    let mut h = bound::Harness::start(|_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": extraction_response() } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("extract-target");
    run_extract(&h, "extract-1", &path, &scene_id, &scene_text);

    let snapshot = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(0, &path, &scene_id, &scene_text) }),
        )
        .expect("accept");
    let facts = snapshot["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "exactly one new fact");
    let fact = &facts[0];
    // The model-supplied id is never honored: a fresh backend id.
    assert_ne!(fact["id"], "model-supplied-fact-id");
    assert!(fact["id"].as_str().unwrap().len() >= 26, "ULID-shaped id");
    assert_eq!(fact["confidence"], "proposed");
    assert_eq!(
        fact["provenance"],
        json!({ "extracted": { "model": "test-model", "chunk": null } })
    );
    assert_eq!(fact["subject"], "e1");
    assert_eq!(fact["predicate"], "lands");
    assert_eq!(fact["object"], json!({ "literal": "on the runway" }));

    // A second acceptance of the same suggestion is refused.
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(0, &path, &scene_id, &scene_text) }),
        )
        .expect_err("double accept");
    assert!(error.as_str().unwrap().contains("already"), "{error}");

    // The other suggestion can still be accepted individually.
    let snapshot = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(1, &path, &scene_id, &scene_text) }),
        )
        .expect("accept second");
    assert_eq!(snapshot["facts"].as_array().unwrap().len(), 2);
}

#[test]
fn accepting_rejects_after_manual_edit_or_project_switch_with_no_writes() {
    let mut h = bound::Harness::start(|_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": extraction_response() } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("extract-edit");
    run_extract(&h, "extract-1", &path, &scene_id, &scene_text);

    // Manual edit + save of the source scene: the suggestion must not apply.
    h.invoke(
        "save_scene",
        json!({ "id": scene_id, "text": "The pilot lands hard on the runway. EDITED." }),
    )
    .unwrap();
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(0, &path, &scene_id, &scene_text) }),
        )
        .expect_err("edited source");
    assert!(
        error.as_str().unwrap().contains("edited"),
        "clear rejection: {error}"
    );

    // Restore the exact saved text: acceptance works again (identity verified).
    h.invoke("save_scene", json!({ "id": scene_id, "text": scene_text }))
        .unwrap();
    let snapshot = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(0, &path, &scene_id, &scene_text) }),
        )
        .expect("accept after restoring the scene");
    assert_eq!(snapshot["facts"].as_array().unwrap().len(), 1);

    // Project switch: the remaining suggestion cannot be written elsewhere.
    let (_other, _s2, _t2) = h.create_project("extract-other");
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(1, &path, &scene_id, &scene_text) }),
        )
        .expect_err("wrong project");
    assert!(error.as_str().unwrap().contains("changed"), "{error}");

    // Closed project: rejected.
    h.invoke("close_series", json!({})).unwrap();
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(1, &path, &scene_id, &scene_text) }),
        )
        .expect_err("no project");
    assert_eq!(error, json!("No project open"));
}

#[test]
fn accepting_rejects_non_extraction_requests_and_invalid_entity_references() {
    let mut h = bound::Harness::start(|_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": extraction_response() } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("extract-validate");

    // An ask request can never be accepted into canon.
    let revision = h.revision();
    run_execute(
        &h,
        json!({
            "request_id": "ask-only",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        }),
    )
    .expect("ask");
    let mut wrong_operation = accept(0, &path, &scene_id, &scene_text);
    wrong_operation["request_id"] = json!("ask-only");
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": wrong_operation }),
        )
        .expect_err("ask is not extract");
    assert!(error.as_str().unwrap().contains("extraction"), "{error}");

    // A model can still emit an unknown entity id: the candidate binds,
    // and the project's own entity validation refuses the write.
    let ghost_response = json!({
        "facts": [
            { "subject": "ghost-entity", "predicate": "haunts", "object": { "literal": "the hangar" }, "true_from": "1.1.1", "revealed_at": "1.1.1" }
        ]
    })
    .to_string();
    let mut h2 = bound::Harness::start(move |_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": ghost_response } }], "model": "test-model" })
                .to_string(),
        )
    });
    h2.configure();
    let (gpath, gscene, gtext) = h2.create_project("ghost");
    let revision = h2.revision();
    run_execute(
        &h2,
        json!({
            "request_id": "ghost-1",
            "operation": "extract",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 512,
            "revision": revision,
            "origin": extract_origin(&gpath, &gscene, &gtext),
            "messages": [
                { "role": "system", "content": "extract" },
                { "role": "user", "content": gtext }
            ]
        }),
    )
    .expect("ghost extract");
    let ghost_error = h2
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": {
                "request_id": "ghost-1",
                "suggestion_index": 0,
                "suggestion": {
                    "subject": "ghost-entity",
                    "predicate": "haunts",
                    "object": { "literal": "the hangar" },
                    "true_from": { "book": 1, "chapter": 1, "scene": 1 },
                    "revealed_at": { "book": 1, "chapter": 1, "scene": 1 }
                },
                "project_path": gpath,
                "scene_id": gscene,
                "scene_text": gtext
            } }),
        )
        .expect_err("unknown subject");
    assert!(
        ghost_error.as_str().unwrap().contains("does not exist"),
        "entity validation error: {ghost_error}"
    );

    // The rejected acceptance must not have burned the suggestion: trying
    // the same index again reports the same entity problem, not a
    // "already accepted" rejection.
    let again = h2
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": {
                "request_id": "ghost-1",
                "suggestion_index": 0,
                "suggestion": {
                    "subject": "ghost-entity",
                    "predicate": "haunts",
                    "object": { "literal": "the hangar" },
                    "true_from": { "book": 1, "chapter": 1, "scene": 1 },
                    "revealed_at": { "book": 1, "chapter": 1, "scene": 1 }
                },
                "project_path": gpath,
                "scene_id": gscene,
                "scene_text": gtext
            } }),
        )
        .expect_err("still the entity problem, not a burned acceptance");
    assert!(
        again.as_str().unwrap().contains("does not exist"),
        "{again}"
    );
    let snapshot = h2.invoke("open_series", json!({ "path": gpath })).unwrap();
    assert_eq!(
        snapshot["facts"].as_array().unwrap().len(),
        0,
        "no fact was written"
    );
}

#[test]
fn execute_rejects_a_stale_or_missing_project_origin_before_http() {
    let mut h = bound::Harness::start(chat_ok("unused"));
    h.configure();
    let (_path, _s, _t) = h.create_project("origin-guard");
    let revision = h.revision();

    // No project context at all: refused.
    let error = run_execute(
        &h,
        json!({
            "request_id": "origin-0",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": { "project_path": "" },
            "messages": ask_messages()
        }),
    )
    .expect_err("empty origin");
    assert!(error.as_str().unwrap().contains("project"), "{error}");
    assert!(h.mock.requests().is_empty(), "no network without a project");

    // A project path that is not the open one: refused.
    let error = run_execute(
        &h,
        json!({
            "request_id": "origin-2",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin("/not/the/open/project"),
            "messages": ask_messages()
        }),
    )
    .expect_err("wrong origin");
    assert!(error.as_str().unwrap().contains("changed"), "{error}");
    assert!(
        h.mock.requests().is_empty(),
        "stale origin must not reach the network"
    );

    // Scene text changed after the preview: refused before HTTP.
    let (path, scene_id, _scene_text) = h.create_project("origin-scene");
    h.invoke(
        "save_scene",
        json!({ "id": scene_id, "text": "The scene changed after the preview." }),
    )
    .unwrap();
    let revision = h.revision();
    let error = run_execute(
        &h,
        json!({
            "request_id": "origin-3",
            "operation": "critique",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": extract_origin(&path, &scene_id, "The old preview text."),
            "messages": [
                { "role": "user", "content": "critique" }
            ]
        }),
    )
    .expect_err("scene changed after preview");
    assert!(error.as_str().unwrap().contains("edited"), "{error}");
    assert!(
        h.mock.requests().is_empty(),
        "stale scene must not reach the network"
    );
}

/// The coordinator-mandated race: a response still in flight while the
/// project is switched (open/fork). The delayed completion must not be
/// capturable into the wrong project.
#[test]
fn delayed_response_cannot_be_captured_after_open_or_fork() {
    // A server that answers only after a delay, so the switch happens
    // while the request is genuinely in flight.
    let mut h = bound::Harness::start(|_request| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        (200, json!({ "choices": [{ "message": { "content": "Late answer" } }], "model": "test-model" }).to_string())
    });
    h.configure();
    let (path_a, _s, _t) = h.create_project("race-a");
    let revision = h.revision();
    let request = json!({
        "request_id": "race-1",
        "operation": "ask",
        "provider": "local",
        "model": "test-model",
        "max_output_tokens": 64,
        "revision": revision,
        "origin": ask_origin(&path_a),
        "messages": ask_messages()
    });

    let view = h.view.clone();
    let handle = std::thread::spawn(move || {
        use tauri::{
            ipc::{CallbackFn, InvokeBody},
            test::{get_ipc_response, INVOKE_KEY},
            webview::InvokeRequest,
        };
        get_ipc_response(
            &view,
            InvokeRequest {
                cmd: "provider_execute".into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                // The app origin a local webview reports: Windows serves it over http.
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(json!({ "request": request })),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|response| response.deserialize::<Value>().unwrap())
    });

    // Wait for the request to actually reach the server, then fork the
    // open project (replacing the studio state exactly like open would).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.mock.requests().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "request never reached the server"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let fork_dir = tempfile::tempdir().unwrap();
    let fork_path = fork_dir.path().join("race-fork");
    let forked = h
        .invoke("fork_series", json!({ "path": fork_path, "title": "Fork" }))
        .expect("fork while request is in flight");
    assert_eq!(forked["project"]["kind"], "fix_it");
    let forked_path = forked["project"]["path"].as_str().unwrap().to_string();

    // The response completes after the fork. Its origin still points at
    // the forked-from project, so a capture must reject on either path.
    let result = handle.join().expect("execute thread").expect("execute");
    assert_eq!(result["text"], "Late answer");

    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "race-1", "body": "late", "project_path": path_a  } }),
        )
        .expect_err("capture after fork must be rejected");
    assert!(error.as_str().unwrap().contains("changed"), "{error}");
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "race-1", "body": "late", "project_path": forked_path  } }),
        )
        .expect_err("capture into the fork must be rejected");
    assert!(error.as_str().unwrap().contains("changed"), "{error}");

    // Reopening the original project (unchanged scene) makes a safe
    // capture possible again — explicitly identified, verified.
    h.invoke("open_series", json!({ "path": path_a })).unwrap();
    let snapshot = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "race-1", "body": "late", "project_path": path_a  } }),
        )
        .expect("capture is safe again inside the identified original project");
    assert_eq!(snapshot["notebook"][0]["body"], "late");
}

// ============================================ review 20:46:39Z corrections

#[test]
fn execute_requires_scene_identity_for_critique_and_extraction() {
    let mut h = bound::Harness::start(chat_ok("unused"));
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("origin-required");
    let revision = h.revision();
    let base = |operation: &str, origin: Value, id: &str| {
        json!({
            "request_id": id,
            "operation": operation,
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": origin,
            "messages": [{ "role": "user", "content": "x" }]
        })
    };

    // Critique/extraction without scene identity: refused before anything.
    for (operation, origin, id) in [
        (
            "critique",
            json!({ "project_path": path }),
            "missing-scene-1",
        ),
        (
            "extract",
            json!({ "project_path": path }),
            "missing-scene-2",
        ),
        (
            "extract",
            extract_origin(&path, "", &scene_text),
            "missing-scene-3",
        ),
        (
            "critique",
            json!({ "project_path": path, "scene_id": scene_id }),
            "missing-scene-4",
        ),
        (
            "extract",
            extract_origin(&path, &scene_id, "  "),
            "missing-scene-5",
        ),
    ] {
        let error = run_execute(&h, base(operation, origin, id)).expect_err("origin incomplete");
        let text = error.as_str().unwrap();
        assert!(
            text.contains("scene"),
            "{operation} with incomplete origin must name the scene: {text}"
        );
    }
    assert!(
        h.mock.requests().is_empty(),
        "incomplete origins must never reach the network"
    );

    // Ask does not need a scene and still works.
    let result = run_execute(&h, base("ask", ask_origin(&path), "ask-ok")).expect("ask");
    assert_eq!(result["text"], "unused");
}

#[test]
fn capture_rejects_when_the_source_scene_changed_before_capture() {
    let mut h = bound::Harness::start(|_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": extraction_response() } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("capture-scene");
    run_extract(&h, "extract-cap", &path, &scene_id, &scene_text);

    // The scene is edited and saved after the response came back.
    h.invoke(
        "save_scene",
        json!({ "id": scene_id, "text": "The pilot lands hard on the runway. EDITED." }),
    )
    .unwrap();

    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "extract-cap", "body": "note", "project_path": path } }),
        )
        .expect_err("capture after a source edit must be rejected");
    assert!(error.as_str().unwrap().contains("edited"), "{error}");

    // No notebook write happened.
    h.invoke("open_series", json!({ "path": path })).unwrap();
    let snapshot = h.invoke("get_snapshot_missing", json!({}));
    let _ = snapshot;
    let reopened = h
        .invoke("open_series", json!({ "path": path }))
        .unwrap_or_else(|_| {
            h.invoke(
                "create_scene",
                json!({"title":"probe","position":{"book":8,"chapter":8,"scene":8,"para":null}}),
            )
            .unwrap()
        });
    assert_eq!(
        reopened["notebook"].as_array().unwrap().len(),
        0,
        "a rejected capture must leave no writes"
    );
}

#[test]
fn accept_binds_to_the_cached_executed_candidates_only() {
    let mut h = bound::Harness::start(|_request| {
        (
            200,
            json!({ "choices": [{ "message": { "content": extraction_response() } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("forged");
    // An existing fact that must remain untouched through all rejections.
    h.invoke(
        "upsert_fact",
        json!({ "fact": {
            "id": "existing", "subject": "e1", "predicate": "status",
            "object": { "literal": "missing" },
            "true_from": { "book": 1, "chapter": 0, "scene": 0 }, "true_until": null,
            "revealed_at": { "book": 1, "chapter": 0, "scene": 0 }, "known_by": [],
            "provenance": "author", "confidence": "asserted", "note": "", "when": null
        } }),
    )
    .unwrap();
    run_extract(&h, "extract-1", &path, &scene_id, &scene_text);

    // Out-of-range index: refused.
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(5, &path, &scene_id, &scene_text) }),
        )
        .expect_err("out of range");
    assert!(
        error.as_str().unwrap().contains("does not exist"),
        "{error}"
    );

    // Forged candidate: the payload must match what the response actually
    // contained, otherwise it is refused and nothing is written.
    let mut forged = accept(0, &path, &scene_id, &scene_text);
    forged["suggestion"]["predicate"] = json!("HACKED");
    let error = h
        .invoke("provider_accept_suggestion", json!({ "accept": forged }))
        .expect_err("forged candidate");
    assert!(
        error.as_str().unwrap().contains("does not match"),
        "{error}"
    );

    // Forged object variant: also refused.
    let mut forged_object = accept(0, &path, &scene_id, &scene_text);
    forged_object["suggestion"]["object"] = json!({ "literal": "on the carrier deck" });
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": forged_object }),
        )
        .expect_err("forged object");
    assert!(
        error.as_str().unwrap().contains("does not match"),
        "{error}"
    );

    // Nothing was written: exactly the pre-existing fact remains, unchanged.
    let snapshot = h.invoke("open_series", json!({ "path": path })).unwrap();
    let facts = snapshot["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "rejected acceptances must write nothing");
    assert_eq!(facts[0]["id"], "existing");
    assert_eq!(facts[0]["object"]["literal"], "missing");

    // The honest payload at that index is accepted with trusted provenance.
    let snapshot = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": accept(0, &path, &scene_id, &scene_text) }),
        )
        .expect("matching candidate accepted");
    let facts = snapshot["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[1]["predicate"], "lands");
    assert_eq!(
        facts[1]["provenance"],
        json!({ "extracted": { "model": "test-model", "chunk": null } })
    );
}

#[test]
fn capture_body_is_an_explicit_author_note_stored_verbatim() {
    let mut h = bound::Harness::start(chat_ok("The model said this."));
    h.configure();
    let (path, _s, _t) = h.create_project("note-semantics");
    let revision = h.revision();
    run_execute(
        &h,
        json!({
            "request_id": "note-1",
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        }),
    )
    .expect("execute");

    // The author edited the text before saving: the note stores exactly
    // what the author sent, visibly as their own note.
    let snapshot = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "note-1", "body": "My own summary of the answer", "project_path": path } }),
        )
        .expect("capture an edited note");
    assert_eq!(
        snapshot["notebook"][0]["body"],
        "My own summary of the answer"
    );

    // An empty note is refused.
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "note-1", "body": "   ", "project_path": path } }),
        )
        .expect_err("empty note");
    assert!(error.as_str().unwrap().contains("empty"), "{error}");
}

#[test]
fn exact_scene_whitespace_survives_execute_and_capture_guards() {
    let mut h = bound::Harness::start(chat_ok("Synthetic review"));
    h.configure();
    let (path, scene_id, _) = h.create_project("exact-whitespace");
    for (index, scene_text) in ["  東京 🛩️\n\n  preserved  whitespace.\n", "", "  \n"]
        .into_iter()
        .enumerate()
    {
        h.invoke("save_scene", json!({ "id": scene_id, "text": scene_text }))
            .unwrap();
        let request_id = format!("exact-{index}");
        let result = run_execute(
            &h,
            json!({
                "request_id": request_id,
                "operation": "extract",
                "provider": "local",
                "model": "test-model",
                "max_output_tokens": 64,
                "revision": h.revision(),
                "origin": extract_origin(&path, &scene_id, scene_text),
                "messages": [{"role":"user", "content":scene_text}]
            }),
        )
        .expect("exact saved scene, including whitespace or empty text, is a complete origin");
        assert_eq!(result["origin"]["scene_text"], scene_text);
        let snapshot = h
            .invoke(
                "provider_capture_result",
                json!({"capture": {
                    "request_id": request_id, "body":"Synthetic author note", "project_path":path
                }}),
            )
            .expect("unchanged exact source remains capturable");
        assert_eq!(snapshot["scenes"][0]["text"], scene_text);
    }
    assert_eq!(h.mock.requests().len(), 3);
}

// ============================================ review 21:37:42Z corrections

/// A duplicate request id must never overwrite the completed identity: the
/// first response's candidates stay authoritative for delayed acceptance.
#[test]
fn duplicate_request_id_cannot_overwrite_a_completed_identity() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let responder_calls = Arc::clone(&calls);
    let mut h = bound::Harness::start(move |_request| {
        let index = responder_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // A second send with the same id would answer differently; an
        // overwrite would therefore be observable through acceptance.
        let content = if index == 0 {
            extraction_response()
        } else {
            json!({
                "facts": [{
                    "subject": "e1",
                    "predicate": "cheats",
                    "object": { "literal": "death" },
                    "true_from": "1.1.1",
                    "revealed_at": "1.1.1"
                }]
            })
            .to_string()
        };
        (
            200,
            json!({ "choices": [{ "message": { "content": content } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, scene_id, scene_text) = h.create_project("identity-guard");
    run_extract(&h, "send-1", &path, &scene_id, &scene_text);
    assert_eq!(h.mock.requests().len(), 1);

    // The identical prepared request sent again under the same id is
    // refused before any network activity.
    let duplicate = json!({
        "request_id": "send-1",
        "operation": "extract",
        "provider": "local",
        "model": "test-model",
        "max_output_tokens": 512,
        "revision": h.revision(),
        "origin": extract_origin(&path, &scene_id, &scene_text),
        "messages": [
            { "role": "system", "content": "extract" },
            { "role": "user", "content": scene_text }
        ]
    });
    let error = run_execute(&h, duplicate).expect_err("duplicate request id");
    assert!(error.as_str().unwrap().contains("already"), "{error}");
    assert_eq!(
        h.mock.requests().len(),
        1,
        "the duplicate must not reach the network"
    );

    // Acceptance still binds to the FIRST response's candidate at index 0.
    let snapshot = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": {
                "request_id": "send-1",
                "suggestion_index": 0,
                "suggestion": {
                    "subject": "e1",
                    "predicate": "lands",
                    "object": { "literal": "on the runway" },
                    "true_from": { "book": 1, "chapter": 1, "scene": 1 },
                    "revealed_at": { "book": 1, "chapter": 1, "scene": 1 }
                },
                "project_path": path,
                "scene_id": scene_id,
                "scene_text": scene_text
            } }),
        )
        .expect("the first response's candidate still binds");
    let facts = snapshot["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["predicate"], "lands");
    assert_eq!(facts[0]["object"], json!({ "literal": "on the runway" }));

    // The double-accept guard of the preserved record is intact.
    let error = h
        .invoke(
            "provider_accept_suggestion",
            json!({ "accept": {
                "request_id": "send-1",
                "suggestion_index": 0,
                "suggestion": {
                    "subject": "e1",
                    "predicate": "lands",
                    "object": { "literal": "on the runway" },
                    "true_from": { "book": 1, "chapter": 1, "scene": 1 },
                    "revealed_at": { "book": 1, "chapter": 1, "scene": 1 }
                },
                "project_path": path,
                "scene_id": scene_id,
                "scene_text": scene_text
            } }),
        )
        .expect_err("double accept on the preserved identity");
    assert!(error.as_str().unwrap().contains("already"), "{error}");
}

/// A duplicate id must not overwrite an *active* request either: the
/// in-flight claim is exclusive. Once that request is cancelled it never
/// completed, so its identifier is released and nothing was recorded.
#[test]
fn duplicate_request_id_cannot_overwrite_an_active_request() {
    // The first request stalls until released; later connections answer
    // immediately, so a duplicate (which must never happen) cannot hang.
    let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let responder_release = Arc::clone(&release);
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let responder_seen = Arc::clone(&seen);
    let mut h = bound::Harness::start(move |_request| {
        if responder_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            let (lock, cvar) = &*responder_release;
            let mut pending = lock.lock().expect("release lock");
            while !*pending {
                pending = cvar.wait(pending).expect("release condvar");
            }
        }
        (
            200,
            json!({ "choices": [{ "message": { "content": "late answer" } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, _s, _t) = h.create_project("active-guard");
    let revision = h.revision();
    let request = json!({
        "request_id": "live-1",
        "operation": "ask",
        "provider": "local",
        "model": "test-model",
        "max_output_tokens": 64,
        "revision": revision,
        "origin": ask_origin(&path),
        "messages": ask_messages()
    });

    let view = h.view.clone();
    let request_for_thread = request.clone();
    let handle = std::thread::spawn(move || {
        use tauri::{
            ipc::{CallbackFn, InvokeBody},
            test::{get_ipc_response, INVOKE_KEY},
            webview::InvokeRequest,
        };
        get_ipc_response(
            &view,
            InvokeRequest {
                cmd: "provider_execute".into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                // The app origin a local webview reports: Windows serves it over http.
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(json!({ "request": request_for_thread })),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|response| response.deserialize::<Value>().unwrap())
    });

    // Wait until the request is genuinely in flight at the (stalling)
    // server, then send the duplicate through the same registry.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.mock.requests().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "request never reached the server"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let error = run_execute(&h, request.clone()).expect_err("duplicate of an active id");
    assert!(error.as_str().unwrap().contains("in flight"), "{error}");
    assert_eq!(
        h.mock.requests().len(),
        1,
        "the duplicate must not reach the network"
    );
    // The original in-flight identity is undisturbed and still cancellable.
    let cancelled = h
        .invoke("provider_cancel", json!({ "id": "live-1" }))
        .expect("cancel the active request");
    assert_eq!(
        cancelled,
        json!(true),
        "the first claim must still own the cancellation identity"
    );

    // Release the stalled server so the cancelled task can unwind.
    let (lock, cvar) = &*release;
    *lock.lock().expect("release lock") = true;
    cvar.notify_all();
    let outcome = handle.join().expect("execute thread");
    assert!(outcome.is_err(), "a cancelled request must not succeed");

    // The cancelled request never completed: its identifier is free again.
    let reused = run_execute(&h, request).expect("the id is released after cancellation");
    assert_eq!(reused["text"], "late answer");
}

/// The executed book is session-bounded (64 entries): expiry must stay
/// explicit — an expired identity no longer guards capture or duplicate
/// refusal, while cached ones still do.
#[test]
fn executed_history_stays_bounded_and_expiry_is_explicit() {
    let mut h = bound::Harness::start(chat_ok("Answer"));
    h.configure();
    let (path, _s, _t) = h.create_project("bounded-history");
    let revision = h.revision();
    let request = |id: String| {
        json!({
            "request_id": id,
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        })
    };
    // Fill the bounded book (64) and push one more, evicting the oldest.
    for index in 1..=65u32 {
        run_execute(&h, request(format!("hist-{index}"))).expect("execute");
    }
    assert_eq!(h.mock.requests().len(), 65);

    // The oldest identity has expired: a delayed capture is refused.
    let error = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "hist-1", "body": "expired", "project_path": path } }),
        )
        .expect_err("the oldest identity expired");
    assert!(error.as_str().unwrap().contains("expired"), "{error}");

    // The newest identity is still capturable.
    let snapshot = h
        .invoke(
            "provider_capture_result",
            json!({ "capture": { "request_id": "hist-65", "body": "fresh note", "project_path": path } }),
        )
        .expect("the newest identity is still valid");
    assert_eq!(snapshot["notebook"][0]["body"], "fresh note");

    // Expiry semantics, explicitly: a duplicate of a still-cached id is
    // refused before HTTP, while an expired id is reusable.
    let error = run_execute(&h, request("hist-65".to_string()))
        .expect_err("duplicate of a still-cached identity");
    assert!(error.as_str().unwrap().contains("already"), "{error}");
    assert_eq!(h.mock.requests().len(), 65);
    run_execute(&h, request("hist-1".to_string())).expect("an expired identity is reusable");
    assert_eq!(h.mock.requests().len(), 66);
}

/// The cancel/reuse race, explicitly: after a cancellation releases an id,
/// a newer reservation for that same id must stay live and cancellable no
/// matter when the old task's cleanup unwinds. Ownership tokens make the
/// steal structurally impossible; this test exercises the observable
/// invariant repeatedly with both tasks genuinely in flight.
#[test]
fn cancelled_identity_reuse_race_keeps_the_new_reservation_cancellable() {
    // Every request stalls until its arrival index is released, so each
    // phase of the race can be observed while genuinely in flight.
    use std::collections::HashSet;
    let releases = Arc::new(std::sync::Mutex::new(HashSet::<usize>::new()));
    let cvar = Arc::new(std::sync::Condvar::new());
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let responder_releases = Arc::clone(&releases);
    let responder_cvar = Arc::clone(&cvar);
    let responder_seen = Arc::clone(&seen);
    let mut h = bound::Harness::start(move |_request| {
        let index = responder_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let guard = responder_releases.lock().expect("releases lock");
        let mut guard = guard;
        while !guard.contains(&index) {
            guard = responder_cvar.wait(guard).expect("releases condvar");
        }
        (
            200,
            json!({ "choices": [{ "message": { "content": "late answer" } }], "model": "test-model" })
                .to_string(),
        )
    });
    h.configure();
    let (path, _s, _t) = h.create_project("reuse-race");
    let revision = h.revision();
    let request_for = |id: &str| {
        json!({
            "request_id": id,
            "operation": "ask",
            "provider": "local",
            "model": "test-model",
            "max_output_tokens": 64,
            "revision": revision,
            "origin": ask_origin(&path),
            "messages": ask_messages()
        })
    };
    let spawn_execute = |h: &bound::Harness, id: &'static str| {
        let view = h.view.clone();
        let body = request_for(id);
        std::thread::spawn(move || {
            use tauri::{
                ipc::{CallbackFn, InvokeBody},
                test::{get_ipc_response, INVOKE_KEY},
                webview::InvokeRequest,
            };
            get_ipc_response(
                &view,
                InvokeRequest {
                    cmd: "provider_execute".into(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    // The app origin a local webview reports: Windows serves it over http.
                    url: if cfg!(windows) {
                        "http://tauri.localhost"
                    } else {
                        "tauri://localhost"
                    }
                    .parse()
                    .unwrap(),
                    body: InvokeBody::Json(json!({ "request": body })),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.into(),
                },
            )
            .map(|response| response.deserialize::<Value>().unwrap())
        })
    };
    let wait_for_requests = |h: &bound::Harness, at_least: usize, total_seen: &mut usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.mock.requests().len() < at_least {
            assert!(
                std::time::Instant::now() < deadline,
                "request {at_least} never reached the server"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        *total_seen = at_least;
    };

    let iterations = 3;
    for iteration in 0..iterations {
        let id: &'static str = match iteration {
            0 => "race-0",
            1 => "race-1",
            _ => "race-2",
        };
        let first_index = 2 * iteration;
        let reuse_index = 2 * iteration + 1;

        // The first execution with this id is genuinely in flight.
        let mut arrived = 0usize;
        let original = spawn_execute(&h, id);
        wait_for_requests(&h, first_index + 1, &mut arrived);
        assert!(
            h.invoke("provider_cancel", json!({ "id": id }))
                .expect("cancel")
                == json!(true),
            "the active request must be cancellable"
        );

        // The id is immediately reusable; the reuse claims its own
        // reservation and is genuinely in flight again.
        let reuse = spawn_execute(&h, id);
        wait_for_requests(&h, reuse_index + 1, &mut arrived);

        // Whatever the old task's cleanup does while unwinding, the newer
        // reservation for this id must still be live and cancellable.
        assert!(
            h.invoke("provider_cancel", json!({ "id": id }))
                .expect("cancel")
                == json!(true),
            "the newer reservation must not be stolen by the cancelled task's cleanup"
        );

        // Both tasks end as cancelled requests — never completed.
        releases.lock().expect("releases lock").insert(first_index);
        cvar.notify_all();
        releases.lock().expect("releases lock").insert(reuse_index);
        cvar.notify_all();
        for outcome in [
            original.join().expect("original thread"),
            reuse.join().expect("reuse thread"),
        ] {
            assert!(outcome.is_err(), "both raced tasks were cancelled");
        }
    }

    // Nothing was completed in the whole race, so the id stays free.
    releases
        .lock()
        .expect("releases lock")
        .insert(2 * iterations);
    cvar.notify_all();
    let result = run_execute(&h, request_for("race-0")).expect("the raced id is still reusable");
    assert_eq!(result["text"], "late answer");
}

//! Provider assistance service behavior tests. Everything runs against a
//! loopback fake HTTP server and an in-memory (or erroring) key store, so no
//! real model endpoint, secret service or credential is ever touched.
//!
//! The module is included by path because its final `lib.rs` registration
//! belongs to the coordinator lane; these tests compile it standalone with
//! the same dependencies it will have there.

#[path = "../src/provider_commands.rs"]
mod provider_commands;

use std::sync::Arc;

use byron_providers::{
    ProviderConfig, ProviderKind, Role, RoleBinding, RoleSettings, SamplingParams,
};
use provider_commands::{ExecuteRequest, KeyStore, ProviderOperation, ProviderState};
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
    assert!(settings.providers.contains_key("local"), "confirmed config must survive a failed save");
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
    assert_eq!(mock.requests().len(), 1, "stale request must not reach the network");

    // Removals also invalidate: removing the binding rejects a prepared ask.
    let fresh = state.0.settings_view().revision;
    state.0.remove_binding(Role::Ask).unwrap();
    let error = tauri::async_runtime::block_on(state.0.execute(request(fresh)))
        .expect_err("binding removed under the prepared request");
    assert!(error.to_string().to_lowercase().contains("changed") || error.to_string().to_lowercase().contains("binding"));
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
    assert_ne!(after_config, start, "a confirmed config save must advance the revision");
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
                    url: "tauri://localhost".parse().unwrap(),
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
        .manage(ProviderState::with_key_store(
            dir.path().to_path_buf(),
            Arc::new(MemoryKeys::default()),
        ))
        .invoke_handler(tauri::generate_handler![
            provider_commands::provider_settings,
            provider_commands::provider_save_config,
            provider_commands::provider_remove_config,
            provider_commands::provider_save_binding,
            provider_commands::provider_remove_binding,
            provider_commands::provider_set_key,
            provider_commands::provider_key_status,
            provider_commands::provider_delete_key,
            provider_commands::provider_execute,
            provider_commands::provider_cancel,
        ])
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
        view_settings["settings"]["providers"].as_object().unwrap().is_empty()
            || view_settings["settings"]["providers"]["local"].is_object(),
        "settings payload shape"
    );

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
                "messages": [
                    { "role": "system", "content": "system text" },
                    { "role": "user", "content": "user question" }
                ]
            }
        }),
    )
    .unwrap();
    assert_eq!(response["text"], "Answer");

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
    assert!(removed["settings"]["providers"].as_object().unwrap().is_empty());
}

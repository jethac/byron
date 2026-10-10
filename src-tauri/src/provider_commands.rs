//! Optional model assistance backend (issue #2 assistance lane): provider
//! configuration, role bindings, OS-keychain keys, and the explicit
//! ask/critique/extract call path.
//!
//! Security posture:
//! - Provider settings persist to `<config_dir>/providers.json` as
//!   byron-providers `RoleSettings`. That format carries only a key
//!   *reference* (the keychain entry name), never a key value.
//! - API keys live in the OS keychain (`keyring`, service `byron`) and are
//!   read only at call time. They are never written to project files, logs,
//!   Debug output or error messages.
//! - A request is executed only with the messages the author approved: the
//!   frontend renders the exact preview and sends it back; the backend
//!   rejects the call when provider/model settings changed underneath it,
//!   clamps the output budget to the role binding, enforces a hard request
//!   size cap, and cancels cleanly.
//! - Every error is a plain, redacted string: no URL credentials, no key
//!   values, no provider response bodies.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use byron_providers::{
    CompletionRequest, CompletionResponse, Message, OpenAiCompatibleProvider, Provider,
    ProviderConfig, Role, RoleBinding, RoleSettings,
};
use byron_studio::{Confidence, Fact, FactObject, ProjectSnapshot, Provenance, StudioProject};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::{spawn, JoinHandle};
use tauri::State;

use crate::commands::StudioState;

/// Hard cap on the total character count of all approved messages. The
/// frontend bounds its context further; this is the backend backstop.
pub const MAX_REQUEST_CHARS: usize = 200_000;

const CONFIG_FILE: &str = "providers.json";
// Registration of ProviderState::new in main.rs belongs to the coordinator
// lane; until then the production key store is constructed only there.
#[allow(dead_code)]
const KEY_SERVICE: &str = "byron";

/// The three author-facing assistance operations and the pipeline role each
/// one is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOperation {
    Ask,
    Critique,
    Extract,
}

impl ProviderOperation {
    fn role(self) -> Role {
        match self {
            Self::Ask => Role::Ask,
            Self::Critique => Role::Critic,
            Self::Extract => Role::Extractor,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Critique => "critique",
            Self::Extract => "extraction",
        }
    }
}

/// The request the frontend sends back after the author reviewed and
/// approved a prepared preview. `provider` and `model` are echoes of what
/// was shown; the backend refuses to send when they no longer match the
/// live settings, so what was approved is what goes out.
#[derive(Debug, Clone, Deserialize)]
pub struct ExecuteRequest {
    pub request_id: String,
    pub operation: ProviderOperation,
    pub provider: String,
    pub model: String,
    pub max_output_tokens: u32,
    pub messages: Vec<Message>,
    /// Opaque revision of the provider configuration the request was
    /// prepared against. The backend refuses to send when the live
    /// revision has moved on.
    #[serde(default)]
    pub revision: u64,
    /// Where the approved context came from: the canonical project path
    /// and, for critique/extraction, the exact saved scene the preview
    /// sent. Recorded with the result so a scratch entry can never be
    /// captured or accepted into a different project or edited scene.
    pub origin: RequestOrigin,
}

/// The project/scene identity a prepared request belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOrigin {
    /// Canonical project path at prepare time. Empty means "no project
    /// was open", which the backend refuses to execute against.
    pub project_path: String,
    /// Critique/extraction only: the scene the saved text came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_id: Option<String>,
    /// Critique/extraction only: the exact saved scene text that was
    /// shown in the preview and sent to the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_text: Option<String>,
}

/// The outcome of an executed request, returned to the caller. Carries
/// the originating identity so the frontend's scratch entries are
/// visibly project-bound, and so delayed captures/acceptances can be
/// validated against the executed request instead of frontend claims.
#[derive(Debug, Clone, Serialize)]
pub struct ExecutedResult {
    pub request_id: String,
    pub operation: ProviderOperation,
    pub origin: RequestOrigin,
    pub provider: String,
    pub model: String,
    pub text: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// Backend record of a completed request, used to validate delayed
/// captures and suggestion acceptances. `model` is the model the
/// backend actually sent to — the trusted provenance value. For
/// extraction requests, `candidates` is the response parsed by the
/// backend itself: acceptances can only ever bind to these.
#[derive(Debug)]
struct ExecutedRecord {
    origin: RequestOrigin,
    operation: ProviderOperation,
    model: String,
    candidates: Vec<SuggestionPayload>,
    accepted: Mutex<HashSet<usize>>,
}

/// Bounded session memory of executed requests.
const EXECUTED_HISTORY: usize = 64;

/// Request to capture a completed response into the active project's
/// notebook. `project_path` must echo the request's originating project;
/// the backend verifies both against the actually open project under the
/// studio lock before writing anything.
#[derive(Debug, Clone, Deserialize)]
pub struct CaptureRequest {
    pub request_id: String,
    pub body: String,
    pub project_path: String,
}

/// One extraction suggestion as parsed by the frontend. Entity ids,
/// positions and text are model output: they are validated against the
/// project and never trusted (no ids, no existing-fact updates).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SuggestionPayload {
    pub subject: String,
    pub predicate: String,
    pub object: SuggestionObject,
    pub true_from: SuggestionPosition,
    pub revealed_at: SuggestionPosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum SuggestionObject {
    Entity { entity: String },
    Literal { literal: String },
}

/// Canon positions are `book.chapter.scene` — no paragraph index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SuggestionPosition {
    pub book: u16,
    pub chapter: u32,
    pub scene: u16,
}

/// Request to accept one extraction suggestion into canon. All identity
/// fields are verified under the studio lock against the executed
/// request and the actually saved scene before any write.
#[derive(Debug, Clone, Deserialize)]
pub struct AcceptSuggestion {
    pub request_id: String,
    pub suggestion_index: usize,
    pub suggestion: SuggestionPayload,
    pub project_path: String,
    pub scene_id: String,
    /// The scene text the author believes is saved; must match both the
    /// request origin and the project's current saved text.
    pub scene_text: String,
}

/// The current settings plus the opaque revision of the effective
/// provider configuration. Every successful settings change increments
/// the revision, so a prepared request can be refused the moment anything
/// under it (endpoint, key reference, temperature, budget, model) moved.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub settings: RoleSettings,
    pub revision: u64,
}

/// Key storage seam. The production store is the OS keychain; tests inject
/// fakes so no keychain and no real credential is ever touched.
pub trait KeyStore: Send + Sync {
    fn set(&self, name: &str, value: &str) -> anyhow::Result<()>;
    fn get(&self, name: &str) -> anyhow::Result<Option<String>>;
    fn delete(&self, name: &str) -> anyhow::Result<()>;
}

/// OS keychain store (durable DBus Secret Service on Linux, Keychain on
/// macOS, Credential Manager on Windows). Semantics match byron-providers'
/// keychain helpers: an empty value deletes, and reading a missing entry
/// is `None`, not an error.
#[allow(dead_code)] // constructed by ProviderState::new once main.rs registers the state
pub struct OsKeyStore;

impl KeyStore for OsKeyStore {
    fn set(&self, name: &str, value: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!name.trim().is_empty(), "key name must not be empty");
        let entry = keyring::Entry::new(KEY_SERVICE, name)
            .map_err(|error| anyhow::anyhow!("keychain unavailable: {error}"))?;
        if value.is_empty() {
            self.delete(name)
        } else {
            entry
                .set_password(value)
                .map_err(|error| anyhow::anyhow!("keychain operation failed: {error}"))
        }
    }

    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        anyhow::ensure!(!name.trim().is_empty(), "key name must not be empty");
        let entry = keyring::Entry::new(KEY_SERVICE, name)
            .map_err(|error| anyhow::anyhow!("keychain unavailable: {error}"))?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(anyhow::anyhow!("keychain operation failed: {error}")),
        }
    }

    fn delete(&self, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!name.trim().is_empty(), "key name must not be empty");
        let entry = keyring::Entry::new(KEY_SERVICE, name)
            .map_err(|error| anyhow::anyhow!("keychain unavailable: {error}"))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(anyhow::anyhow!("keychain operation failed: {error}")),
        }
    }
}

struct InFlight {
    handle: JoinHandle<()>,
}

/// Provider configuration, role bindings, keys and the execute path.
/// All mutable state is behind short-lived locks; nothing is held across
/// an await point.
pub struct ProviderService {
    config_path: PathBuf,
    book: Mutex<SettingsBook>,
    keys: Arc<dyn KeyStore>,
    /// Set when the persisted settings file exists but is unreadable. The
    /// service still runs from defaults and reports the problem instead of
    /// silently discarding the author's configuration.
    load_error: Mutex<Option<String>>,
    in_flight: Mutex<HashMap<String, InFlight>>,
    /// Session memory of completed requests, keyed by request id, used to
    /// validate delayed capture/acceptance identities.
    executed: Mutex<HashMap<String, ExecutedRecord>>,
    executed_order: Mutex<VecDeque<String>>,
}

#[derive(Clone)]
struct SettingsBook {
    settings: RoleSettings,
    revision: u64,
}

fn persist(config_path: &PathBuf, settings: &RoleSettings) -> anyhow::Result<()> {
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::anyhow!("provider settings directory is not writable: {error}")
        })?;
    }
    let bytes = serde_json::to_vec_pretty(settings)?;
    let temporary = config_path.with_extension(format!(
        "json.tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default()
    ));
    let result =
        std::fs::write(&temporary, &bytes).and_then(|()| std::fs::rename(&temporary, config_path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|error| anyhow::anyhow!("provider settings file is not writable: {error}"))
}

impl ProviderService {
    pub fn new(config_dir: PathBuf, keys: Arc<dyn KeyStore>) -> Self {
        let config_path = config_dir.join(CONFIG_FILE);
        let (settings, load_error) = match std::fs::read(&config_path) {
            // Only a missing file means fresh defaults. Every other read
            // failure is surfaced and the file is left untouched, so a
            // permission or I/O problem cannot silently reset the
            // author's configuration.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (RoleSettings::default(), None)
            }
            Err(error) => (
                RoleSettings::default(),
                Some(format!(
                    "The provider settings file could not be read ({error}); starting from defaults. The file is left untouched."
                )),
            ),
            Ok(bytes) => match serde_json::from_slice::<RoleSettings>(&bytes) {
                Ok(settings) => (settings, None),
                Err(error) => (
                    RoleSettings::default(),
                    Some(format!(
                        "The provider settings file could not be read ({error}); starting from defaults. Saving will replace it."
                    )),
                ),
            },
        };
        Self {
            config_path,
            book: Mutex::new(SettingsBook {
                settings,
                revision: 0,
            }),
            keys,
            load_error: Mutex::new(load_error),
            in_flight: Mutex::new(HashMap::new()),
            executed: Mutex::new(HashMap::new()),
            executed_order: Mutex::new(VecDeque::new()),
        }
    }

    /// A snapshot of the current settings. Serializes without any key
    /// material by construction (`key_ref` names only).
    pub fn settings(&self) -> RoleSettings {
        self.book.lock().expect("settings lock").settings.clone()
    }

    /// The settings plus the opaque revision they carry, for preparing
    /// requests that must be refused when settings move underneath them.
    pub fn settings_view(&self) -> SettingsView {
        let book = self.book.lock().expect("settings lock");
        SettingsView {
            settings: book.settings.clone(),
            revision: book.revision,
        }
    }

    pub fn load_error(&self) -> Option<String> {
        self.load_error.lock().expect("load error lock").clone()
    }

    /// Persist the current settings atomically and clear any earlier load
    /// error: a successful save replaces whatever was unreadable before.
    fn persist_settings(&self, settings: &RoleSettings) -> anyhow::Result<()> {
        persist(&self.config_path, settings)?;
        *self.load_error.lock().expect("load error lock") = None;
        Ok(())
    }

    pub fn save_config(&self, config: ProviderConfig) -> anyhow::Result<SettingsView> {
        let name = config.name.trim().to_string();
        anyhow::ensure!(!name.is_empty(), "Provider name is required");
        let model = config.model.trim().to_string();
        anyhow::ensure!(!model.is_empty(), "Provider model is required");
        // Reuse the compatible adapter's tested URL validation (http(s),
        // host, no userinfo/query/fragment; generic errors).
        OpenAiCompatibleProvider::new(&config.base_url, &model, None)
            .map_err(|error| anyhow::anyhow!("Provider endpoint is not usable: {error}"))?;

        // Transactional: mutate a candidate, persist it, and only then
        // swap it into the live settings under the same lock. A failed
        // persist leaves the previously confirmed settings in force.
        let mut book = self.book.lock().expect("settings lock");
        let mut candidate = book.settings.clone();
        candidate.providers.insert(
            name.clone(),
            ProviderConfig {
                name,
                model,
                ..config
            },
        );
        self.persist_settings(&candidate)?;
        book.revision += 1;
        book.settings = candidate;
        Ok(SettingsView {
            settings: book.settings.clone(),
            revision: book.revision,
        })
    }

    pub fn remove_config(&self, name: &str) -> anyhow::Result<SettingsView> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty(), "Provider name is required");
        let mut book = self.book.lock().expect("settings lock");
        let mut candidate = book.settings.clone();
        anyhow::ensure!(
            candidate.providers.remove(name).is_some(),
            "No provider named “{name}” is configured"
        );
        // A binding that points nowhere is a trap; drop it with the provider.
        candidate
            .bindings
            .retain(|_, binding| binding.provider != name);
        self.persist_settings(&candidate)?;
        book.revision += 1;
        book.settings = candidate;
        Ok(SettingsView {
            settings: book.settings.clone(),
            revision: book.revision,
        })
    }

    pub fn save_binding(&self, binding: RoleBinding) -> anyhow::Result<SettingsView> {
        anyhow::ensure!(
            binding.budget_tokens > 0,
            "Token budget must be greater than zero"
        );
        let model = binding.model.trim().to_string();
        anyhow::ensure!(!model.is_empty(), "Bound model is required");
        let provider = binding.provider.trim().to_string();
        // One lock covers provider-existence validation, candidate
        // mutation, persist and swap — no check-then-act gap.
        let mut book = self.book.lock().expect("settings lock");
        anyhow::ensure!(
            book.settings.providers.contains_key(provider.as_str()),
            "Bind the role to a configured provider first"
        );
        let mut candidate = book.settings.clone();
        candidate.bindings.insert(
            binding.role,
            RoleBinding {
                model,
                provider,
                ..binding
            },
        );
        self.persist_settings(&candidate)?;
        book.revision += 1;
        book.settings = candidate;
        Ok(SettingsView {
            settings: book.settings.clone(),
            revision: book.revision,
        })
    }

    pub fn remove_binding(&self, role: Role) -> anyhow::Result<SettingsView> {
        let mut book = self.book.lock().expect("settings lock");
        let mut candidate = book.settings.clone();
        anyhow::ensure!(
            candidate.bindings.remove(&role).is_some(),
            "No binding is configured for that role"
        );
        self.persist_settings(&candidate)?;
        book.revision += 1;
        book.settings = candidate;
        Ok(SettingsView {
            settings: book.settings.clone(),
            revision: book.revision,
        })
    }

    /// Store a key in the OS keychain. An empty value deletes the entry so
    /// settings UIs can clear a key with a blank field. The value is never
    /// logged, echoed or persisted anywhere else.
    pub async fn set_key(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let keys = Arc::clone(&self.keys);
        let name = name.trim().to_string();
        let value = value.to_string();
        tokio::task::spawn_blocking(move || keys.set(&name, &value))
            .await
            .map_err(|error| anyhow::anyhow!("keychain task failed: {error}"))?
    }

    /// Whether a key is stored under `name` — a boolean, never the key.
    pub async fn key_status(&self, name: &str) -> anyhow::Result<bool> {
        let keys = Arc::clone(&self.keys);
        let name = name.trim().to_string();
        let stored = tokio::task::spawn_blocking(move || keys.get(&name))
            .await
            .map_err(|error| anyhow::anyhow!("keychain task failed: {error}"))??;
        Ok(stored.is_some())
    }

    pub async fn delete_key(&self, name: &str) -> anyhow::Result<()> {
        let keys = Arc::clone(&self.keys);
        let name = name.trim().to_string();
        tokio::task::spawn_blocking(move || keys.delete(&name))
            .await
            .map_err(|error| anyhow::anyhow!("keychain task failed: {error}"))?
    }

    /// Execute an author-approved request. The approved `messages` go out
    /// verbatim; provider, model, budget and temperature come from the live
    /// role binding, and the echo is validated against it first.
    pub async fn execute(&self, request: ExecuteRequest) -> anyhow::Result<ExecutedResult> {
        anyhow::ensure!(
            !request.request_id.trim().is_empty(),
            "Provider request is missing its identifier"
        );
        let role = request.operation.role();
        let (binding, config) = {
            let settings = self.book.lock().expect("settings lock");
            // The request was prepared against a specific effective
            // configuration (endpoint, key reference, temperature, budget,
            // model). Any confirmed settings change since then invalidates
            // it — checked here, before any network activity.
            anyhow::ensure!(
                request.revision == settings.revision,
                "Provider settings changed since this request was prepared — review the request and send it again"
            );
            let binding = settings.settings.bindings.get(&role).cloned().ok_or_else(|| {
                anyhow::anyhow!(
                    "No provider binding is configured for the {} role — add one in Providers first",
                    request.operation.label()
                )
            })?;
            let config = settings.settings.providers.get(&binding.provider).cloned();
            (binding, config)
        };
        let config = config.ok_or_else(|| {
            anyhow::anyhow!(
                "The {} binding points at provider “{}”, which no longer exists — rebind the role",
                request.operation.label(),
                binding.provider
            )
        })?;

        // What was shown must be what is sent: refuse when the live
        // settings disagree with the prepared request's echo.
        anyhow::ensure!(
            request.provider == binding.provider && request.model == binding.model,
            "Provider settings changed since this request was prepared — review the request and send it again"
        );

        let total_chars: usize = request
            .messages
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        anyhow::ensure!(
            total_chars <= MAX_REQUEST_CHARS,
            "Provider request exceeds the maximum context size ({MAX_REQUEST_CHARS} characters)"
        );

        // The binding's budget is authoritative; the requested value can
        // only lower it, never exceed it.
        let max_output_tokens = request.max_output_tokens.min(binding.budget_tokens).max(1);
        let temperature = binding.params.temperature;

        // Key material is read from the keychain at call time only.
        let api_key = match &config.key_ref {
            Some(key_ref) => {
                let stored = self.keys.get(key_ref).map_err(|error| {
                    anyhow::anyhow!("The OS keychain could not be read: {error}")
                })?;
                Some(stored.ok_or_else(|| {
                    anyhow::anyhow!(
                        "No key is stored in the OS keychain for “{key_ref}” — set it in Providers first"
                    )
                })?)
            }
            None => None,
        };

        let provider = OpenAiCompatibleProvider::new(&config.base_url, &binding.model, api_key)?;
        let completion = CompletionRequest {
            messages: request.messages,
            max_output_tokens,
            temperature,
        };

        // Spawn so another command can abort the call; the approved payload
        // is sent exactly once and a cancelled call is fully discarded.
        let request_id = request.request_id.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let handle = spawn(async move {
            let result = provider.complete(completion).await;
            let _ = result_tx.send(result);
        });
        self.in_flight
            .lock()
            .expect("in-flight lock")
            .insert(request_id.clone(), InFlight { handle });

        let outcome = result_rx.await;
        self.in_flight
            .lock()
            .expect("in-flight lock")
            .remove(&request_id);

        let response: CompletionResponse = match outcome {
            Ok(result) => result?,
            Err(_closed) => anyhow::bail!("Provider request cancelled"),
        };

        let result = ExecutedResult {
            request_id,
            operation: request.operation,
            origin: request.origin,
            provider: request.provider,
            model: binding.model.clone(),
            text: response.text.clone(),
            input_tokens: response.input_tokens,
            output_tokens: response.output_tokens,
        };
        self.record_executed(
            result.request_id.clone(),
            ExecutedRecord {
                origin: result.origin.clone(),
                operation: result.operation,
                model: binding.model,
                candidates: match result.operation {
                    ProviderOperation::Extract => parse_wire_candidates(&response.text),
                    ProviderOperation::Ask | ProviderOperation::Critique => Vec::new(),
                },
                accepted: Mutex::new(HashSet::new()),
            },
        );
        Ok(result)
    }

    /// Remember a completed request so delayed captures and acceptances
    /// can be validated against what was actually executed (never against
    /// frontend or model claims). Bounded: the oldest records expire.
    fn record_executed(&self, request_id: String, record: ExecutedRecord) {
        let mut executed = self.executed.lock().expect("executed lock");
        let mut order = self.executed_order.lock().expect("executed order lock");
        if !executed.contains_key(&request_id) {
            order.push_back(request_id.clone());
            while order.len() > EXECUTED_HISTORY {
                if let Some(oldest) = order.pop_front() {
                    executed.remove(&oldest);
                }
            }
        }
        executed.insert(request_id, record);
    }

    /// A snapshot of a completed request's identity, for validating a
    /// delayed capture or acceptance.
    fn executed_identity(
        &self,
        request_id: &str,
    ) -> Option<(RequestOrigin, ProviderOperation, Vec<SuggestionPayload>)> {
        let executed = self.executed.lock().expect("executed lock");
        executed.get(request_id).map(|record| {
            (
                record.origin.clone(),
                record.operation,
                record.candidates.clone(),
            )
        })
    }

    /// The trusted model of a completed request — the one the backend
    /// actually sent to, not a frontend or model echo.
    fn executed_model(&self, request_id: &str) -> Option<String> {
        let executed = self.executed.lock().expect("executed lock");
        executed.get(request_id).map(|record| record.model.clone())
    }

    /// Marks one suggestion index as accepted. Returns false when the
    /// index was already accepted, so a repeated acceptance can never
    /// create a duplicate fact.
    fn mark_suggestion_accepted(&self, request_id: &str, index: usize) -> bool {
        let executed = self.executed.lock().expect("executed lock");
        match executed.get(request_id) {
            Some(record) => record.accepted.lock().expect("accepted lock").insert(index),
            None => false,
        }
    }

    /// Un-marks a suggestion acceptance after a failed canon write, so a
    /// transient error does not burn the author's acceptance.
    fn unmark_suggestion_accepted(&self, request_id: &str, index: usize) {
        let executed = self.executed.lock().expect("executed lock");
        if let Some(record) = executed.get(request_id) {
            record
                .accepted
                .lock()
                .expect("accepted lock")
                .remove(&index);
        }
    }

    /// Abort an in-flight request. Returns whether a task was aborted;
    /// cancelling an unknown or already-finished request is not an error.
    pub fn cancel(&self, request_id: &str) -> bool {
        let handle = self
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove(request_id)
            .map(|in_flight| in_flight.handle);
        match handle {
            Some(handle) => {
                handle.abort();
                true
            }
            None => false,
        }
    }
}

/// Tauri-managed provider assistance state.
pub struct ProviderState(pub Arc<ProviderService>);

impl ProviderState {
    /// Production state: OS keychain storage, settings in `config_dir`.
    #[allow(dead_code)] // used by main.rs once the coordinator registers the state
    pub fn new(config_dir: PathBuf) -> Self {
        Self(Arc::new(ProviderService::new(
            config_dir,
            Arc::new(OsKeyStore),
        )))
    }

    /// Test seam: an injected key store, so no OS keychain is touched.
    pub fn with_key_store(config_dir: PathBuf, keys: Arc<dyn KeyStore>) -> Self {
        Self(Arc::new(ProviderService::new(config_dir, keys)))
    }
}

// --------------------------------------------------------------- commands

#[tauri::command]
pub fn provider_settings(state: State<'_, ProviderState>) -> Result<SettingsView, String> {
    Ok(state.0.settings_view())
}

#[tauri::command]
pub async fn provider_save_config(
    config: ProviderConfig,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.save_config(config)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

#[tauri::command]
pub async fn provider_remove_config(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.remove_config(&name)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

#[tauri::command]
pub async fn provider_save_binding(
    binding: RoleBinding,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.save_binding(binding)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

#[tauri::command]
pub async fn provider_remove_binding(
    role: Role,
    state: State<'_, ProviderState>,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.remove_binding(role)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

#[tauri::command]
pub async fn provider_set_key(
    name: String,
    value: String,
    state: State<'_, ProviderState>,
) -> Result<(), String> {
    state
        .0
        .set_key(&name, &value)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn provider_key_status(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<bool, String> {
    state
        .0
        .key_status(&name)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn provider_delete_key(
    name: String,
    state: State<'_, ProviderState>,
) -> Result<(), String> {
    state
        .0
        .delete_key(&name)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn provider_execute(
    request: ExecuteRequest,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ExecutedResult, String> {
    // Snapshot check under a short-lived studio lock, released before any
    // network activity: the prepared request must still belong to the
    // actually open project and scene.
    verify_origin(&studio, &request.origin, request.operation)?;
    let service = Arc::clone(&state.0);
    service
        .execute(request)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn provider_cancel(id: String, state: State<'_, ProviderState>) -> Result<bool, String> {
    Ok(state.0.cancel(id.trim()))
}

// ------------------------------------------------- project-bound results

/// Verifies, under a short-lived studio lock, that the origin a prepared
/// request carries still matches the actually open project — and, for
/// critique/extraction, that the scene identity is complete and the saved
/// scene text is exactly what the preview showed. No lock is held past
/// this call.
fn verify_origin(
    studio: &StudioState,
    origin: &RequestOrigin,
    operation: ProviderOperation,
) -> Result<(), String> {
    if origin.project_path.trim().is_empty() {
        return Err("No project is open — assistance needs the project context".to_string());
    }
    let scene_id = origin
        .scene_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // Text is an exact version token: indentation, trailing newlines,
    // whitespace-only and empty saved scenes all remain valid identities.
    // Missing text is distinct from a present empty string.
    let scene_text = origin.scene_text.as_deref();
    if matches!(
        operation,
        ProviderOperation::Critique | ProviderOperation::Extract
    ) {
        // Critique and extraction are scene-bound: both identity fields
        // are required up front, never silently skipped.
        scene_id.ok_or_else(|| {
            "Critique and extraction need the scene they were prepared from — prepare the request again"
                .to_string()
        })?;
        scene_text.ok_or_else(|| {
            "Critique and extraction need the saved scene text they were prepared from — prepare the request again"
                .to_string()
        })?;
    }

    let guard = studio
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    let project = guard
        .as_ref()
        .ok_or_else(|| "No project open".to_string())?;
    ensure_same_project(project, &origin.project_path)?;
    if let (Some(scene_id), Some(scene_text)) = (scene_id, scene_text) {
        verify_saved_scene(project, scene_id, scene_text)?;
    }
    Ok(())
}

/// The project a request belongs to must be exactly the project that is
/// open now — same canonical path, no substitutions.
fn ensure_same_project(project: &StudioProject, expected_path: &str) -> Result<(), String> {
    if project.path().as_os_str() != std::path::Path::new(expected_path).as_os_str() {
        return Err(
            "The project changed since this request was prepared — reopen the project and prepare the request again"
                .to_string(),
        );
    }
    Ok(())
}

/// The saved scene must still be exactly the text the preview sent.
fn verify_saved_scene(
    project: &StudioProject,
    scene_id: &str,
    expected_text: &str,
) -> Result<(), String> {
    use byron_studio::SceneId;
    let scene = project
        .store()
        .scene(&SceneId::from_string(scene_id))
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The scene this request was prepared for no longer exists".to_string())?;
    if scene.text != expected_text {
        return Err(
            "The scene was edited since this request was prepared — review the request and prepare it again"
                .to_string(),
        );
    }
    Ok(())
}

/// Captures a completed provider response into the notebook of the
/// project it belongs to. The request identity, the caller's project
/// path and the actually open project must all agree under the studio
/// lock; anything else is rejected with no writes.
#[tauri::command]
pub fn provider_capture_result(
    capture: CaptureRequest,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let body = capture.body.trim().to_string();
    if body.is_empty() {
        return Err("Note cannot be empty".to_string());
    }
    let (origin, _operation, _candidates) = state
        .0
        .executed_identity(capture.request_id.trim())
        .ok_or_else(|| "Unknown or expired provider request — nothing was captured".to_string())?;

    let guard = studio
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    let project = guard
        .as_ref()
        .ok_or_else(|| "No project open".to_string())?;
    ensure_same_project(project, &origin.project_path)?;
    ensure_same_project(project, &capture.project_path)?;
    // Critique/extraction captures are scene-bound too: the source scene
    // must still be exactly the text the request was prepared from.
    if let (Some(scene_id), Some(scene_text)) = (&origin.scene_id, &origin.scene_text) {
        verify_saved_scene(project, scene_id, scene_text)?;
    }
    project
        .capture_note(&body)
        .map_err(|error| error.to_string())
}

/// Accepts one extraction suggestion into canon. Under the studio lock,
/// the executed request, the caller's identity and the saved scene must
/// all match; the backend then creates a brand-new fact with a
/// backend-generated id, trusted executed-request provenance and
/// `proposed` confidence. Model-supplied ids are ignored and existing
/// facts are never updated.
#[tauri::command]
pub fn provider_accept_suggestion(
    accept: AcceptSuggestion,
    state: State<'_, ProviderState>,
    studio: State<'_, StudioState>,
) -> Result<ProjectSnapshot, String> {
    let (origin, operation, candidates) = state
        .0
        .executed_identity(accept.request_id.trim())
        .ok_or_else(|| "Unknown or expired provider request — nothing was accepted".to_string())?;
    if operation != ProviderOperation::Extract {
        return Err("Only extraction responses can be accepted into canon".to_string());
    }

    let guard = studio
        .0
        .lock()
        .map_err(|_| "studio state poisoned".to_string())?;
    let project = guard
        .as_ref()
        .ok_or_else(|| "No project open".to_string())?;
    ensure_same_project(project, &origin.project_path)?;
    ensure_same_project(project, &accept.project_path)?;

    let origin_scene = origin.scene_id.clone();
    if origin_scene.as_deref() != Some(accept.scene_id.trim()) {
        return Err(
            "The scene this suggestion was extracted from is not the scene you are looking at — prepare the extraction again"
                .to_string(),
        );
    }
    verify_saved_scene(project, &accept.scene_id, &accept.scene_text)?;
    verify_saved_scene(
        project,
        &accept.scene_id,
        origin.scene_text.as_deref().unwrap_or(""),
    )?;

    // Acceptance binds to the candidate the backend itself parsed from
    // the executed response — never to a frontend- or model-asserted
    // payload. The caller's payload must match it exactly.
    let candidate = candidates.get(accept.suggestion_index).ok_or_else(|| {
        "That suggestion does not exist in the executed response — prepare the extraction again"
            .to_string()
    })?;
    if *candidate != normalize_suggestion(&accept.suggestion) {
        return Err(
            "This suggestion does not match the executed response — prepare the extraction again"
                .to_string(),
        );
    }

    if !state
        .0
        .mark_suggestion_accepted(&accept.request_id, accept.suggestion_index)
    {
        return Err("This suggestion has already been accepted".to_string());
    }

    let fact = build_accepted_fact(candidate, &state.0, &accept.request_id);
    match project.upsert_fact(fact) {
        Ok(snapshot) => Ok(snapshot),
        Err(error) => {
            state
                .0
                .unmark_suggestion_accepted(&accept.request_id, accept.suggestion_index);
            Err(error.to_string())
        }
    }
}

/// Builds the canon fact for an accepted suggestion: a fresh
/// backend-generated id, trusted executed-request model provenance, and
/// `proposed` confidence. The author promotes it explicitly later.
fn build_accepted_fact(
    suggestion: &SuggestionPayload,
    service: &Arc<ProviderService>,
    request_id: &str,
) -> Fact {
    use byron_studio::{EntityId, FactId, Position};
    let model = service.executed_model(request_id).unwrap_or_default();
    let to_position = |position: &SuggestionPosition| {
        Position::new(position.book, position.chapter, position.scene)
    };
    Fact {
        id: FactId::new(),
        subject: EntityId::from_string(suggestion.subject.trim()),
        predicate: suggestion.predicate.trim().to_string(),
        object: match &suggestion.object {
            SuggestionObject::Entity { entity } => {
                FactObject::Entity(EntityId::from_string(entity.trim()))
            }
            SuggestionObject::Literal { literal } => {
                FactObject::Literal(literal.trim().to_string())
            }
        },
        true_from: to_position(&suggestion.true_from),
        true_until: None,
        revealed_at: to_position(&suggestion.revealed_at),
        known_by: Vec::new(),
        provenance: Provenance::Extracted { model, chunk: None },
        confidence: Confidence::Proposed,
        note: String::new(),
        when: None,
    }
}

// ---------------------------------------------- extraction response parsing

/// A model-returned position: `{book,chapter,scene}` object or a
/// tolerant `b.c.s` string. Paragraph-level positions are not canon
/// positions and are rejected.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum WirePosition {
    Object { book: u16, chapter: u32, scene: u16 },
    Text(String),
}

impl WirePosition {
    fn to_position(&self) -> Option<SuggestionPosition> {
        match self {
            Self::Object {
                book,
                chapter,
                scene,
            } => Some(SuggestionPosition {
                book: *book,
                chapter: *chapter,
                scene: *scene,
            }),
            Self::Text(text) => {
                let parts: Vec<&str> = text.trim().split('.').collect();
                if parts.len() > 3 || parts.is_empty() {
                    return None;
                }
                let (mut book, mut chapter, mut scene) = (1u16, 0u32, 0u16);
                for (index, part) in parts.iter().enumerate() {
                    let value: u64 = part.trim().parse().ok()?;
                    if value > u32::MAX as u64 {
                        return None;
                    }
                    match index {
                        0 => book = value as u16,
                        1 => chapter = value as u32,
                        2 => scene = value as u16,
                        _ => return None,
                    }
                }
                Some(SuggestionPosition {
                    book,
                    chapter,
                    scene,
                })
            }
        }
    }
}

/// The candidate shape as the model may emit it, before normalization.
#[derive(Debug, Deserialize)]
struct WireCandidate {
    subject: String,
    predicate: String,
    object: SuggestionObject,
    true_from: WirePosition,
    revealed_at: WirePosition,
}

/// Parses the executed extraction response into the backend's own trusted
/// candidate list. Lenient like the frontend parser (object payload, bare
/// array, fenced JSON); unusable entries are dropped, garbage yields an
/// empty list so no acceptance can bind to anything.
fn parse_wire_candidates(response_text: &str) -> Vec<SuggestionPayload> {
    let stripped = response_text.trim();
    let stripped = stripped
        .strip_prefix("```json")
        .or_else(|| stripped.strip_prefix("```"))
        .unwrap_or(stripped)
        .trim_start();
    let stripped = stripped.strip_suffix("```").unwrap_or(stripped).trim();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(stripped) else {
        return Vec::new();
    };
    let list = match &value {
        serde_json::Value::Array(items) => Some(items.clone()),
        serde_json::Value::Object(map) => map.get("facts").and_then(|f| f.as_array()).cloned(),
        _ => None,
    };
    let Some(items) = list else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for item in items {
        let Ok(wire) = serde_json::from_value::<WireCandidate>(item) else {
            continue;
        };
        if let Some(payload) = normalize_wire_candidate(wire) {
            candidates.push(payload);
        }
    }
    candidates
}

fn normalize_wire_candidate(wire: WireCandidate) -> Option<SuggestionPayload> {
    let subject = wire.subject.trim().to_string();
    let predicate = wire.predicate.trim().to_string();
    if subject.is_empty() || predicate.is_empty() {
        return None;
    }
    let object = match wire.object {
        SuggestionObject::Entity { entity } => {
            let entity = entity.trim().to_string();
            if entity.is_empty() {
                return None;
            }
            SuggestionObject::Entity { entity }
        }
        SuggestionObject::Literal { literal } => {
            let literal = literal.trim().to_string();
            if literal.is_empty() {
                return None;
            }
            SuggestionObject::Literal { literal }
        }
    };
    Some(SuggestionPayload {
        subject,
        predicate,
        object,
        true_from: wire.true_from.to_position()?,
        revealed_at: wire.revealed_at.to_position()?,
    })
}

/// Normalizes a frontend-submitted suggestion so it can be compared with
/// the backend's cached candidate for the same index.
fn normalize_suggestion(suggestion: &SuggestionPayload) -> SuggestionPayload {
    SuggestionPayload {
        subject: suggestion.subject.trim().to_string(),
        predicate: suggestion.predicate.trim().to_string(),
        object: match &suggestion.object {
            SuggestionObject::Entity { entity } => SuggestionObject::Entity {
                entity: entity.trim().to_string(),
            },
            SuggestionObject::Literal { literal } => SuggestionObject::Literal {
                literal: literal.trim().to_string(),
            },
        },
        true_from: suggestion.true_from,
        revealed_at: suggestion.revealed_at,
    }
}

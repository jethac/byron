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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::runtime::{spawn, JoinHandle};
use byron_providers::{
    AnthropicProvider, CompletionRequest, CompletionResponse, Message, OpenAiCompatibleProvider,
    Provider, ProviderConfig, ProviderKind, Role, RoleBinding, RoleSettings,
};
use byron_studio::{Confidence, Fact, FactObject, ProjectSnapshot, Provenance, StudioProject};
use serde::{Deserialize, Serialize};

use crate::session::StudioState;

/// Hard cap on the total character count of all approved messages. The
/// frontend bounds its context further; this is the backend backstop.
pub const MAX_REQUEST_CHARS: usize = 200_000;

const CONFIG_FILE: &str = "providers.json";
// Registration of ProviderState::new in main.rs belongs to the coordinator
// lane; until then the production key store is constructed only there.
#[allow(dead_code)]
const KEY_SERVICE: &str = "byron";

/// The author-facing assistance operations and the pipeline role each
/// one is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOperation {
    Ask,
    Critique,
    Extract,
    Continue,
    Rewrite,
}

impl ProviderOperation {
    fn role(self) -> Role {
        match self {
            Self::Ask => Role::Ask,
            Self::Critique => Role::Critic,
            Self::Extract => Role::Extractor,
            Self::Continue | Self::Rewrite => Role::Drafter,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Critique => "critique",
            Self::Extract => "extraction",
            Self::Continue => "continue",
            Self::Rewrite => "rewrite",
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
    /// The abortable HTTP task, filled in right after it is spawned. It is
    /// absent only between the reservation and that fill step.
    handle: Option<JoinHandle<()>>,
    /// Distinguishes claims of the same request id: a finishing task may
    /// only release the in-flight slot it claimed itself, never one a
    /// later request has taken.
    generation: u64,
}

/// The trusted identity of an executed request, built from what the
/// backend itself sent — never from frontend or model echoes. It becomes
/// both the returned result's and the executed record's provenance.
struct ExecutedContext {
    operation: ProviderOperation,
    origin: RequestOrigin,
    provider: String,
    model: String,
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
    identity_sequence: AtomicU64,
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
            identity_sequence: AtomicU64::new(0),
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
        // Reuse the adapters' tested URL validation (http(s), host, no
        // userinfo/query/fragment; generic errors).
        let endpoint = match config.kind {
            ProviderKind::Anthropic => {
                AnthropicProvider::new(&config.base_url, &model, None).map(|_| ())
            }
            _ => OpenAiCompatibleProvider::new(&config.base_url, &model, None).map(|_| ()),
        };
        endpoint.map_err(|error| anyhow::anyhow!("Provider endpoint is not usable: {error}"))?;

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
    ///
    /// Request identities are exclusive: a request id that is currently in
    /// flight or already completed is refused before any network activity,
    /// so a duplicate send can never overwrite an active task handle or a
    /// completed response's cached identity/candidates. The settings
    /// validation runs first so a stale duplicate reports the settings
    /// change; the authoritative exclusivity check is the claim at the
    /// spawn below.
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

        // A request id that is currently in flight or already completed is
        // refused here (fast path) and, authoritatively, again at the
        // atomic claim below — never reaching the network.
        {
            let in_flight = self.in_flight.lock().expect("in-flight lock");
            let executed = self.executed.lock().expect("executed lock");
            Self::ensure_fresh_identity(&in_flight, &executed, &request.request_id)?;
        }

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

        let provider: Box<dyn Provider> = match config.kind {
            ProviderKind::Anthropic => Box::new(
                AnthropicProvider::new(&config.base_url, &binding.model, api_key)?
                    .with_context_window(config.context_window),
            ),
            _ => Box::new(OpenAiCompatibleProvider::new(
                &config.base_url,
                &binding.model,
                api_key,
            )?),
        };
        let completion = CompletionRequest {
            messages: request.messages,
            max_output_tokens,
            temperature,
        };

        // The identity is reserved BEFORE any task that can reach HTTP is
        // spawned: under one short lock the id is re-checked against
        // active and completed requests and a (handle-less) reservation is
        // inserted, so no other send can claim or start this id in the
        // meantime. Only then is the HTTP task spawned, and its handle is
        // attached to this reservation — or, if the reservation was
        // cancelled during the spawn, the orphaned task is aborted here.
        let request_id = request.request_id.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let generation = self.identity_sequence.fetch_add(1, Ordering::Relaxed);
        {
            let mut in_flight = self.in_flight.lock().expect("in-flight lock");
            let executed = self.executed.lock().expect("executed lock");
            Self::ensure_fresh_identity(&in_flight, &executed, &request_id)?;
            in_flight.insert(
                request_id.clone(),
                InFlight {
                    handle: None,
                    generation,
                },
            );
        }
        let handle = spawn(async move {
            let result = provider.complete(completion).await;
            let _ = result_tx.send(result);
        });
        {
            let mut in_flight = self.in_flight.lock().expect("in-flight lock");
            match in_flight.get_mut(&request_id) {
                Some(flight) if flight.generation == generation => flight.handle = Some(handle),
                // The reservation was cancelled while the task spawned:
                // cancel could not abort what did not exist yet, so this
                // task aborts itself. The oneshot then closes and the
                // caller below reports a cancelled request.
                _ => handle.abort(),
            }
        }

        let outcome = result_rx.await;
        let context = ExecutedContext {
            operation: request.operation,
            origin: request.origin,
            provider: request.provider,
            model: binding.model,
        };
        self.complete_execution(&request_id, generation, context, outcome)
    }

    /// Transfers a finished execution into its authoritative end state.
    ///
    /// On success, the completed identity moves into the executed cache
    /// and the in-flight slot is released in ONE ownership-checked
    /// critical section: the slot must still belong to this generation,
    /// otherwise the request was cancelled (its id possibly already
    /// reused) and the late response is refused outright — it can never
    /// poison or rewrite a newer reservation's cache record or accepted
    /// set. Error/cancellation outcomes release only their own
    /// reservation (generation-checked), leaving a newer claim intact.
    fn complete_execution<E>(
        &self,
        request_id: &str,
        generation: u64,
        context: ExecutedContext,
        outcome: Result<anyhow::Result<CompletionResponse>, E>,
    ) -> anyhow::Result<ExecutedResult> {
        let response: CompletionResponse = match outcome {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                self.release_in_flight(request_id, generation);
                return Err(error);
            }
            Err(_closed) => {
                self.release_in_flight(request_id, generation);
                anyhow::bail!("Provider request cancelled");
            }
        };

        let record = ExecutedRecord {
            origin: context.origin.clone(),
            operation: context.operation,
            model: context.model.clone(),
            candidates: match context.operation {
                ProviderOperation::Extract => parse_wire_candidates(&response.text),
                ProviderOperation::Ask
                | ProviderOperation::Critique
                | ProviderOperation::Continue
                | ProviderOperation::Rewrite => Vec::new(),
            },
            accepted: Mutex::new(HashSet::new()),
        };
        let result = ExecutedResult {
            request_id: request_id.to_string(),
            operation: context.operation,
            origin: context.origin,
            provider: context.provider,
            model: context.model,
            text: response.text.clone(),
            input_tokens: response.input_tokens,
            output_tokens: response.output_tokens,
        };

        {
            let mut in_flight = self.in_flight.lock().expect("in-flight lock");
            anyhow::ensure!(
                in_flight
                    .get(request_id)
                    .is_some_and(|flight| flight.generation == generation),
                "Provider request was cancelled after completing — its late response is discarded"
            );
            // The transfer is atomic while the in-flight lock is held:
            // insert the completed record and release the slot together,
            // in the service-wide in_flight -> executed lock order.
            {
                let mut executed = self.executed.lock().expect("executed lock");
                let mut order = self.executed_order.lock().expect("executed order lock");
                Self::insert_executed(&mut executed, &mut order, request_id.to_string(), record);
            }
            in_flight.remove(request_id);
        }
        Ok(result)
    }

    /// Releases the in-flight slot for a request id, but only if this
    /// task's claim is still the one stored: a cancelled task unwinding
    /// must never drop a later request's claim on the same id.
    fn release_in_flight(&self, request_id: &str, generation: u64) {
        let mut in_flight = self.in_flight.lock().expect("in-flight lock");
        if in_flight
            .get(request_id)
            .is_some_and(|flight| flight.generation == generation)
        {
            in_flight.remove(request_id);
        }
    }

    /// Inserts a completed record into the bounded executed book: the
    /// oldest records expire once the history exceeds its bound. The
    /// caller holds the executed and order locks.
    fn insert_executed(
        executed: &mut HashMap<String, ExecutedRecord>,
        order: &mut VecDeque<String>,
        request_id: String,
        record: ExecutedRecord,
    ) {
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

    /// Refuses a request id that is currently in flight or already
    /// completed. Neither case may be overwritten, and neither may reach
    /// the network; the caller holds both maps' locks.
    fn ensure_fresh_identity(
        in_flight: &HashMap<String, InFlight>,
        executed: &HashMap<String, ExecutedRecord>,
        request_id: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !in_flight.contains_key(request_id),
            "A provider request with this identifier is already in flight — wait for it to finish or cancel it"
        );
        anyhow::ensure!(
            !executed.contains_key(request_id),
            "This request identifier has already been executed — prepare a new request before sending again"
        );
        Ok(())
    }

    /// A snapshot of a completed request's identity, for validating a
    /// delayed capture or acceptance.
    pub(crate) fn executed_identity(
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

    /// Abort an in-flight request. Returns whether a request was
    /// cancelled; cancelling an unknown or already-finished request is not
    /// an error. A reservation whose task has not been attached yet is
    /// cancelled by removing it — the spawning task notices and aborts the
    /// orphaned task itself.
    pub fn cancel(&self, request_id: &str) -> bool {
        let handle = self
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove(request_id)
            .map(|in_flight| in_flight.handle);
        match handle {
            Some(Some(handle)) => {
                handle.abort();
                true
            }
            // Reserved but not spawned yet (or the spawn already noticed):
            // the reservation is gone, which is what cancelling means.
            Some(None) => true,
            None => false,
        }
    }
}

/// The shell's provider assistance state.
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

pub fn provider_settings(state: &ProviderState) -> Result<SettingsView, String> {
    Ok(state.0.settings_view())
}

pub async fn provider_save_config(
    config: ProviderConfig,
    state: &ProviderState,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.save_config(config)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

pub async fn provider_remove_config(
    name: String,
    state: &ProviderState,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.remove_config(&name)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

pub async fn provider_save_binding(
    binding: RoleBinding,
    state: &ProviderState,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.save_binding(binding)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

pub async fn provider_remove_binding(
    role: Role,
    state: &ProviderState,
) -> Result<SettingsView, String> {
    let service = Arc::clone(&state.0);
    match tokio::task::spawn_blocking(move || service.remove_binding(role)).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(error) => Err(format!("provider task failed: {error}")),
    }
}

pub async fn provider_set_key(
    name: String,
    value: String,
    state: &ProviderState,
) -> Result<(), String> {
    state
        .0
        .set_key(&name, &value)
        .await
        .map_err(|error| error.to_string())
}

pub async fn provider_key_status(name: String, state: &ProviderState) -> Result<bool, String> {
    state
        .0
        .key_status(&name)
        .await
        .map_err(|error| error.to_string())
}

pub async fn provider_delete_key(name: String, state: &ProviderState) -> Result<(), String> {
    state
        .0
        .delete_key(&name)
        .await
        .map_err(|error| error.to_string())
}

pub async fn provider_execute(
    request: ExecuteRequest,
    state: &ProviderState,
    studio: &StudioState,
) -> Result<ExecutedResult, String> {
    // Snapshot check under a short-lived studio lock, released before any
    // network activity: the prepared request must still belong to the
    // actually open project and scene.
    verify_origin(studio, &request.origin, request.operation)?;
    let service = Arc::clone(&state.0);
    service
        .execute(request)
        .await
        .map_err(|error| error.to_string())
}

pub fn provider_cancel(id: String, state: &ProviderState) -> Result<bool, String> {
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
        ProviderOperation::Critique
            | ProviderOperation::Extract
            | ProviderOperation::Continue
            | ProviderOperation::Rewrite
    ) {
        // Scene-bound operations: both identity fields are required up front,
        // never silently skipped.
        scene_id.ok_or_else(|| {
            "Scene assistance needs the scene it was prepared from — prepare the request again"
                .to_string()
        })?;
        scene_text.ok_or_else(|| {
            "Scene assistance needs the saved scene text it was prepared from — prepare the request again"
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
pub fn provider_capture_result(
    capture: CaptureRequest,
    state: &ProviderState,
    studio: &StudioState,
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
pub fn provider_accept_suggestion(
    accept: AcceptSuggestion,
    state: &ProviderState,
    studio: &StudioState,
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

// ------------------------------------------------------- finalization unit
//
// Deterministic state-machine tests for the ownership-checked transfer of
// a finished execution into the executed cache (review 22:15:10Z). The
// integration suites prove the real execute path; here the exact
// cancel/reuse/finalize interleavings are constructed directly so no
// timing sleeps are needed.

#[cfg(test)]
mod finalization_tests {
    use super::*;

    /// A keychain that is never touched: these tests never execute a
    /// request, they drive the finalization state machine directly.
    struct NoKeys;

    impl KeyStore for NoKeys {
        fn set(&self, _name: &str, _value: &str) -> anyhow::Result<()> {
            anyhow::bail!("no keychain in this test")
        }
        fn get(&self, _name: &str) -> anyhow::Result<Option<String>> {
            anyhow::bail!("no keychain in this test")
        }
        fn delete(&self, _name: &str) -> anyhow::Result<()> {
            anyhow::bail!("no keychain in this test")
        }
    }

    fn service() -> (ProviderService, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        (
            ProviderService::new(dir.path().to_path_buf(), Arc::new(NoKeys)),
            dir,
        )
    }

    fn reserve(service: &ProviderService, id: &str, generation: u64) {
        service.in_flight.lock().expect("in-flight lock").insert(
            id.to_string(),
            InFlight {
                handle: None,
                generation,
            },
        );
    }

    fn extraction(text: &str) -> Result<anyhow::Result<CompletionResponse>, ()> {
        Ok(Ok(CompletionResponse {
            text: text.to_string(),
            model: "wire-model".to_string(),
            input_tokens: Some(1),
            output_tokens: Some(2),
        }))
    }

    fn cancel_signal() -> Result<anyhow::Result<CompletionResponse>, ()> {
        Err(())
    }

    const EXTRACT_STALE: &str = "{\"facts\":[{\"subject\":\"e1\",\"predicate\":\"stale\",\"object\":{\"literal\":\"poison\"},\"true_from\":\"1.1.1\",\"revealed_at\":\"1.1.1\"}]}";
    const EXTRACT_FRESH: &str = "{\"facts\":[{\"subject\":\"e1\",\"predicate\":\"fresh\",\"object\":{\"literal\":\"ok\"},\"true_from\":\"1.1.1\",\"revealed_at\":\"1.1.1\"}]}";

    /// The review's exact trace: the response is already in the channel
    /// when the cancel lands; a same-id retry claims a newer generation.
    /// The old generation's success must be refused outright — it can
    /// neither poison the newer reservation nor write any record — and
    /// the newer completion must remain the single authoritative record.
    #[test]
    fn stale_success_after_cancel_cannot_poison_a_newer_reservation() {
        let (service, _dir) = service();
        // Generation 7 is in flight; its cancel removes the slot and a
        // retry immediately claims generation 8.
        reserve(&service, "final-1", 7);
        service
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove("final-1");
        reserve(&service, "final-1", 8);

        // The stale generation-7 success arrives: refused, nothing recorded.
        let error = service
            .complete_execution(
                "final-1",
                7,
                ExecutedContext {
                    operation: ProviderOperation::Extract,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "old-model".to_string(),
                },
                extraction(EXTRACT_STALE),
            )
            .expect_err("a cancelled completion must be discarded");
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert!(
            service
                .executed
                .lock()
                .expect("executed lock")
                .get("final-1")
                .is_none(),
            "the stale response must not be recorded"
        );
        assert_eq!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-1")
                .expect("the newer reservation must be untouched")
                .generation,
            8
        );

        // The live generation-8 completion is the only authoritative record.
        let result = service
            .complete_execution(
                "final-1",
                8,
                ExecutedContext {
                    operation: ProviderOperation::Extract,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "new-model".to_string(),
                },
                extraction(EXTRACT_FRESH),
            )
            .expect("the live completion is recorded");
        assert_eq!(result.model, "new-model");
        let executed = service.executed.lock().expect("executed lock");
        let record = executed.get("final-1").expect("recorded once");
        assert_eq!(record.model, "new-model");
        assert_eq!(record.candidates.len(), 1);
        assert_eq!(record.candidates[0].predicate, "fresh");
        assert!(
            "stale" != record.candidates[0].predicate,
            "the stale completion never rewrote the record"
        );
        assert!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-1")
                .is_none(),
            "the transfer released the slot together with the record"
        );
    }

    /// The overwrite variant of the race: the newer generation completes
    /// and is recorded first, and the stale generation's success arrives
    /// afterwards. It must be refused — the recorded identity, candidates
    /// and accepted set stay the newer completion's.
    #[test]
    fn stale_success_arriving_after_the_new_record_cannot_overwrite_it() {
        let (service, _dir) = service();
        reserve(&service, "final-4", 11);
        service
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove("final-4");
        reserve(&service, "final-4", 12);

        // The newer generation completes and owns the authoritative record.
        service
            .complete_execution(
                "final-4",
                12,
                ExecutedContext {
                    operation: ProviderOperation::Extract,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "new-model".to_string(),
                },
                extraction(EXTRACT_FRESH),
            )
            .expect("the live completion is recorded");
        assert!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-4")
                .is_none(),
            "the live completion released its own slot"
        );

        // The stale generation-11 success arrives late: refused outright.
        let error = service
            .complete_execution(
                "final-4",
                11,
                ExecutedContext {
                    operation: ProviderOperation::Extract,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "old-model".to_string(),
                },
                extraction(EXTRACT_STALE),
            )
            .expect_err("a stale completion must be discarded");
        assert!(error.to_string().contains("cancelled"), "{error}");
        let executed = service.executed.lock().expect("executed lock");
        let record = executed
            .get("final-4")
            .expect("exactly one authoritative record");
        assert_eq!(record.model, "new-model");
        assert_eq!(record.candidates.len(), 1);
        assert_eq!(record.candidates[0].predicate, "fresh");
    }

    /// A cancellation signal releases only its own reservation: a newer
    /// claim on the same id survives, and no completed record exists for
    /// a request that was cancelled — so the id stays reusable.
    #[test]
    fn cancellation_releases_only_its_own_reservation() {
        let (service, _dir) = service();
        reserve(&service, "final-2", 3);
        service
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove("final-2");
        reserve(&service, "final-2", 4);

        // The cancelled generation's signal arrives: its cleanup must not
        // drop the newer reservation.
        let error = service
            .complete_execution(
                "final-2",
                3,
                ExecutedContext {
                    operation: ProviderOperation::Ask,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "model".to_string(),
                },
                cancel_signal(),
            )
            .expect_err("cancelled");
        assert!(error.to_string().contains("cancel"), "{error}");
        assert_eq!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-2")
                .expect("the newer reservation must survive the stale cleanup")
                .generation,
            4
        );
        assert!(service
            .executed
            .lock()
            .expect("executed lock")
            .get("final-2")
            .is_none());

        // The live generation completes normally and releases its slot.
        service
            .complete_execution(
                "final-2",
                4,
                ExecutedContext {
                    operation: ProviderOperation::Ask,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "model".to_string(),
                },
                extraction("done"),
            )
            .expect("live completion");
        assert!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-2")
                .is_none(),
            "the live completion released its own slot"
        );
    }

    /// An HTTP failure releases only its own reservation too, and a
    /// failed request is never recorded — its id remains free.
    #[test]
    fn failed_completions_release_only_their_own_reservation() {
        let (service, _dir) = service();
        reserve(&service, "final-3", 2);
        service
            .in_flight
            .lock()
            .expect("in-flight lock")
            .remove("final-3");
        reserve(&service, "final-3", 5);

        let error = service
            .complete_execution(
                "final-3",
                2,
                ExecutedContext {
                    operation: ProviderOperation::Ask,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "model".to_string(),
                },
                Ok::<anyhow::Result<CompletionResponse>, ()>(Err(anyhow::anyhow!(
                    "provider request failed with HTTP status 500"
                ))),
            )
            .expect_err("HTTP failure");
        assert!(error.to_string().contains("500"), "{error}");
        assert_eq!(
            service
                .in_flight
                .lock()
                .expect("in-flight lock")
                .get("final-3")
                .expect("the newer reservation must survive the stale cleanup")
                .generation,
            5
        );
        assert!(service
            .executed
            .lock()
            .expect("executed lock")
            .get("final-3")
            .is_none());

        service
            .complete_execution(
                "final-3",
                5,
                ExecutedContext {
                    operation: ProviderOperation::Ask,
                    origin: RequestOrigin::default(),
                    provider: "local".to_string(),
                    model: "model".to_string(),
                },
                extraction("ok"),
            )
            .expect("live completion");
        assert!(service
            .executed
            .lock()
            .expect("executed lock")
            .get("final-3")
            .is_some());
    }
}

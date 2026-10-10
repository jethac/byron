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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use byron_providers::{
    CompletionRequest, CompletionResponse, Message, OpenAiCompatibleProvider, Provider,
    ProviderConfig, Role, RoleBinding, RoleSettings,
};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::{spawn, JoinHandle};
use tauri::State;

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
        candidate
            .providers
            .insert(name.clone(), ProviderConfig { name, model, ..config });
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
    pub async fn execute(&self, request: ExecuteRequest) -> anyhow::Result<CompletionResponse> {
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

        match outcome {
            Ok(result) => result,
            Err(_closed) => anyhow::bail!("Provider request cancelled"),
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
) -> Result<CompletionResponse, String> {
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

//! Byron's settings screen (B-47): the theme, the model providers, which
//! provider each role uses, and the keys, in one place.
//!
//! Settings belong to the machine, not to a project, so they are not
//! registry actions: an agent working in a project session cannot read or
//! change them, and a key never passes through an action's arguments or
//! results. Keys go to the OS keychain through [`ProviderState`]; this
//! model only ever learns whether one is stored.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use byron_providers::roles::{ProviderConfig, ProviderKind, Role, RoleBinding, SamplingParams};

use crate::provider::{KeyStore, ProviderState};

/// Every role a provider can be bound to, with the word the screen uses.
pub const ROLES: [(Role, &str); 7] = [
    (Role::Planner, "planner"),
    (Role::Drafter, "drafter"),
    (Role::Critic, "critic"),
    (Role::Checker, "checker"),
    (Role::Extractor, "extractor"),
    (Role::Ask, "ask"),
    (Role::Embedder, "embedder"),
];

/// Where Byron keeps its machine settings (providers, preferences): the
/// folder the former Tauri build used, `com.jethac.byron` under the
/// platform's config folder. The desktop app, `byron do` and `byron mcp`
/// share it, so a provider set up in the app is the one the command line
/// uses.
pub fn default_dir() -> std::path::PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(std::path::PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
            })
    };
    base.unwrap_or_else(std::env::temp_dir)
        .join("com.jethac.byron")
}

/// The machine's model settings, with keys in the OS keychain.
pub fn machine_provider() -> ProviderState {
    ProviderState::new(default_dir())
}

pub fn role_from(word: &str) -> Option<Role> {
    ROLES.iter().find(|(_, w)| *w == word).map(|(r, _)| *r)
}

pub fn role_word(role: Role) -> &'static str {
    ROLES
        .iter()
        .find(|(r, _)| *r == role)
        .map(|(_, w)| *w)
        .unwrap_or("?")
}

/// One configured provider, as the screen lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    pub name: String,
    pub base_url: String,
    pub model: String,
    /// The keychain entry's name, if the provider needs a key.
    pub key_ref: Option<String>,
    /// Whether a key is stored under `key_ref`. Never the key.
    pub key_stored: bool,
}

/// One role and the provider it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRow {
    pub role: String,
    pub provider: String,
    pub model: String,
    pub budget_tokens: u32,
}

pub struct Settings {
    provider: ProviderState,
    pub providers: Vec<ProviderRow>,
    pub bindings: Vec<BindingRow>,
    /// The last refusal; a later success clears it.
    pub error: Option<String>,
}

impl Settings {
    pub fn new(provider: ProviderState) -> Self {
        let mut settings = Self {
            provider,
            providers: Vec::new(),
            bindings: Vec::new(),
            error: None,
        };
        settings.refresh();
        settings.error = settings.provider.0.load_error();
        settings
    }

    /// Read the settings again, with whether each provider's key is stored.
    pub fn refresh(&mut self) {
        let view = self.provider.0.settings();
        self.providers = view
            .providers
            .values()
            .map(|p| ProviderRow {
                name: p.name.clone(),
                base_url: p.base_url.clone(),
                model: p.model.clone(),
                key_ref: p.key_ref.clone(),
                key_stored: p.key_ref.as_deref().is_some_and(|key| {
                    crate::runtime::block_on(self.provider.0.key_status(key)).unwrap_or(false)
                }),
            })
            .collect();
        self.bindings = view
            .bindings
            .values()
            .map(|b| BindingRow {
                role: role_word(b.role).to_string(),
                provider: b.provider.clone(),
                model: b.model.clone(),
                budget_tokens: b.budget_tokens,
            })
            .collect();
    }

    fn done(&mut self, result: Result<(), String>) -> Result<(), String> {
        self.error = result.clone().err();
        self.refresh();
        result
    }

    /// Add or change an OpenAI-compatible provider. `key_ref` empty means
    /// it needs no key (a local server).
    pub fn save_provider(
        &mut self,
        name: &str,
        base_url: &str,
        model: &str,
        key_ref: &str,
    ) -> Result<(), String> {
        let key_ref = key_ref.trim();
        let result = self
            .provider
            .0
            .save_config(ProviderConfig {
                name: name.trim().to_string(),
                kind: ProviderKind::OpenAiCompatible,
                base_url: base_url.trim().to_string(),
                model: model.trim().to_string(),
                key_ref: (!key_ref.is_empty()).then(|| key_ref.to_string()),
                context_window: None,
            })
            .map(|_| ())
            .map_err(|e| e.to_string());
        self.done(result)
    }

    pub fn remove_provider(&mut self, name: &str) -> Result<(), String> {
        let result = self
            .provider
            .0
            .remove_config(name)
            .map(|_| ())
            .map_err(|e| e.to_string());
        self.done(result)
    }

    /// Store a provider's key in the keychain under its `key_ref`. An
    /// empty value removes the stored key. The value is not kept here.
    pub fn set_key(&mut self, provider: &str, value: &str) -> Result<(), String> {
        let Some(key_ref) = self
            .providers
            .iter()
            .find(|p| p.name == provider)
            .and_then(|p| p.key_ref.clone())
        else {
            return self.done(Err(format!(
                "{provider} has no key name. Give it one and save the provider first."
            )));
        };
        let result = crate::runtime::block_on(self.provider.0.set_key(&key_ref, value))
            .map_err(|e| e.to_string());
        self.done(result)
    }

    /// Use `provider` for `role`, with its model and a token budget.
    pub fn bind_role(&mut self, role: &str, provider: &str, budget: &str) -> Result<(), String> {
        let Some(role) = role_from(role) else {
            return self.done(Err(format!("There is no role called {role}.")));
        };
        let Some(model) = self
            .providers
            .iter()
            .find(|p| p.name == provider)
            .map(|p| p.model.clone())
        else {
            return self.done(Err(format!("There is no provider called {provider}.")));
        };
        let Ok(budget_tokens) = budget.trim().parse::<u32>() else {
            return self.done(Err(format!(
                "The budget is {budget:?}; give a whole number of tokens."
            )));
        };
        let result = self
            .provider
            .0
            .save_binding(RoleBinding {
                role,
                provider: provider.to_string(),
                model,
                budget_tokens,
                params: SamplingParams::default(),
            })
            .map(|_| ())
            .map_err(|e| e.to_string());
        self.done(result)
    }

    pub fn unbind_role(&mut self, role: &str) -> Result<(), String> {
        let Some(role) = role_from(role) else {
            return self.done(Err(format!("There is no role called {role}.")));
        };
        let result = self
            .provider
            .0
            .remove_binding(role)
            .map(|_| ())
            .map_err(|e| e.to_string());
        self.done(result)
    }
}

/// A key store in memory, for the self-test and tests: no OS keychain and
/// no real credential is touched.
#[derive(Default)]
pub struct MemoryKeys(Mutex<BTreeMap<String, String>>);

impl KeyStore for MemoryKeys {
    fn set(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let mut keys = self.0.lock().expect("keys lock");
        if value.is_empty() {
            keys.remove(name);
        } else {
            keys.insert(name.to_string(), value.to_string());
        }
        Ok(())
    }
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(self.0.lock().expect("keys lock").get(name).cloned())
    }
    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.0.lock().expect("keys lock").remove(name);
        Ok(())
    }
}

impl MemoryKeys {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

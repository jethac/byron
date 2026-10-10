//! Optional OS-keychain helpers for provider API keys.
//!
//! Enabled with the `keyring` feature. Keys live in the platform
//! credential store — the DBus Secret Service (gnome-keyring/KWallet) on
//! Linux (durable across reboots; the session-only kernel keyutils
//! backend is deliberately not enabled), Keychain on macOS, Credential
//! Manager on Windows — and never in project files. Entries are keyed by
//! a caller-chosen name such as `openai` under the single `byron`
//! service name.
//!
//! `keyring` calls block, so each runs on a blocking task; the helpers
//! are async and safe to call from an async context.

#![cfg(feature = "keyring")]

use crate::ApiKey;

/// Service name every Byron credential is stored under.
const SERVICE: &str = "byron";

async fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, keyring::Error> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|err| anyhow::anyhow!("keychain task failed: {err}"))?
        .map_err(|err| anyhow::anyhow!("keychain operation failed: {err}"))
}

/// Store an API key in the OS keychain. An empty value deletes the entry,
/// so settings UIs can clear a key by submitting a blank field.
pub async fn set_key(name: &str, value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.trim().is_empty(), "key name must be non-empty");
    let name = name.to_string();
    if value.is_empty() {
        return delete_key(&name).await;
    }
    let value = value.to_string();
    run_blocking(move || keyring::Entry::new(SERVICE, &name)?.set_password(&value)).await
}

/// Read the API key stored under `name`. Returns `None` when unset.
pub async fn get_key(name: &str) -> anyhow::Result<Option<String>> {
    anyhow::ensure!(!name.trim().is_empty(), "key name must be non-empty");
    let name = name.to_string();
    tokio::task::spawn_blocking(
        move || match keyring::Entry::new(SERVICE, &name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err),
        },
    )
    .await
    .map_err(|err| anyhow::anyhow!("keychain task failed: {err}"))?
    .map_err(|err| anyhow::anyhow!("keychain operation failed: {err}"))
}

/// Delete the API key stored under `name`. Succeeds when no entry exists.
pub async fn delete_key(name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.trim().is_empty(), "key name must be non-empty");
    let name = name.to_string();
    tokio::task::spawn_blocking(move || {
        match keyring::Entry::new(SERVICE, &name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err),
        }
    })
    .await
    .map_err(|err| anyhow::anyhow!("keychain task failed: {err}"))?
    .map_err(|err| anyhow::anyhow!("keychain operation failed: {err}"))
}

/// Load the key for `name` from the keychain and construct a provider
/// whose base URL and model come from the stored configuration.
pub async fn open_ai_compatible_with_keychain_key(
    base_url: &str,
    model: &str,
    key_name: &str,
) -> anyhow::Result<crate::OpenAiCompatibleProvider> {
    let key = get_key(key_name).await?;
    crate::OpenAiCompatibleProvider::new(base_url, model, key)
}

#[allow(dead_code)]
fn key_type_is_debug_safe() {
    let _ = format!("{:?}", ApiKey(Some("unused".to_string())));
}

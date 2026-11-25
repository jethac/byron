//! B-47: the settings model. Providers, keys and roles in one place; a key
//! goes to the key store and nowhere else.

use byron_app::provider::ProviderState;
use byron_app::settings::{MemoryKeys, Settings};

#[test]
fn providers_keys_and_roles_are_kept_and_a_key_is_never_written_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let keys = MemoryKeys::shared();
    let mut settings = Settings::new(ProviderState::with_key_store(
        dir.path().to_path_buf(),
        keys.clone(),
    ));
    assert!(settings.providers.is_empty() && settings.error.is_none());

    settings
        .save_provider("local", "http://127.0.0.1:9/v1", "m1", "byron-test-key")
        .unwrap();
    assert_eq!(settings.providers.len(), 1);
    assert!(!settings.providers[0].key_stored);

    // A bad endpoint is refused and the list is unchanged.
    let refused = settings
        .save_provider("bad", "not a url", "m", "")
        .unwrap_err();
    assert!(refused.contains("endpoint"), "{refused}");
    assert_eq!(settings.error.as_deref(), Some(refused.as_str()));
    assert_eq!(settings.providers.len(), 1);

    let secret = "sk-test-0123456789";
    settings.set_key("local", secret).unwrap();
    assert!(settings.providers[0].key_stored);
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default();
        assert!(!text.contains(secret), "a settings file holds the key");
    }
    // A provider with no key name cannot take a key.
    settings
        .save_provider("open", "http://127.0.0.1:9/v1", "m2", "")
        .unwrap();
    assert!(settings
        .set_key("open", secret)
        .unwrap_err()
        .contains("no key name"));

    settings.bind_role("drafter", "local", "2000").unwrap();
    assert_eq!(settings.bindings.len(), 1);
    assert_eq!(
        (
            settings.bindings[0].role.as_str(),
            settings.bindings[0].model.as_str()
        ),
        ("drafter", "m1")
    );
    assert!(settings.bind_role("drafter", "local", "lots").is_err());
    assert!(settings.bind_role("poet", "local", "10").is_err());
    settings.unbind_role("drafter").unwrap();
    assert!(settings.bindings.is_empty());

    // A second start reads the same settings back, and the key is there.
    let again = Settings::new(ProviderState::with_key_store(
        dir.path().to_path_buf(),
        keys,
    ));
    assert_eq!(again.providers.len(), 2);
    assert!(again
        .providers
        .iter()
        .any(|p| p.name == "local" && p.key_stored));

    // An empty key removes it.
    settings.set_key("local", "").unwrap();
    assert!(
        !settings
            .providers
            .iter()
            .find(|p| p.name == "local")
            .unwrap()
            .key_stored
    );
}

/// ProvidersPanel "shows a settings load error" (ported when the React app
/// was removed): a corrupt settings file is reported, not silently reset,
/// and a save replaces it.
#[test]
fn a_corrupt_settings_file_is_reported_and_a_save_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("providers.json");
    std::fs::write(&file, b"{not json").unwrap();
    let mut settings = Settings::new(ProviderState::with_key_store(
        dir.path().to_path_buf(),
        MemoryKeys::shared(),
    ));
    assert!(settings.error.is_some(), "the load error is shown");
    assert!(settings.providers.is_empty());
    assert_eq!(std::fs::read(&file).unwrap(), b"{not json", "left alone");

    settings
        .save_provider("local", "http://127.0.0.1:9/v1", "m1", "")
        .unwrap();
    assert!(settings.error.is_none());
    assert_eq!(settings.providers.len(), 1);
}

/// A key store that always fails, standing in for a missing or locked OS
/// keychain.
struct BrokenKeys;

impl byron_app::provider::KeyStore for BrokenKeys {
    fn set(&self, _: &str, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("keychain unavailable")
    }
    fn get(&self, _: &str) -> anyhow::Result<Option<String>> {
        anyhow::bail!("keychain unavailable")
    }
    fn delete(&self, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("keychain unavailable")
    }
}

/// ProvidersPanel "shows a keychain failure" (ported when the React app was
/// removed): the failure is reported and never echoes the key.
#[test]
fn a_keychain_failure_is_reported_without_echoing_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::new(ProviderState::with_key_store(
        dir.path().to_path_buf(),
        std::sync::Arc::new(BrokenKeys),
    ));
    settings
        .save_provider("local", "http://127.0.0.1:9/v1", "m1", "byron-test-key")
        .unwrap();
    let secret = "sk-test-0123456789";
    let error = settings.set_key("local", secret).unwrap_err();
    assert!(error.contains("keychain"), "{error}");
    assert!(!error.contains(secret));
    let shown = settings.error.clone().expect("the error is shown");
    assert!(!shown.contains(secret));
    assert!(!settings.providers[0].key_stored);
}

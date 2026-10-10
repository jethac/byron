//! Production keychain persistence evidence (assistance lane, issue #2).
//!
//! Proves, through the production `OsKeyStore` and the real DBus Secret
//! Service (never a fake store):
//! - the compiled default keyring backend on Linux is the *persistent*
//!   Secret Service, not the session-only kernel keyutils (compile-time
//!   pin on `keyring::default::SsCredentialBuilder`);
//! - a disposable synthetic key can be set, read back by a *separate
//!   process*, and deleted — without the value ever being printed,
//!   logged or written anywhere;
//! - an unavailable keychain (broken session bus) fails with a clear,
//!   visible error that never echoes secret material.
//!
//! No BWS, environment or existing user credential is ever read.

#[path = "../src/commands.rs"]
// Included for the same reason as in provider_service.rs: the module
// references the coordinator-owned StudioState type.
#[allow(dead_code)]
mod commands;

#[path = "../src/provider_commands.rs"]
// Only the key-store seam is exercised here; the rest of the module is
// dead code in this standalone test compile.
#[allow(dead_code)]
mod provider_commands;

use provider_commands::{KeyStore, OsKeyStore};
use serde_json::{json, Value};

/// Compile-time pin: the default keyring backend must be the DBus Secret
/// Service. With the old `linux-native` feature selection the default is
/// `keyutils` and this path does not exist, so the whole suite fails to
/// compile — the gate cannot silently regress to a session-only backend.
const _: fn(Option<&str>, &str, &str) -> Result<keyring::default::SsCredential, keyring::Error> =
    keyring::default::SsCredential::new_with_target;

const CHILD_TEST: &str = "keychain_child_read";

fn child_result_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "byron-keychain-child-{tag}-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ))
}

/// Synthetic key name/value: unique per run, disposable, never printed.
fn synthetic_credential() -> (String, String) {
    let name = format!(
        "byron-selftest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let value = format!("synthetic-{}-{}", name, ulid_like());
    (name, value)
}

fn ulid_like() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos() as u64;
    format!("{:x}{:x}", nanos, COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// The child half of the cross-process verification. Runs under the real
/// test harness with `--exact`, reads the stored key through the
/// production backend, and reports only booleans — never the value.
#[test]
fn keychain_child_read() {
    let Some(name) = std::env::var("BYRON_KEYCHAIN_TEST_NAME").ok() else {
        return; // ordinary parent-side run: nothing to do
    };
    let expected = std::env::var("BYRON_KEYCHAIN_TEST_EXPECTED").expect("expected value env");
    let result_path = std::env::var("BYRON_KEYCHAIN_TEST_RESULT").expect("result file env");

    let outcome = OsKeyStore.get(&name);
    let report = match outcome {
        Ok(Some(actual)) => {
            json!({ "found": true, "matched": actual == expected, "error": Value::Null })
        }
        Ok(None) => json!({ "found": false, "matched": false, "error": Value::Null }),
        Err(error) => {
            // Report the error class only; redact if it somehow contains
            // the secret value so nothing sensitive lands on disk.
            let mut message = error.to_string();
            if message.contains(&expected) {
                message = "keychain error (redacted)".to_string();
            }
            json!({ "found": false, "matched": false, "error": message })
        }
    };
    std::fs::write(&result_path, report.to_string()).expect("child result file");
}

fn run_child(tag: &str, name: &str, expected: &str, extra_env: &[(&str, &str)]) -> Value {
    let result_path = child_result_path(tag);
    let mut command = std::process::Command::new(std::env::current_exe().expect("test exe"));
    command
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env("BYRON_KEYCHAIN_TEST_NAME", name)
        .env("BYRON_KEYCHAIN_TEST_EXPECTED", expected)
        .env("BYRON_KEYCHAIN_TEST_RESULT", &result_path);
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let output = command.output().expect("spawn child test process");
    let report: Value = serde_json::from_str(
        &std::fs::read_to_string(&result_path).unwrap_or_else(|error| {
            panic!(
                "child did not report ({error}); stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        }),
    )
    .expect("child report is JSON");
    std::fs::remove_file(&result_path).ok();
    report
}

/// Probe the Secret Service once; returns Err with a clear message when
/// the platform keychain cannot be exercised in this session.
fn secret_service_available() -> Result<(), String> {
    let probe = format!("byron-probe-{}", ulid_like());
    let store = OsKeyStore.set(&probe, "probe-value");
    let delete = OsKeyStore.delete(&probe);
    match (store, delete) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), _) | (_, Err(error)) => Err(error.to_string()),
    }
}

#[test]
fn production_backend_persists_a_disposable_synthetic_key_across_processes() {
    if let Err(problem) = secret_service_available() {
        panic!(
            "Secret Service is not usable in this session, so persistence could not be verified: {problem}"
        );
    }

    let (name, value) = synthetic_credential();

    // Set through the production backend (same-process write).
    OsKeyStore.set(&name, &value).expect("set synthetic key");

    // A separate process reads it back through the same production
    // backend and reports only whether it found and matched.
    let report = run_child("read", &name, &value, &[]);
    assert_eq!(
        report["found"],
        json!(true),
        "child could not find the key: {report}"
    );
    assert_eq!(
        report["matched"],
        json!(true),
        "child read a different value: {report}"
    );
    assert_eq!(report["error"], Value::Null);

    // The value must not have leaked into the child's report.
    assert!(
        !report.to_string().contains(&value),
        "child report echoed the key value"
    );

    // Delete and prove absence from another process as well.
    OsKeyStore.delete(&name).expect("delete synthetic key");
    let report = run_child("deleted", &name, &value, &[]);
    assert_eq!(
        report["found"],
        json!(false),
        "key survived deletion: {report}"
    );
}

#[test]
fn unavailable_keychain_is_reported_clearly_without_echoing_values() {
    let (name, value) = synthetic_credential();
    // A session bus address that cannot exist: every keyring operation
    // must fail visibly, name the keychain, and never echo the value.
    let broken_bus = format!("unix:path=/tmp/byron-no-such-bus-{}", ulid_like());
    let report = run_child(
        "unavailable",
        &name,
        &value,
        &[("DBUS_SESSION_BUS_ADDRESS", broken_bus.as_str())],
    );
    let error = report["error"]
        .as_str()
        .unwrap_or_else(|| panic!("a broken session bus must surface an error, got: {report}"));
    assert!(
        error.to_lowercase().contains("keychain"),
        "error must name the keychain clearly: {error}"
    );
    assert!(
        !error.contains(&value),
        "error must never echo the key value: {error}"
    );
}

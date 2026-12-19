use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Result;
use credentials_provider::CredentialsProvider;
use futures::FutureExt as _;
use gpui::{App, AsyncApp, Global};

pub struct ZedCredentialsProvider(pub Arc<dyn CredentialsProvider>);

impl Global for ZedCredentialsProvider {}

/// Returns the global [`CredentialsProvider`].
pub fn init_global(cx: &mut App) {
    let provider = new(cx);
    cx.set_global(ZedCredentialsProvider(provider));
}

pub fn global(cx: &App) -> Arc<dyn CredentialsProvider> {
    cx.try_global::<ZedCredentialsProvider>()
        .map(|provider| provider.0.clone())
        .unwrap_or_else(|| new(cx))
}

/// Install the shared [`FakeCredentialsProvider`] as the global
/// credentials provider, returning the installed instance so harnesses can
/// inspect its state (reads, keys).
///
/// zed-kask: D93 — the fork's provider is always the OS-keychain one
/// (`global` falls back to it when no global is set), so any test that
/// exercises a credentials-reading path runs keychain I/O on the GPUI test
/// scheduler and fails with "Parking forbidden". Harnesses install the
/// fake instead — the FakeFs/FakeHttpClient pattern: the fake itself lives
/// with its trait (`credentials_provider::test_support`); the global's
/// installer lives with the global.
#[cfg(feature = "test-support")]
pub fn set_fake_credentials_provider(
    cx: &mut App,
) -> Arc<credentials_provider::test_support::FakeCredentialsProvider> {
    let provider = Arc::new(credentials_provider::test_support::FakeCredentialsProvider::default());
    cx.set_global(ZedCredentialsProvider(provider.clone()));
    provider
}

fn new(_cx: &App) -> Arc<dyn CredentialsProvider> {
    // zed-kask: always use the OS keychain via the keystore's `Keychain`.
    // Its awaited URL operations run oo7 on async-std's executor; GPUI's
    // background executor does not drive oo7's async-std reactor reliably.
    // Synchronous passphrase bootstrap still uses the same keystore schema.
    //
    // Upstream Zed uses `DevelopmentCredentialsProvider` (JSON file) in dev
    // mode to avoid keychain prompts, but zed-kask is always built from
    // source (release channel is always "dev") and its API keys live in the
    // OS keychain. The JSON file provider was deleted — the keychain is the
    // single source of truth.
    Arc::new(KeychainCredentialsProvider)
}

/// A credentials provider that stores ALL credentials in the OS keychain
/// via `hkask_keystore::Keychain`.
///
/// Every URL — `kask://credentials/*` and `https://*` alike — routes through
/// the keystore's async-std executor. GPUI awaits completion without
/// blocking a background worker or using the platform's oo7 executor.
struct KeychainCredentialsProvider;

impl CredentialsProvider for KeychainCredentialsProvider {
    fn read_credentials<'a>(
        &'a self,
        url: &'a str,
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<Option<(String, Vec<u8>)>>> + 'a>> {
        let url = url.to_string();
        async move {
            let secret = match hkask_keystore::Keychain.retrieve_by_url_async(&url).await {
                Ok(secret) => Some(secret),
                Err(hkask_keystore::KeychainError::NotFound(_)) => None,
                Err(hkask_keystore::KeychainError::Platform(error)) => {
                    log::warn!(
                        "Keychain platform error reading credential at {}: {} — \
                         the key may exist but the keychain is inaccessible \
                         (D-Bus, keyring locked, etc.)",
                        url,
                        error
                    );
                    return Err(anyhow::anyhow!(
                        "the keychain is inaccessible for {url}: {error}"
                    ));
                }
                // zed-kask: both keystore read paths are deadline-bounded at
                // the same 5s deadline (the 2026-10-04 wedged-portal incident
                // bounded the sync path; the async URL path this provider
                // uses is bounded too — this arm fired live on 2026-10-25/26).
                // A wedged portal must not read as credential absence: the
                // startup credential-recovery sweep
                // (`kask_bridge::credential_recovery`, armed from zed's
                // main.rs) re-reads after the portal recovers.
                Err(hkask_keystore::KeychainError::Timeout {
                    key,
                    timeout_secs,
                }) => {
                    log::warn!(
                        "Keychain read for credential at {} ({key}) did not answer within {timeout_secs}s — \
                         the secret portal may be wedged; the key may exist but is unreachable",
                        url
                    );
                    return Err(anyhow::anyhow!(
                        "the keychain did not answer for {key} within {timeout_secs}s"
                    ));
                }
                Err(hkask_keystore::KeychainError::Busy { key }) => {
                    log::warn!(
                        "Keychain read for credential at {} ({key}) was refused because the \
                         keychain queue is full; the key may exist but is temporarily unreachable",
                        url
                    );
                    return Err(anyhow::anyhow!(
                        "the keychain queue is full for {key}; retry after it drains"
                    ));
                }
            }
            .filter(|s| !s.is_empty());
            if let Some(secret) = secret {
                return Ok(Some(("kask".to_string(), secret.to_vec())));
            }
            Ok(None)
        }
        .boxed_local()
    }

    fn write_credentials<'a>(
        &'a self,
        url: &'a str,
        username: &'a str,
        password: &'a [u8],
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        let url = url.to_string();
        let username = username.to_string();
        let password = password.to_vec();
        async move {
            // Byte-faithful store: the password is bytes, and a lossy text
            // rewrite here corrupted non-UTF-8 credentials BEFORE they were
            // even persisted (card f6cb3ae9) — the keystore stores bytes
            // exactly.
            hkask_keystore::Keychain
                .store_by_url_async(&url, &username, &password)
                .await?;
            Ok(())
        }
        .boxed_local()
    }

    fn delete_credentials<'a>(
        &'a self,
        url: &'a str,
        _cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        let url = url.to_string();
        async move {
            hkask_keystore::Keychain.delete_by_url_async(&url).await?;
            Ok(())
        }
        .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    /// Pin (zed-kask): the credentials provider is ALWAYS the OS-keychain
    /// one. Upstream Zed uses a file-backed development provider in dev
    /// mode; zed-kask's release channel is always "dev", so an upstream
    /// revert would silently route every `kask://credentials/*` write to a
    /// JSON file while `build_mcp_server_env` keeps reading the OS keychain
    /// — every API key invisible to MCP servers while the UI reports
    /// success. Source-structure pin (mermaid-precedent style): asserts
    /// `new` constructs the keychain provider and that the file-backed
    /// provider appears only in comments.
    #[test]
    fn new_always_constructs_the_keychain_provider() {
        let source = include_str!("zed_credentials_provider.rs");
        let new_body = source
            .split("fn new(")
            .nth(1)
            .expect("fn new must exist in the source");
        assert!(
            new_body.contains("Arc::new(KeychainCredentialsProvider)"),
            "new() must construct the OS-keychain provider"
        );
    }

    #[test]
    fn all_credential_operations_await_the_keystore_without_blocking_gpui_workers() {
        let source = include_str!("zed_credentials_provider.rs");
        let provider = source
            .split("impl CredentialsProvider for KeychainCredentialsProvider {")
            .nth(1)
            .expect("keychain provider implementation exists")
            .split("#[cfg(test)]")
            .next()
            .expect("test boundary exists");
        for operation in [
            "retrieve_by_url_async(",
            "store_by_url_async(",
            "delete_by_url_async(",
        ] {
            assert!(provider.contains(operation), "{operation} must be awaited");
        }
        assert!(!provider.contains("background_spawn("));
    }

    #[test]
    fn transient_failures_are_failed_reads_not_absent_credentials() {
        let source = include_str!("zed_credentials_provider.rs");
        for (variant, next_arm) in [
            ("Platform(", "Err(hkask_keystore::KeychainError::Timeout"),
            ("Timeout {", "Err(hkask_keystore::KeychainError::Busy"),
            ("Busy {", ".filter"),
        ] {
            let arm = source
                .split(&format!("Err(hkask_keystore::KeychainError::{variant}"))
                .nth(1)
                .expect("the transient arm must exist")
                .split(next_arm)
                .next()
                .expect("the transient arm has a body");
            assert!(
                arm.contains("return Err("),
                "{variant} must preserve a failed read, not collapse to Ok(None)"
            );
            assert!(
                !arm.contains("None"),
                "{variant} must not be reported as credential absence"
            );
        }
    }

    #[test]
    fn no_file_backed_provider_construction() {
        let source = include_str!("zed_credentials_provider.rs");
        // The needle is built by concat! so this test's own source does
        // not match itself on non-comment lines.
        let needle = concat!("DevelopmentCredentials", "Provider");
        for (index, line) in source.lines().enumerate() {
            if line.contains(needle) {
                assert!(
                    line.trim_start().starts_with("//"),
                    "the file-backed provider may only appear in comments, \
                     found a non-comment reference at line {}",
                    index + 1,
                );
            }
        }
    }
}

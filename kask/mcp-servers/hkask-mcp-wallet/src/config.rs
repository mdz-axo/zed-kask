//! Non-secret wallet configuration read from `HKASK_WALLET_*` env vars (D110).
//!
//! No secrets (seed mnemonic, SQLCipher passphrase, NWC URI) ever enter env.

use std::path::PathBuf;
use std::str::FromStr as _;

use hkask_wallet_core::{Satoshis, SpendCapPolicy, UrlError, WalletNetwork};
use thiserror::Error;

/// Errors returned when resolving and validating a mint URL against `WalletConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MintResolutionError {
    #[error("no mint_url provided and kask.wallet.default_mint is empty")]
    MissingMintUrl,
    #[error("mint_url rejected by SSRF perimeter: {0}")]
    RejectedBySsrf(#[from] UrlError),
    #[error("mint_url is not in kask.wallet.allowed_mints")]
    NotAllowlisted,
}

// Cap defaults are shared with the editor settings layer through
// `hkask-wallet-core` (magic-number audit X-04).

const MAINNET_ENABLED_ENV: &str = "HKASK_WALLET_MAINNET_ENABLED";

/// Public policy snapshot for `hkask-mcp-wallet`.
///
/// The editor process (`kask_bridge::wallet_approval`) remains the authoritative
/// enforcer of caps, network, and mint allowlists; this copy lets the child
/// fail fast before making network calls and report policy in `wallet_status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletConfig {
    pub network: WalletNetwork,
    pub mainnet_enabled: bool,
    pub per_tx_cap_sats: u64,
    pub daily_cap_sats: u64,
    pub max_fee_sats: u64,
    pub allowed_mints: Vec<String>,
    pub default_mint: String,
    pub nwc_label: String,
    pub db_path: PathBuf,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            network: WalletNetwork::Regtest,
            mainnet_enabled: false,
            per_tx_cap_sats: hkask_wallet_core::DEFAULT_PER_TX_CAP_SATS,
            daily_cap_sats: hkask_wallet_core::DEFAULT_DAILY_CAP_SATS,
            max_fee_sats: hkask_wallet_core::DEFAULT_MAX_FEE_SATS,
            allowed_mints: Vec::new(),
            default_mint: String::new(),
            nwc_label: String::new(),
            db_path: default_db_path(),
        }
    }
}

impl WalletConfig {
    /// Read public wallet policy from the governed launch environment.
    pub fn from_env() -> Self {
        let network = std::env::var("HKASK_WALLET_NETWORK")
            .ok()
            .and_then(|v| WalletNetwork::from_str(&v).ok())
            .unwrap_or(WalletNetwork::Regtest);

        let mainnet_enabled = match std::env::var(MAINNET_ENABLED_ENV) {
            Ok(raw) => {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("true") {
                    true
                } else if trimmed.eq_ignore_ascii_case("false") {
                    // The normal disabled value is the literal "false"; it is
                    // not a malformed setting and must not warn.
                    false
                } else {
                    tracing::warn!(
                        target: "hkask.mcp.env",
                        key = MAINNET_ENABLED_ENV,
                        raw,
                        "wallet mainnet env var is neither \"true\" nor \"false\" — leaving mainnet disabled"
                    );
                    false
                }
            }
            Err(_) => false,
        };

        let per_tx_cap_sats = hkask_mcp_server::parse_env_warn_trimmed(
            "HKASK_WALLET_PER_TX_CAP_SATS",
            hkask_wallet_core::DEFAULT_PER_TX_CAP_SATS,
        );

        let daily_cap_sats = hkask_mcp_server::parse_env_warn_trimmed(
            "HKASK_WALLET_DAILY_CAP_SATS",
            hkask_wallet_core::DEFAULT_DAILY_CAP_SATS,
        );

        let max_fee_sats = hkask_mcp_server::parse_env_warn_trimmed(
            "HKASK_WALLET_MAX_FEE_SATS",
            hkask_wallet_core::DEFAULT_MAX_FEE_SATS,
        );

        let allowed_mints = std::env::var("HKASK_WALLET_ALLOWED_MINTS")
            .ok()
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let default_mint = std::env::var("HKASK_WALLET_DEFAULT_MINT")
            .ok()
            .map(|v| v.trim().to_string())
            .unwrap_or_default();

        let nwc_label = std::env::var("HKASK_WALLET_NWC_LABEL")
            .ok()
            .map(|v| v.trim().to_string())
            .unwrap_or_default();

        Self {
            network,
            mainnet_enabled,
            per_tx_cap_sats,
            daily_cap_sats,
            max_fee_sats,
            allowed_mints,
            default_mint,
            nwc_label,
            db_path: default_db_path(),
        }
    }

    pub fn to_spend_cap_policy(&self) -> SpendCapPolicy {
        SpendCapPolicy {
            network: self.network,
            mainnet_enabled: self.mainnet_enabled,
            per_tx_cap_sats: Satoshis::new(self.per_tx_cap_sats),
            daily_cap_sats: Satoshis::new(self.daily_cap_sats),
            max_fee_sats: Satoshis::new(self.max_fee_sats),
            allowed_mints: self.allowed_mints.clone(),
        }
    }

    /// Resolve a requested mint URL (or fall back to `default_mint`) and
    /// verify it is both SSRF-safe for `self.network` and in `allowed_mints`.
    pub fn resolve_allowed_mint(
        &self,
        requested: Option<&str>,
    ) -> Result<String, MintResolutionError> {
        let raw = requested
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.default_mint.trim());
        if raw.is_empty() {
            return Err(MintResolutionError::MissingMintUrl);
        }
        let allow_loopback = self.network.allows_loopback_urls();
        let validated = hkask_wallet_core::validate_public_https_url(raw, allow_loopback)?;
        let is_allowed = self.allowed_mints.iter().any(|allowed| {
            hkask_wallet_core::validate_public_https_url(allowed, allow_loopback)
                .is_ok_and(|a| a.as_str() == validated.as_str())
        });
        if !is_allowed {
            return Err(MintResolutionError::NotAllowlisted);
        }
        Ok(validated.as_str().to_string())
    }
}

/// Canonical D28 path: `<data_dir>/mcp/wallet/wallet.db`.
pub fn default_db_path() -> PathBuf {
    hkask_types::agent_paths::resolve_under_data_dir(&hkask_types::agent_paths::mcp_server_subdir(
        hkask_ipc_wire::wallet_wire::WALLET_SERVER_ID,
        "wallet.db",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const CHILD: &str = "HKASK_WALLET_CONFIG_TEST_CHILD";
    const CASE: &str = "HKASK_WALLET_CONFIG_TEST_CASE";
    const TEST_NAME: &str = "config::tests::wallet_caps_env_contract";
    const KEYS: [&str; 3] = [
        "HKASK_WALLET_PER_TX_CAP_SATS",
        "HKASK_WALLET_DAILY_CAP_SATS",
        "HKASK_WALLET_MAX_FEE_SATS",
    ];

    #[derive(Default)]
    struct WarnVisitor {
        key: String,
        message: String,
    }

    impl tracing::field::Visit for WarnVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            match field.name() {
                "key" => self.key = format!("{value:?}"),
                "message" => self.message = format!("{value:?}"),
                _ => {}
            }
        }
    }

    struct WarnPrinter;

    impl tracing::Subscriber for WarnPrinter {
        fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            let mut visitor = WarnVisitor::default();
            event.record(&mut visitor);
            println!("WARN key={} {}", visitor.key, visitor.message);
        }

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "A subprocess isolates process-global environment and tracing state"
    )]
    fn run_child(case: &str, values: [Option<&str>; 3], mainnet: Option<&str>) -> String {
        let mut command = Command::new(std::env::current_exe().expect("test executable"));
        command
            .args(["--exact", TEST_NAME, "--nocapture", "--test-threads=1"])
            .env(CHILD, TEST_NAME)
            .env(CASE, case)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in KEYS.into_iter().chain([MAINNET_ENABLED_ENV]) {
            command.env_remove(key);
        }
        for (key, value) in KEYS.into_iter().zip(values) {
            if let Some(value) = value {
                command.env(key, value);
            }
        }
        if let Some(mainnet) = mainnet {
            command.env(MAINNET_ENABLED_ENV, mainnet);
        }
        let output = command.output().expect("run wallet config child");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "wallet config child case {case} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            stdout.contains("1 passed"),
            "child filter must execute the wallet config test:\n{stdout}"
        );
        stdout
    }

    #[test]
    fn wallet_caps_env_contract() {
        if std::env::var(CHILD).as_deref() != Ok(TEST_NAME) {
            let absent = run_child("absent", [None, None, None], None);
            assert!(!absent.contains("env var failed to parse"));

            // Valid values keep the previous trim-and-parse behavior.
            let valid = run_child(
                "valid",
                [Some(" 101 "), Some(" 202 "), Some(" 303 ")],
                Some("true"),
            );
            assert!(!valid.contains("env var failed to parse"));

            let malformed = run_child("malformed", [Some("nope"), Some("0x10"), Some("-1")], None);
            assert!(malformed.contains("env var failed to parse"));
            for key in KEYS {
                assert!(
                    malformed.contains(key),
                    "the malformed {key} warning must name its env var"
                );
            }

            let malformed_mainnet = run_child("malformed_mainnet", [None, None, None], Some("yes"));
            assert!(malformed_mainnet.contains("leaving mainnet disabled"));
            assert!(malformed_mainnet.contains(MAINNET_ENABLED_ENV));

            // The normal disabled value is the literal "false" and must not
            // produce the malformed-value warning.
            let disabled_mainnet = run_child("disabled_mainnet", [None, None, None], Some("false"));
            assert!(!disabled_mainnet.contains("leaving mainnet disabled"));
            return;
        }

        tracing::subscriber::set_global_default(WarnPrinter)
            .expect("install test warning subscriber");

        let config = WalletConfig::from_env();
        let caps = (
            config.per_tx_cap_sats,
            config.daily_cap_sats,
            config.max_fee_sats,
        );
        let defaults = (
            hkask_wallet_core::DEFAULT_PER_TX_CAP_SATS,
            hkask_wallet_core::DEFAULT_DAILY_CAP_SATS,
            hkask_wallet_core::DEFAULT_MAX_FEE_SATS,
        );
        match std::env::var(CASE).as_deref() {
            Ok("absent") => {
                assert_eq!(caps, defaults);
                assert!(!config.mainnet_enabled);
            }
            Ok("valid") => {
                assert_eq!(caps, (101, 202, 303));
                assert!(config.mainnet_enabled);
            }
            Ok("malformed") => {
                assert_eq!(caps, defaults);
                assert!(!config.mainnet_enabled);
            }
            Ok("malformed_mainnet") => {
                assert_eq!(caps, defaults);
                assert!(!config.mainnet_enabled);
            }
            Ok("disabled_mainnet") => {
                assert_eq!(caps, defaults);
                assert!(!config.mainnet_enabled);
            }
            other => panic!("unexpected wallet config child case: {other:?}"),
        }
    }
}

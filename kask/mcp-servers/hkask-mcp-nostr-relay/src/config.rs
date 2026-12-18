//! Operator configuration, read once at startup.
//!
//! The agent cannot change any of this: there is no tool that writes it.
//! A value that does not parse is never guessed at. It is left out and named
//! in `warnings`, which `nostr_relay_status` reports.

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, Ipv6Addr};

use hkask_nostr_core::is_secret_key_like;
use nostr_sdk::prelude::{PublicKey, RelayUrl, RelayUrlScheme};
use url::Host;

/// Fan-out bounds: one sync opens one concurrent fetch per relay, so an
/// unbounded config is an unbounded connection burst.
pub const MAX_SYNC_AUTHORS: usize = 500;
pub const MAX_SYNC_RELAYS: usize = 32;

/// What the server runs with.
#[derive(Debug, Clone)]
pub struct Config {
    /// Loopback port for the relay listener. 0 lets the OS pick a free one.
    pub port: u16,
    /// Authors whose events are admitted. Empty admits nothing.
    pub authors: BTreeSet<PublicKey>,
    /// Public relays `nostr_relay_sync` reads from.
    pub sync_relays: Vec<RelayUrl>,
    /// Require structural funding proof for WoN Commits (default false).
    pub won_require_funding_proof: bool,
    /// Maximum admitted WoN Escalations per author (0 = unlimited).
    pub won_escalation_limit_per_author: usize,
    /// Days to keep the separate Following cache (0 = keep until cleared).
    pub cache_days: u32,
    /// Configuration that was present and could not be used.
    pub warnings: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: 0,
            authors: BTreeSet::new(),
            sync_relays: Vec::new(),
            won_require_funding_proof: false,
            won_escalation_limit_per_author: 0,
            cache_days: hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS,
            warnings: Vec::new(),
        }
    }
}

/// Why a relay address is not used for sync.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RelayAddressError {
    #[error("not a relay address")]
    Unparseable,
    #[error("only wss:// relays are used for sync")]
    NotWss,
    #[error("the host is this machine or a private network")]
    NotPublic,
    #[error("the address carries a user name or password")]
    HasCredentials,
}

/// Scrub secret-key material (`nsec1...` / `ncryptsec1...`) and URL userinfo
/// credentials before formatting an invalid input into a warning or error.
pub fn redact_sensitive_input(raw: &str) -> String {
    if is_secret_key_like(raw) {
        return "<redacted nsec>".to_string();
    }
    let trimmed = raw.trim();
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let tail = &rest[authority_end..];
        if let Some((_userinfo, host_part)) = authority.rsplit_once('@') {
            return format!("{scheme}://<redacted>@{host_part}{tail}");
        }
    }
    trimmed.to_string()
}

fn entries(raw: Option<&str>) -> impl Iterator<Item = &str> {
    raw.unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" | "" => Some(false),
        _ => None,
    }
}

fn ipv4_is_public(ip: Ipv4Addr) -> bool {
    hkask_types::net_guard::is_public_ipv4(ip)
}

fn ipv6_is_public(ip: Ipv6Addr) -> bool {
    hkask_types::net_guard::is_public_ipv6(ip) && !hkask_types::net_guard::is_nat64_ipv6(ip)
}

fn domain_is_public(name: &str) -> bool {
    // Single-label names resolve through local search domains, so they are
    // not public sync endpoints.
    hkask_types::net_guard::is_public_fqdn(name)
}

/// Accept a relay address for sync only if it is `wss://`, carries no
/// credentials, and its host is not this machine or a private network.
///
/// This startup check inspects the literal host. At connection time,
/// `sync::run_with` uses the shared guarded transport, which resolves once,
/// refuses any non-public address in the answer, and connects only to the
/// validated addresses while preserving TLS SNI and the HTTP Host header.
pub fn validate_sync_relay(raw: &str) -> Result<RelayUrl, RelayAddressError> {
    let url = RelayUrl::parse(raw.trim()).map_err(|_| RelayAddressError::Unparseable)?;
    if hkask_mcp_server::nostr_transport::relay_url_has_credentials(&url) {
        return Err(RelayAddressError::HasCredentials);
    }
    if url.scheme() != RelayUrlScheme::Wss {
        return Err(RelayAddressError::NotWss);
    }
    let public = match url.host() {
        Some(Host::Domain(name)) => domain_is_public(name),
        Some(Host::Ipv4(ip)) => ipv4_is_public(ip),
        Some(Host::Ipv6(ip)) => ipv6_is_public(ip),
        None => false,
    };
    if !public {
        return Err(RelayAddressError::NotPublic);
    }
    Ok(url)
}

impl Config {
    /// Parse the three settings. Pure, so every rule is tested without
    /// touching the process environment.
    pub fn from_values(
        port: Option<&str>,
        authors: Option<&str>,
        sync_relays: Option<&str>,
    ) -> Self {
        let mut config = Config::default();

        if let Some(raw) = port.map(str::trim).filter(|raw| !raw.is_empty()) {
            match raw.parse::<u16>() {
                Ok(port) => config.port = port,
                Err(_) => {
                    let safe = redact_sensitive_input(raw);
                    config.warnings.push(format!(
                        "port {safe:?} is not a number from 0 to 65535; a free port was picked instead"
                    ));
                }
            }
        }

        for entry in entries(authors) {
            if config.authors.len() >= MAX_SYNC_AUTHORS {
                config.warnings.push(format!(
                    "author allowlist capped at {MAX_SYNC_AUTHORS}; remaining entries were ignored"
                ));
                break;
            }
            if is_secret_key_like(entry) {
                config.warnings.push(
                    "author \"<redacted nsec>\" is a secret key, not a public npub or hex public key; it was not added to the allowlist"
                        .to_string(),
                );
                continue;
            }
            match PublicKey::parse(entry) {
                Ok(author) => {
                    config.authors.insert(author);
                }
                Err(_) => {
                    let safe = redact_sensitive_input(entry);
                    config.warnings.push(format!(
                        "author {safe:?} is not an npub or a hex public key; it was not added to the allowlist"
                    ));
                }
            }
        }

        for entry in entries(sync_relays) {
            if config.sync_relays.len() >= MAX_SYNC_RELAYS {
                config.warnings.push(format!(
                    "sync relay list capped at {MAX_SYNC_RELAYS}; remaining entries were ignored"
                ));
                break;
            }
            match validate_sync_relay(entry) {
                Ok(url) => {
                    if !config.sync_relays.contains(&url) {
                        config.sync_relays.push(url);
                    }
                }
                Err(reason) => {
                    let safe = redact_sensitive_input(entry);
                    config
                        .warnings
                        .push(format!("sync relay {safe:?} was not used: {reason}"));
                }
            }
        }

        config
    }

    /// Read the settings the editor passes to this process.
    pub fn from_env() -> Self {
        let port = std::env::var("HKASK_NOSTR_RELAY_PORT").ok();
        let authors = std::env::var("HKASK_NOSTR_RELAY_AUTHORS").ok();
        let sync_relays = std::env::var("HKASK_NOSTR_RELAY_SYNC_RELAYS").ok();
        let mut config =
            Self::from_values(port.as_deref(), authors.as_deref(), sync_relays.as_deref());
        config.apply_cache_days(
            std::env::var("HKASK_NOSTR_RELAY_CACHE_DAYS")
                .ok()
                .as_deref(),
        );
        config.apply_won_policy_values(
            std::env::var("HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF")
                .ok()
                .as_deref(),
            std::env::var("HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT")
                .ok()
                .as_deref(),
        );
        config
    }

    /// Apply the optional WoN policy values. Pure, so the parsing rules are
    /// tested without touching the process environment.
    pub fn apply_won_policy_values(&mut self, funding_proof: Option<&str>, limit: Option<&str>) {
        if let Some(raw) = funding_proof {
            match parse_bool(raw) {
                Some(value) => self.won_require_funding_proof = value,
                None => self.warnings.push(format!(
                    "WoN funding-proof setting {raw:?} is not a boolean; it was left off"
                )),
            }
        }
        if let Some(raw) = limit {
            match raw.trim().parse::<usize>() {
                Ok(value) => self.won_escalation_limit_per_author = value,
                Err(_) => self.warnings.push(format!(
                    "WoN escalation limit {raw:?} is not a non-negative integer; it was left unlimited"
                )),
            }
        }
    }

    /// Apply the Following-cache retention. Empty or absent keeps the
    /// default; a non-negative integer sets it; anything else warns and
    /// keeps the default. `0` disables age eviction.
    pub fn apply_cache_days(&mut self, raw: Option<&str>) {
        let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
            return;
        };
        match raw.parse::<u32>() {
            Ok(value) => self.cache_days = value,
            Err(_) => self.warnings.push(format!(
                "Following-cache days {raw:?} is not a non-negative integer; it was left at {}",
                self.cache_days
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // NIP-19's published example pair.
    const NPUB: &str = "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";
    const HEX: &str = "7e7e9c42a91bfef19fa929e5fda1b72e0ebc1a4c1141673e2794234d86addf4e";

    #[test]
    fn nothing_configured_means_an_empty_allowlist_and_an_os_picked_port() {
        let config = Config::from_values(None, None, None);
        assert_eq!(config.port, 0);
        assert!(config.authors.is_empty());
        assert!(config.sync_relays.is_empty());
        assert!(config.warnings.is_empty());
    }

    /// The editor emits all three variables for every settings state. With
    /// nothing configured that is port "0" and two empty strings, which must
    /// read as "not set" and raise no warning.
    #[test]
    fn the_form_unset_settings_arrive_in_reads_as_nothing_configured() {
        let config = Config::from_values(Some("0"), Some(""), Some(""));
        assert_eq!(config.port, 0);
        assert!(config.authors.is_empty());
        assert!(config.sync_relays.is_empty());
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    #[test]
    fn an_npub_and_its_hex_form_are_one_author() {
        let config = Config::from_values(None, Some(&format!("{NPUB}, {HEX}")), None);
        assert_eq!(config.authors.len(), 1);
        assert_eq!(
            config
                .authors
                .iter()
                .next()
                .map(PublicKey::to_hex)
                .as_deref(),
            Some(HEX)
        );
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn an_unparseable_author_is_left_out_and_named() {
        let config = Config::from_values(None, Some(&format!("{NPUB} not-a-key")), None);
        assert_eq!(config.authors.len(), 1);
        assert_eq!(config.warnings.len(), 1);
        assert!(config.warnings[0].contains("not-a-key"));
    }

    #[test]
    fn an_unparseable_port_falls_back_to_an_os_picked_port_and_is_named() {
        let config = Config::from_values(Some("70000"), None, None);
        assert_eq!(config.port, 0);
        assert!(config.warnings[0].contains("70000"));
        assert_eq!(Config::from_values(Some(" 7447 "), None, None).port, 7447);
    }

    #[test]
    fn a_public_wss_relay_is_accepted_once() {
        let config = Config::from_values(None, None, Some("wss://nos.lol wss://nos.lol/"));
        assert_eq!(config.sync_relays.len(), 1);
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn local_private_and_plaintext_relays_are_refused() {
        for relay in [
            "ws://relay.example.com",
            "wss://localhost",
            "wss://app.localhost:8443",
            "wss://127.0.0.1",
            "wss://10.1.2.3",
            "wss://192.168.1.10:7777",
            "wss://172.16.0.1",
            "wss://169.254.1.1",
            "wss://0.0.0.0",
            "wss://[::1]",
            "wss://[fe80::1]",
            "wss://[fd00::1]",
            "wss://[::ffff:127.0.0.1]",
            "https://relay.example.com",
            "not a url",
        ] {
            assert!(
                validate_sync_relay(relay).is_err(),
                "{relay} must be refused"
            );
        }
        let config = Config::from_values(None, None, Some("wss://127.0.0.1 wss://nos.lol"));
        assert_eq!(config.sync_relays.len(), 1);
        assert_eq!(config.warnings.len(), 1);
    }

    #[test]
    fn a_single_label_sync_relay_domain_is_refused() {
        assert_eq!(
            validate_sync_relay("wss://intranet"),
            Err(RelayAddressError::NotPublic)
        );
        let config = Config::from_values(None, None, Some("wss://intranet"));
        assert!(config.sync_relays.is_empty());
        assert_eq!(config.warnings.len(), 1);
    }

    #[test]
    fn a_public_ip_literal_is_accepted() {
        assert!(validate_sync_relay("wss://93.184.216.34").is_ok());
        assert!(validate_sync_relay("wss://[2606:2800:220:1::1]").is_ok());
    }

    #[test]
    fn won_policy_defaults_off_and_parses_values() {
        let mut config = Config::default();
        assert!(!config.won_require_funding_proof);
        assert_eq!(config.won_escalation_limit_per_author, 0);
        config.apply_won_policy_values(Some("true"), Some("3"));
        assert!(config.won_require_funding_proof);
        assert_eq!(config.won_escalation_limit_per_author, 3);
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn invalid_won_policy_values_warn_and_keep_defaults() {
        let mut config = Config::default();
        config.apply_won_policy_values(Some("maybe"), Some("-1"));
        assert!(!config.won_require_funding_proof);
        assert_eq!(config.won_escalation_limit_per_author, 0);
        assert_eq!(config.warnings.len(), 2);
    }

    #[test]
    fn cache_days_defaults_to_30_and_parses_zero_and_invalid_values() {
        let mut config = Config::default();
        assert_eq!(
            config.cache_days,
            hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS
        );
        config.apply_cache_days(Some("14"));
        assert_eq!(config.cache_days, 14);
        config.apply_cache_days(Some("0"));
        assert_eq!(config.cache_days, 0, "0 disables age eviction");

        let mut invalid = Config::default();
        invalid.apply_cache_days(Some("many"));
        assert_eq!(invalid.cache_days, 30);
        assert_eq!(invalid.warnings.len(), 1);
        assert!(invalid.warnings[0].contains("cache days"));

        let mut empty = Config::default();
        empty.apply_cache_days(Some("  "));
        assert_eq!(empty.cache_days, 30);
        assert!(empty.warnings.is_empty());
    }
}

//! Operator-set Grasp sidecar configuration, read once from the environment.

use std::collections::BTreeSet;
use std::path::PathBuf;

use hkask_ipc_wire::nostr_wire::NOSTR_GRASP_SERVER;
use serde::Serialize;

/// Default disk quota for local Grasp bare repositories: 10 GiB. `0` disables the quota.
pub const DEFAULT_GRASP_MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// A config entry the operator wrote that this server could not use.
/// Never repeats the raw input text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusedEntry {
    pub field: &'static str,
    pub position: usize,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// `0` means unlimited.
    pub max_bytes: u64,
    /// Optional public `https://` base URL (e.g. Tailscale Funnel / reverse proxy).
    pub public_base_url: Option<String>,
    /// Public host extracted from `public_base_url` (lowercase `host` or `host:port`),
    /// admitted in `Host` header checks alongside loopback.
    pub public_host: Option<String>,
    /// Allowlisted 32-byte x-only pubkeys permitted to host/push repositories.
    pub allowed_authors: BTreeSet<[u8; 32]>,
    pub refused: Vec<RefusedEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: 0,
            max_bytes: DEFAULT_GRASP_MAX_BYTES,
            public_base_url: None,
            public_host: None,
            allowed_authors: BTreeSet::new(),
            refused: Vec::new(),
        }
    }
}

pub fn default_repos_dir() -> PathBuf {
    hkask_types::agent_paths::resolve_under_data_dir(&hkask_types::agent_paths::mcp_server_subdir(
        NOSTR_GRASP_SERVER,
        "repos",
    ))
}

pub fn parse_pubkey(raw: &str) -> Option<[u8; 32]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("npub1") {
        return hkask_nostr_core::decode_npub(trimmed).ok();
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes = hex::decode(trimmed).ok()?;
        let arr: [u8; 32] = bytes.try_into().ok()?;
        return Some(arr);
    }
    None
}

pub fn validate_public_base_url(raw: &str) -> Result<(String, String), &'static str> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).map_err(|_| "not a valid URL")?;
    if parsed.scheme() != "https" {
        return Err("public_base_url must use https://");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("public_base_url must not carry credentials");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("public_base_url must not carry a query or fragment");
    }
    let parsed_host = parsed.host().ok_or("public_base_url has no host")?;
    if !hkask_types::net_guard::is_public_host(parsed_host) {
        return Err("public_base_url must name a publicly routable host");
    }
    let host = parsed
        .host_str()
        .ok_or("public_base_url has no host")?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return Err("public_base_url has no host");
    }
    let host_port = match parsed.port() {
        Some(p) => format!("{host}:{p}"),
        None => host,
    };
    let clean_path = parsed.path().trim_end_matches('/');
    let origin = parsed.origin().ascii_serialization();
    let base = if clean_path.is_empty() {
        origin
    } else {
        format!("{origin}{clean_path}")
    };
    Ok((base, host_port))
}

impl Config {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Ok(raw_port) = std::env::var("HKASK_NOSTR_GRASP_PORT") {
            let trimmed = raw_port.trim();
            if !trimmed.is_empty() {
                match trimmed.parse::<u16>() {
                    Ok(port) => cfg.port = port,
                    Err(_) => cfg.refused.push(RefusedEntry {
                        field: "port",
                        position: 0,
                        reason: "not a valid TCP port number".to_string(),
                    }),
                }
            }
        }

        if let Ok(raw_max) = std::env::var("HKASK_NOSTR_GRASP_MAX_BYTES") {
            let trimmed = raw_max.trim();
            if !trimmed.is_empty() {
                match trimmed.parse::<u64>() {
                    Ok(bytes) => cfg.max_bytes = bytes,
                    Err(_) => cfg.refused.push(RefusedEntry {
                        field: "max_bytes",
                        position: 0,
                        reason: "not a valid byte count".to_string(),
                    }),
                }
            }
        }

        if let Ok(raw_url) = std::env::var("HKASK_NOSTR_GRASP_PUBLIC_URL") {
            let trimmed = raw_url.trim();
            if !trimmed.is_empty() {
                match validate_public_base_url(trimmed) {
                    Ok((base, host)) => {
                        cfg.public_base_url = Some(base);
                        cfg.public_host = Some(host);
                    }
                    Err(reason) => cfg.refused.push(RefusedEntry {
                        field: "public_base_url",
                        position: 0,
                        reason: reason.to_string(),
                    }),
                }
            }
        }

        if let Ok(raw_authors) = std::env::var("HKASK_NOSTR_GRASP_AUTHORS") {
            for (idx, entry) in raw_authors
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                if let Some(pk) = parse_pubkey(entry) {
                    cfg.allowed_authors.insert(pk);
                } else {
                    cfg.refused.push(RefusedEntry {
                        field: "allowed_authors",
                        position: idx,
                        reason: "not a valid npub or 64-char hex public key".to_string(),
                    });
                }
            }
        }

        cfg
    }
}

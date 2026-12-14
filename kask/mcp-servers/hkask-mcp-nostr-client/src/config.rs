//! Operator configuration, read once at startup.
//!
//! Public data only: the identity's `npub`, the seed relays, and where the
//! local relay server announces its listener. The agent cannot change any of
//! them; no tool writes them. A value that does not parse is never guessed
//! at: it is reported as invalid by `nostr_account`.

use std::path::PathBuf;

use hkask_nostr_core::{IdentifierError, decode_npub, encode_npub};

/// Environment variable carrying the identity's `npub`.
pub const NPUB_ENV: &str = "HKASK_NOSTR_CLIENT_NPUB";
/// Environment variable carrying the seed relays, comma-separated.
pub const SEED_RELAYS_ENV: &str = "HKASK_NOSTR_CLIENT_SEED_RELAYS";
/// Environment variable carrying the Blossom media servers, comma-separated.
pub const BLOSSOM_SERVERS_ENV: &str = "HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS";
/// Environment variable carrying the NIP-34 public Git relays
/// (`kask.nostr.git.public_relays`), comma-separated.
pub const GIT_PUBLIC_RELAYS_ENV: &str = "HKASK_NOSTR_CLIENT_GIT_PUBLIC_RELAYS";
/// Environment variable carrying the NIP-34 private Git relays
/// (`kask.nostr.git.private_relays`), comma-separated.
pub const GIT_PRIVATE_RELAYS_ENV: &str = "HKASK_NOSTR_CLIENT_GIT_PRIVATE_RELAYS";
/// Environment variable carrying the optional public `https://` URL fronting
/// the local Blossom sidecar (`kask.nostr.blossom.public_base_url`).
pub const BLOSSOM_PUBLIC_URL_ENV: &str = "HKASK_NOSTR_BLOSSOM_PUBLIC_URL";
/// Environment variable carrying operator-allowlisted Cashu mints
/// (`kask.wallet.allowed_mints`), comma-separated.
pub const WALLET_ALLOWED_MINTS_ENV: &str = "HKASK_WALLET_ALLOWED_MINTS";

/// The Nostr identity this server reads for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    /// No `npub` is set.
    NotConfigured,
    /// A valid `npub`, in canonical text form, with its 32-byte key.
    Configured { npub: String, public_key: [u8; 32] },
    /// A value is set and is not an `npub`. The reason never repeats the
    /// value: it may be a secret key pasted into the wrong field.
    Invalid { reason: String },
}

/// What the server runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub identity: Identity,
    /// Seed relays as the operator wrote them, trimmed, first-seen order.
    pub seed_relays: Vec<String>,
    /// Blossom media servers as the operator wrote them, trimmed, first-seen order.
    pub blossom_servers: Vec<String>,
    /// Public NIP-34 Git relays (`kask.nostr.git.public_relays`), trimmed, first-seen order.
    pub git_public_relays: Vec<String>,
    /// Private NIP-34 Git relays (`kask.nostr.git.private_relays`), trimmed, first-seen order.
    pub git_private_relays: Vec<String>,
    /// Optional public `https://` base URL fronting the local Blossom sidecar.
    pub blossom_public_base_url: Option<String>,
    /// Operator-allowlisted Cashu mint URLs from `HKASK_WALLET_ALLOWED_MINTS`,
    /// when delivered by the host environment (`Some(vec![])` fails closed).
    pub wallet_allowed_mints: Option<Vec<String>>,
    /// The file the local relay server announces its listener in. `None`:
    /// this server was not told where to look, and reads no local relay.
    pub local_relay_announcement: Option<PathBuf>,
    /// The file the local Blossom sidecar announces its listener in.
    pub local_blossom_announcement: Option<PathBuf>,
    /// Loopback IPC fixture for editor-gated signing tests. Never present in
    /// an installed build; production still resolves only the editor's socket.
    #[cfg(feature = "test-fixture")]
    pub editor_signing_socket: Option<PathBuf>,
}

/// Why the configured value is not an `npub`, in words that repeat none of
/// it. A prefix is named only when it is one of the known Nostr prefixes:
/// that tells the operator which kind of value was pasted. Any other prefix
/// is text the operator typed, so it is not repeated.
fn invalid_reason(error: &IdentifierError) -> String {
    const KNOWN_PREFIXES: [&str; 5] = ["note", "nprofile", "nevent", "naddr", "nrelay"];
    match error {
        IdentifierError::NotBech32 => "the configured value is not a bech32 npub".to_string(),
        IdentifierError::WrongPrefix { found, .. } if found == "nsec" || found == "ncryptsec" => {
            "the configured value is a secret key, not a public npub; remove it from \
             kask.nostr.npub in settings"
                .to_string()
        }
        IdentifierError::WrongPrefix { found, .. } if KNOWN_PREFIXES.contains(&found.as_str()) => {
            format!("the configured value is a `{found}` identifier; an npub is required")
        }
        IdentifierError::WrongPrefix { .. } => {
            "the configured value is bech32 but is not an npub".to_string()
        }
        IdentifierError::WrongLength { found } => {
            format!("the configured npub holds {found} bytes; a public key is 32")
        }
    }
}

impl Config {
    /// Parse the two settings. Pure, so every rule is tested without
    /// touching the process environment.
    pub fn from_values(npub: Option<&str>, seed_relays: Option<&str>) -> Self {
        let identity = match npub.map(str::trim).filter(|raw| !raw.is_empty()) {
            None => Identity::NotConfigured,
            Some(raw) => match decode_npub(raw) {
                // Re-encoded, so the reported form is canonical lower case
                // whichever case the operator typed.
                Ok(public_key) => Identity::Configured {
                    npub: encode_npub(&public_key),
                    public_key,
                },
                Err(error) => Identity::Invalid {
                    reason: invalid_reason(&error),
                },
            },
        };

        let relays = split_dedup(seed_relays);

        Config {
            identity,
            seed_relays: relays,
            blossom_servers: Vec::new(),
            git_public_relays: Vec::new(),
            git_private_relays: Vec::new(),
            blossom_public_base_url: None,
            wallet_allowed_mints: None,
            local_relay_announcement: None,
            local_blossom_announcement: None,
            #[cfg(feature = "test-fixture")]
            editor_signing_socket: None,
        }
    }

    /// Set the Blossom media servers (`kask.nostr.blossom_servers`).
    #[must_use]
    pub fn with_blossom_servers(mut self, raw: Option<&str>) -> Self {
        self.blossom_servers = split_dedup(raw);
        self
    }

    /// Set the NIP-34 public Git relays (`kask.nostr.git.public_relays`).
    #[must_use]
    pub fn with_git_public_relays(mut self, raw: Option<&str>) -> Self {
        self.git_public_relays = split_dedup(raw);
        self
    }

    /// Set the NIP-34 private Git relays (`kask.nostr.git.private_relays`).
    #[must_use]
    pub fn with_git_private_relays(mut self, raw: Option<&str>) -> Self {
        self.git_private_relays = split_dedup(raw);
        self
    }

    /// Set the optional public `https://` base URL fronting the local Blossom sidecar.
    #[must_use]
    pub fn with_blossom_public_url(mut self, raw: Option<&str>) -> Self {
        self.blossom_public_base_url = raw
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self
    }

    /// Set operator-allowlisted Cashu mint URLs (`HKASK_WALLET_ALLOWED_MINTS`).
    /// `Some("")` records an explicit empty allowlist (`Some(vec![])`) so
    /// `nostr_publish_nutzap` fails closed instead of trusting caller input.
    #[must_use]
    pub fn with_wallet_allowed_mints(mut self, raw: Option<&str>) -> Self {
        self.wallet_allowed_mints = raw.map(|s| split_dedup(Some(s)));
        self
    }

    /// Look for the local relay's announcement at `path`.
    #[must_use]
    pub fn with_local_relay_announcement(mut self, path: PathBuf) -> Self {
        self.local_relay_announcement = Some(path);
        self
    }

    /// Look for the local Blossom sidecar's announcement at `path`.
    #[must_use]
    pub fn with_local_blossom_announcement(mut self, path: PathBuf) -> Self {
        self.local_blossom_announcement = Some(path);
        self
    }

    /// Point test-fixture publication at a loopback IPC signing fixture.
    #[cfg(feature = "test-fixture")]
    #[must_use]
    pub fn with_editor_signing_socket(mut self, path: PathBuf) -> Self {
        self.editor_signing_socket = Some(path);
        self
    }

    /// Read the settings the editor passes to this process. The local
    /// relay's announcement is looked for under the data directory, where
    /// the relay server writes it.
    pub fn from_env() -> Self {
        let npub = std::env::var(NPUB_ENV).ok();
        let seed_relays = std::env::var(SEED_RELAYS_ENV).ok();
        let blossom_servers = std::env::var(BLOSSOM_SERVERS_ENV).ok();
        let git_public_relays = std::env::var(GIT_PUBLIC_RELAYS_ENV).ok();
        let git_private_relays = std::env::var(GIT_PRIVATE_RELAYS_ENV).ok();
        let blossom_public_url = std::env::var(BLOSSOM_PUBLIC_URL_ENV).ok();
        let wallet_allowed_mints = std::env::var(WALLET_ALLOWED_MINTS_ENV).ok();
        Self::from_values(npub.as_deref(), seed_relays.as_deref())
            .with_blossom_servers(blossom_servers.as_deref())
            .with_git_public_relays(git_public_relays.as_deref())
            .with_git_private_relays(git_private_relays.as_deref())
            .with_blossom_public_url(blossom_public_url.as_deref())
            .with_wallet_allowed_mints(wallet_allowed_mints.as_deref())
            .with_local_relay_announcement(hkask_types::agent_paths::resolve_under_data_dir(
                &hkask_ipc_wire::nostr_wire::local_relay_announcement_path(),
            ))
            .with_local_blossom_announcement(hkask_types::agent_paths::resolve_under_data_dir(
                &hkask_ipc_wire::nostr_wire::local_blossom_announcement_path(),
            ))
    }
}

fn split_dedup(raw: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let entries = raw
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|entry| !entry.is_empty());
    for entry in entries {
        if !out.iter().any(|seen| seen == entry) {
            out.push(entry.to_string());
        }
    }
    out
}

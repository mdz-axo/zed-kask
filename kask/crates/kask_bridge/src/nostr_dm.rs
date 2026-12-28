//! Editor-only NIP-17 Private Direct Messages (<https://nostr-nips.com/nip-17>)
//! using NIP-44 v2 encryption (<https://nostr-nips.com/nip-44>) and NIP-59 Gift
//! Wrap (<https://nostr-nips.com/nip-59>).
//!
//! Security & privacy boundaries:
//! - Strictly NIP-17 (`kind: 14` rumor → `kind: 13` seal → `kind: 1059` gift
//!   wrap). Legacy NIP-04 (`kind: 4`) is intentionally not implemented.
//! - Runs strictly inside the editor process: never exposed as an MCP tool,
//!   never stored in the unencrypted loopback LMDB relay (`hkask-mcp-nostr-relay`),
//!   and never injected into Steer/LLM context.
//! - Local persistence uses a per-identity SQLCipher-encrypted SQLite database
//!   (`{data_dir}/nostr-dm/messages-{pubkey_hex}.db`) keyed with the operator's
//!   keychain password (`NOSTR_PASSWORD_CREDENTIAL_URL`).
//! - Sending a DM always requires explicit operator confirmation via a native
//!   editor prompt (never bypassed by `kask.nostr.autopublish`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, AsyncApp, PromptLevel};
use hkask_ipc_wire::nostr_wire::MAX_CONTENT_CHARS;
use nostr::event::{FinalizeEvent, FinalizeUnsignedEvent};
use nostr::nips::nip59;
use nostr_sdk::prelude::{
    Client, Event, EventBuilder, Filter, Keys, Kind, PublicKey, SecretKey as SdkSecretKey, Tag,
    ToBech32,
};
use nostr_sdk::transport::websocket::WebSocketTransport;
use rusqlite::{Connection, params};
#[cfg(not(test))]
use settings::Settings as _;
use zeroize::Zeroizing;

use crate::credentials::{NOSTR_NCRYPTSEC_CREDENTIAL_URL, NOSTR_PASSWORD_CREDENTIAL_URL};
#[cfg(not(test))]
use crate::settings::KaskSettings;

/// One decrypted NIP-17 direct message stored in the local SQLCipher database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmMessage {
    pub rumor_id: String,
    pub peer_pubkey_hex: String,
    pub sender_pubkey_hex: String,
    pub created_at: u64,
    pub content: String,
    pub outgoing: bool,
}

/// Summary of one DM conversation partner for the panel's thread list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmThreadSummary {
    pub peer_pubkey_hex: String,
    pub peer_npub: String,
    pub last_message: String,
    pub last_created_at: u64,
    pub message_count: usize,
}

/// Result of syncing `kind: 1059` gift wraps from configured `wss://` relays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmSyncReport {
    pub fetched_wraps: usize,
    pub newly_stored: usize,
    pub failed_relays: Vec<String>,
    pub threads: Vec<DmThreadSummary>,
}

/// Result of sending a NIP-17 DM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmSendReport {
    pub message: DmMessage,
    pub relays_accepted: usize,
    pub relays_failed: usize,
}

/// Pure SQLCipher store for decrypted NIP-17 direct messages.
pub struct DmStore {
    conn: Connection,
}

impl DmStore {
    /// Open (or create) the SQLCipher-encrypted DM database at `path`.
    pub fn open(path: &Path, passphrase: &str) -> Result<Self, String> {
        if passphrase.is_empty() {
            return Err("DM store passphrase cannot be empty".to_string());
        }
        let key_pragma =
            hkask_storage::pragma_key_sql(passphrase).map_err(|message| message.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create DM store directory: {err}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                if let Err(err) =
                    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                {
                    tracing::warn!(%err, "failed to set 0700 permissions on DM store directory");
                }
            }
        }
        let conn = Connection::open(path)
            .map_err(|err| format!("failed to open DM SQLCipher database: {err}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if let Err(err) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            {
                tracing::warn!(%err, "failed to set 0600 permissions on DM SQLCipher database");
            }
        }
        conn.execute_batch(&format!(
            "{key_pragma}
             {}
             CREATE TABLE IF NOT EXISTS dm_messages (
                 rumor_id TEXT PRIMARY KEY,
                 wrap_id TEXT,
                 peer_pubkey TEXT NOT NULL,
                 sender_pubkey TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 content TEXT NOT NULL,
                 outgoing INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_dm_peer_time
                 ON dm_messages(peer_pubkey, created_at ASC);",
            hkask_storage::WAL_PRAGMA_BATCH
        ))
        .map_err(|err| format!("failed to unlock or initialize DM SQLCipher database: {err}"))?;
        Ok(Self { conn })
    }

    /// Insert a decrypted message idempotently by `rumor_id`. Returns `true` if newly inserted.
    pub fn insert(&self, msg: &DmMessage, wrap_id: Option<&str>) -> Result<bool, String> {
        let rows = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO dm_messages
                 (rumor_id, wrap_id, peer_pubkey, sender_pubkey, created_at, content, outgoing)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    msg.rumor_id,
                    wrap_id,
                    msg.peer_pubkey_hex,
                    msg.sender_pubkey_hex,
                    msg.created_at as i64,
                    msg.content,
                    if msg.outgoing { 1i64 } else { 0i64 },
                ],
            )
            .map_err(|err| format!("failed to store DM message: {err}"))?;
        Ok(rows > 0)
    }

    /// List all DM threads ordered by most recent message first.
    pub fn list_threads(&self) -> Result<Vec<DmThreadSummary>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT peer_pubkey,
                        (SELECT content FROM dm_messages m2
                         WHERE m2.peer_pubkey = m1.peer_pubkey
                         ORDER BY m2.created_at DESC, m2.rumor_id DESC LIMIT 1) AS last_msg,
                        MAX(created_at) AS last_at,
                        COUNT(*) AS cnt
                 FROM dm_messages m1
                 GROUP BY peer_pubkey
                 ORDER BY last_at DESC",
            )
            .map_err(|err| format!("failed to query DM threads: {err}"))?;
        let rows = stmt
            .query_map([], |row| {
                let peer_hex: String = row.get(0)?;
                let last_message: String = row.get(1)?;
                let last_at: i64 = row.get(2)?;
                let count: i64 = row.get(3)?;
                Ok((
                    peer_hex,
                    last_message,
                    last_at.max(0) as u64,
                    count.max(0) as usize,
                ))
            })
            .map_err(|err| format!("failed to read DM threads: {err}"))?;

        let mut threads = Vec::new();
        for row in rows {
            let (peer_pubkey_hex, last_message, last_created_at, message_count) =
                row.map_err(|err| format!("failed to decode DM thread row: {err}"))?;
            let peer_npub = PublicKey::from_hex(&peer_pubkey_hex)
                .ok()
                .and_then(|pk| pk.to_bech32().ok())
                .unwrap_or_else(|| peer_pubkey_hex.clone());
            threads.push(DmThreadSummary {
                peer_pubkey_hex,
                peer_npub,
                last_message,
                last_created_at,
                message_count,
            });
        }
        Ok(threads)
    }

    /// List all messages for one peer in chronological reading order.
    pub fn messages_for_peer(&self, peer_pubkey_hex: &str) -> Result<Vec<DmMessage>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT rumor_id, peer_pubkey, sender_pubkey, created_at, content, outgoing
                 FROM dm_messages
                 WHERE peer_pubkey = ?1
                 ORDER BY created_at ASC, rumor_id ASC",
            )
            .map_err(|err| format!("failed to query DM messages: {err}"))?;
        let rows = stmt
            .query_map(params![peer_pubkey_hex], |row| {
                let created_at: i64 = row.get(3)?;
                let outgoing: i64 = row.get(5)?;
                Ok(DmMessage {
                    rumor_id: row.get(0)?,
                    peer_pubkey_hex: row.get(1)?,
                    sender_pubkey_hex: row.get(2)?,
                    created_at: created_at.max(0) as u64,
                    content: row.get(4)?,
                    outgoing: outgoing != 0,
                })
            })
            .map_err(|err| format!("failed to read DM messages: {err}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| format!("failed to decode DM message row: {err}"))?);
        }
        Ok(out)
    }
}

/// Parse a recipient public key (`npub1…` or 64-char hex) into a `PublicKey`.
pub fn parse_recipient_pubkey(raw: &str) -> Result<PublicKey, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a recipient npub or 64-character hex public key.".to_string());
    }
    if trimmed.starts_with("nsec1") || trimmed.starts_with("ncryptsec1") {
        return Err(
            "That looks like a secret key, not a public key. Nothing was sent.".to_string(),
        );
    }
    PublicKey::parse(trimmed)
        .map_err(|_| "Recipient must be a valid npub1… or 64-character hex pubkey.".to_string())
}

/// Build a NIP-17 `kind: 14` rumor and wrap it as a NIP-59 `kind: 1059` Gift Wrap
/// for `receiver` using NIP-44 v2 encryption.
pub fn wrap_nip17_dm(
    sender_keys: &Keys,
    receiver: &PublicKey,
    content: &str,
) -> Result<(Event, String, u64), String> {
    let mut rumor = EventBuilder::new(Kind::PrivateDirectMessage, content)
        .tag(Tag::public_key(*receiver))
        .finalize_unsigned(sender_keys.public_key());
    rumor.ensure_id();
    let rumor_id = rumor.id.map(|id| id.to_hex()).unwrap_or_default();
    let created_at = rumor.created_at.as_secs();
    let wrap = nip59::GiftWrapBuilder::new(*receiver, rumor)
        .finalize(sender_keys)
        .map_err(|err| format!("NIP-59 gift wrap failed: {err}"))?;
    Ok((wrap, rumor_id, created_at))
}

/// Unwrap one NIP-59 `kind: 1059` Gift Wrap using `my_keys` and extract a
/// verified NIP-17 `kind: 14` direct message.
pub fn unwrap_nip17_dm(my_keys: &Keys, wrap: &Event) -> Result<Option<DmMessage>, String> {
    if wrap.kind != Kind::GiftWrap {
        return Ok(None);
    }
    let unwrapped = nip59::extract_rumor(my_keys, wrap)
        .map_err(|err| format!("NIP-59 unwrap failed: {err}"))?;
    let rumor = unwrapped.rumor;
    if rumor.kind != Kind::PrivateDirectMessage {
        return Ok(None);
    }
    let my_hex = my_keys.public_key().to_hex();
    let sender_hex = unwrapped.sender.to_hex();
    let outgoing = sender_hex == my_hex;
    let peer_pubkey_hex = if outgoing {
        rumor
            .tags
            .public_keys()
            .next()
            .map(|pk| pk.to_hex())
            .unwrap_or_else(|| my_hex.clone())
    } else {
        sender_hex.clone()
    };
    let rumor_id = rumor
        .id
        .map(|id| id.to_hex())
        .unwrap_or_else(|| wrap.id.to_hex());
    Ok(Some(DmMessage {
        rumor_id,
        peer_pubkey_hex,
        sender_pubkey_hex: sender_hex,
        created_at: rumor.created_at.as_secs(),
        content: rumor.content,
        outgoing,
    }))
}

fn dm_db_path_for_pubkey(pubkey: &PublicKey) -> PathBuf {
    crate::resolve_data_dir()
        .join("nostr-dm")
        .join(format!("messages-{}.db", pubkey.to_hex()))
}

fn is_public_wss_relay(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw.trim()) else {
        return false;
    };
    // The shared transport supports loopback plain WS for other callers;
    // DM admission must not inherit that exception.
    if url.scheme() != "wss"
        || url[url::Position::BeforeUsername..url::Position::AfterPort].contains('@')
    {
        return false;
    }
    let Some(host) = url.host() else {
        return false;
    };
    !matches!(&host, url::Host::Ipv6(ip) if hkask_types::net_guard::is_nat64_ipv6(*ip))
        && hkask_types::net_guard::is_public_host(host)
}

/// Resources belong to one invocation. The transport sees metadata/ciphertext,
/// but no private key material or DM plaintext. Identity loading stays lazy so
/// send discovery and native approval precede key access.
struct DmResources {
    transport: Arc<dyn WebSocketTransport>,
    #[cfg(test)]
    keys: Keys,
    #[cfg(test)]
    password: Zeroizing<String>,
    #[cfg(test)]
    db_path: PathBuf,
    #[cfg(test)]
    trace: Arc<tests::FixtureTrace>,
    #[cfg(test)]
    fetch_max_events: Option<usize>,
    #[cfg(test)]
    remove_self_copy_relays: bool,
}

impl DmResources {
    fn seed_relays(_cx: &mut AsyncApp) -> Result<Vec<String>, String> {
        #[cfg(test)]
        {
            _cx.update(|cx| {
                cx.try_global::<tests::DmFixtureBinding>()
                    .filter(|binding| binding.resources.is_some())
                    .map(|binding| binding.seed_relays.clone())
            })
            .ok_or_else(|| "DM fixture resources are not bound.".to_string())
        }
        #[cfg(not(test))]
        {
            Ok(_cx.update(|cx| KaskSettings::get_global(cx).nostr.seed_relays.clone()))
        }
    }

    fn bind(_cx: &mut AsyncApp) -> Result<Self, String> {
        #[cfg(test)]
        {
            _cx.update(|cx| {
                cx.try_global::<tests::DmFixtureBinding>()?;
                cx.global_mut::<tests::DmFixtureBinding>().resources.take()
            })
            .ok_or_else(|| "DM fixture resources are not bound.".to_string())
        }
        #[cfg(not(test))]
        {
            Ok(Self {
                transport: Arc::new(
                    hkask_mcp_server::nostr_transport::GuardedWebsocketTransport::system(false),
                ),
            })
        }
    }

    async fn load_identity(&self) -> Result<(Keys, Zeroizing<String>), String> {
        #[cfg(test)]
        {
            self.trace.record("identity");
            Ok((self.keys.clone(), self.password.clone()))
        }
        #[cfg(not(test))]
        {
            load_keys_and_passphrase().await
        }
    }

    fn db_path(&self, _pubkey: &PublicKey) -> PathBuf {
        #[cfg(test)]
        {
            self.db_path.clone()
        }
        #[cfg(not(test))]
        {
            dm_db_path_for_pubkey(_pubkey)
        }
    }

    fn client(&self) -> Client {
        Client::builder()
            .websocket_transport(self.transport.clone())
            .build()
    }

    fn client_with_signer(&self, keys: Keys) -> Client {
        Client::builder()
            .authenticator(nostr_sdk::prelude::SignerAuthenticator::new(keys))
            .websocket_transport(self.transport.clone())
            .build()
    }
}

async fn load_keys_and_passphrase() -> Result<(Keys, Zeroizing<String>), String> {
    let ncryptsec_bytes = hkask_keystore::Keychain
        .retrieve_by_url_async(NOSTR_NCRYPTSEC_CREDENTIAL_URL)
        .await
        .map_err(|_| {
            "No Nostr secret key is saved in the keychain. Save your nsec in Settings → Kask → Nostr."
                .to_string()
        })?;
    let password_bytes = hkask_keystore::Keychain
        .retrieve_by_url_async(NOSTR_PASSWORD_CREDENTIAL_URL)
        .await
        .map_err(|_| {
            "No Nostr encryption password is saved in the keychain. Save your key in Settings → Kask → Nostr."
                .to_string()
        })?;
    let ncryptsec = Zeroizing::new(
        String::from_utf8(ncryptsec_bytes.to_vec())
            .map_err(|_| "Stored Nostr ncryptsec is not valid UTF-8.".to_string())?,
    );
    let password = Zeroizing::new(
        String::from_utf8(password_bytes.to_vec())
            .map_err(|_| "Stored Nostr password is not valid UTF-8.".to_string())?,
    );
    if ncryptsec.is_empty() || password.is_empty() {
        return Err(
            "Nostr keychain entries are empty. Save your key in Settings → Kask → Nostr."
                .to_string(),
        );
    }
    let signer_key =
        hkask_nostr_signer::decrypt_ncryptsec(&ncryptsec, &password).map_err(|_| {
            "Could not decrypt the saved Nostr key with the saved password.".to_string()
        })?;
    let raw_bytes = signer_key.to_zeroizing_bytes();
    let sdk_secret = SdkSecretKey::from_slice(&*raw_bytes)
        .map_err(|_| "Decrypted Nostr key was not valid secp256k1 bytes.".to_string())?;
    drop(raw_bytes);
    drop(signer_key);
    Ok((Keys::new(sdk_secret), password))
}

/// Load locally stored DM threads from the SQLCipher database (zero network calls).
pub async fn load_local_threads() -> Result<Vec<DmThreadSummary>, String> {
    let (keys, password) = load_keys_and_passphrase().await?;
    let path = dm_db_path_for_pubkey(&keys.public_key());
    if !path.exists() {
        return Ok(Vec::new());
    }
    let store = DmStore::open(&path, &password)?;
    store.list_threads()
}

/// Load locally stored messages for a specific peer (zero network calls).
pub async fn load_local_messages(peer_pubkey_hex: String) -> Result<Vec<DmMessage>, String> {
    let (keys, password) = load_keys_and_passphrase().await?;
    let path = dm_db_path_for_pubkey(&keys.public_key());
    if !path.exists() {
        return Ok(Vec::new());
    }
    let store = DmStore::open(&path, &password)?;
    store.messages_for_peer(&peer_pubkey_hex)
}

/// Fetch `kind: 1059` NIP-59 gift wraps for the configured identity from
/// `kask.nostr.seed_relays` plus the identity's advertised NIP-17 `kind: 10050`
/// DM inbox relays, unwrap NIP-17 `kind: 14` messages inside the editor, and
/// store them in the identity-scoped SQLCipher database.
pub async fn sync_dms(cx: &mut AsyncApp) -> Result<DmSyncReport, String> {
    let seed_relays = DmResources::seed_relays(cx)?;
    let relays: Vec<String> = seed_relays
        .into_iter()
        .filter(|r| is_public_wss_relay(r))
        .take(8)
        .collect();
    if relays.is_empty() {
        return Err(
            "No usable public wss:// seed relays configured in Settings → Kask → Nostr."
                .to_string(),
        );
    }

    let resources = DmResources::bind(cx)?;
    let (keys, password) = resources.load_identity().await?;
    let client = resources.client_with_signer(keys.clone());
    let mut failed_relays = Vec::new();
    let mut connected_relays: Vec<String> = Vec::new();
    for relay in &relays {
        let normalized = relay.trim_end_matches('/').to_string();
        if connected_relays
            .iter()
            .any(|seen| seen.eq_ignore_ascii_case(&normalized))
        {
            continue;
        }
        match client.add_relay(relay.as_str()).await {
            Ok(_) => connected_relays.push(normalized),
            Err(err) => failed_relays.push(format!("{relay}: {err}")),
        }
    }
    client.connect().await;

    // Discover the local identity's own NIP-17 `kind: 10050` DM inbox relays
    // on the connected seed relays and add any distinct inbox relays so
    // messages delivered there are not missed.
    let inbox_filter = Filter::new()
        .kind(Kind::Custom(DM_INBOX_RELAYS_KIND))
        .author(keys.public_key())
        .limit(4);
    let inbox_fetch = client
        .fetch_events(inbox_filter)
        .timeout(Duration::from_secs(5));
    #[cfg(test)]
    let inbox_fetch = match resources.fetch_max_events {
        Some(max) => inbox_fetch.max_events(max),
        None => inbox_fetch,
    };
    if let Ok(list) = inbox_fetch.await {
        let collected: Vec<Event> = list.into_iter().collect();
        let own_inbox_relays = extract_dm_inbox_relays(&collected);
        let mut added_inbox = false;
        for relay in own_inbox_relays {
            if connected_relays
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&relay))
            {
                continue;
            }
            match client.add_relay(relay.as_str()).await {
                Ok(_) => {
                    connected_relays.push(relay);
                    added_inbox = true;
                }
                Err(err) => failed_relays.push(format!("{relay}: {err}")),
            }
        }
        if added_inbox {
            client.connect().await;
        }
    }

    // Page backwards with `until` until a short page. A single 100-event
    // window can never reach gift wraps older than the newest page.
    let mut events = BTreeSet::new();
    let mut until: Option<nostr_sdk::prelude::Timestamp> = None;
    loop {
        let mut filter = Filter::new()
            .kind(Kind::GiftWrap)
            .pubkey(keys.public_key())
            .limit(100);
        if let Some(until) = until {
            filter = filter.until(until);
        }
        let fetch = client.fetch_events(filter).timeout(Duration::from_secs(10));
        // A small fixture buffer deterministically exercises the SDK's fetch
        // error without thousands of events or changing the production
        // request/timeout.
        #[cfg(test)]
        let fetch = match resources.fetch_max_events {
            Some(max) => fetch.max_events(max),
            None => fetch,
        };
        let page = match fetch.await {
            Ok(page) => page,
            Err(err) => {
                client.disconnect().await;
                return Err(format!("Failed to fetch NIP-17 gift wraps: {err}"));
            }
        };
        let received = page.len();
        let oldest = page.iter().map(|event| event.created_at).min();
        let known_before = events.len();
        events.extend(page);
        if received < 100 {
            break;
        }
        let Some(oldest) = oldest else {
            break;
        };
        if events.len() == known_before {
            // The relay repeated a page; avoid an infinite loop.
            break;
        }
        if oldest.as_secs() == 0 {
            break;
        }
        until = Some(nostr_sdk::prelude::Timestamp::from_secs(
            oldest.as_secs() - 1,
        ));
    }
    client.disconnect().await;

    let store = DmStore::open(&resources.db_path(&keys.public_key()), &password)?;
    let fetched_wraps = events.len();
    let mut newly_stored = 0usize;
    for wrap in events.iter() {
        if let Ok(Some(msg)) = unwrap_nip17_dm(&keys, wrap) {
            if store.insert(&msg, Some(&wrap.id.to_hex()))? {
                newly_stored += 1;
            }
        }
    }
    let threads = store.list_threads()?;
    Ok(DmSyncReport {
        fetched_wraps,
        newly_stored,
        failed_relays,
        threads,
    })
}

/// NIP-17 preferred DM inbox relay list kind (`kind: 10050`).
pub const DM_INBOX_RELAYS_KIND: u16 = 10_050;

/// Maximum recipient `kind: 10050` relays contacted per DM send (NIP-17 recommends 1–3).
const MAX_RECIPIENT_DM_RELAYS: usize = 3;

/// Extract up to `MAX_RECIPIENT_DM_RELAYS` SSRF-validated public `wss://`
/// relays from the newest NIP-17 `kind: 10050` event in `events`.
pub fn extract_dm_inbox_relays(events: &[Event]) -> Vec<String> {
    let Some(newest) = events
        .iter()
        .filter(|ev| ev.kind == Kind::Custom(DM_INBOX_RELAYS_KIND))
        .max_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        })
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for tag in newest.tags.iter() {
        let parts = tag.as_slice();
        if parts.first().map(String::as_str) != Some("relay") {
            continue;
        }
        let Some(raw) = parts.get(1).map(|s| s.trim()) else {
            continue;
        };
        if !is_public_wss_relay(raw) {
            continue;
        }
        let normalized = raw.trim_end_matches('/').to_string();
        if !out
            .iter()
            .any(|seen: &String| seen.eq_ignore_ascii_case(&normalized))
        {
            out.push(normalized);
            if out.len() == MAX_RECIPIENT_DM_RELAYS {
                break;
            }
        }
    }
    out
}

/// Filter configured seed relays to SSRF-validated public `wss://` relays
/// before opening outbound DM discovery connections (`B1-SEC-01`).
fn filter_public_wss_seed_relays(seed_relays: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in seed_relays {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !is_public_wss_relay(trimmed) {
            tracing::warn!(
                target: "hkask.nostr.dm",
                "skipping non-public or non-wss seed relay during DM inbox discovery"
            );
            continue;
        }
        let normalized = trimmed.trim_end_matches('/').to_string();
        if !out
            .iter()
            .any(|seen: &String| seen.eq_ignore_ascii_case(&normalized))
        {
            out.push(normalized);
        }
    }
    out
}

/// Look up a recipient's NIP-17 `kind: 10050` DM inbox relays using the
/// operator's configured `seed_relays` (bounded 5s read; SSRF-filtered).
async fn discover_recipient_dm_relays(
    recipient: PublicKey,
    seed_relays: &[String],
    resources: &DmResources,
) -> Vec<String> {
    #[cfg(test)]
    resources.trace.record("discovery");
    let valid_relays = filter_public_wss_seed_relays(seed_relays);
    if valid_relays.is_empty() {
        return Vec::new();
    }
    let client = resources.client();
    for relay in &valid_relays {
        if let Err(err) = client.add_relay(relay.as_str()).await {
            tracing::warn!(
                target: "hkask.nostr.dm",
                %relay,
                %err,
                "failed to register seed relay for DM inbox discovery"
            );
        }
    }
    client.connect().await;
    let filter = Filter::new()
        .kind(Kind::Custom(DM_INBOX_RELAYS_KIND))
        .author(recipient)
        .limit(4);
    let fetch = client.fetch_events(filter).timeout(Duration::from_secs(5));
    #[cfg(test)]
    let fetch = match resources.fetch_max_events {
        Some(max) => fetch.max_events(max),
        None => fetch,
    };
    let events = fetch.await;
    client.disconnect().await;
    match events {
        Ok(list) => {
            #[cfg(test)]
            resources.trace.record(if list.is_empty() {
                "discovery_empty"
            } else {
                "discovery_events"
            });
            let collected: Vec<Event> = list.into_iter().collect();
            extract_dm_inbox_relays(&collected)
        }
        Err(err) => {
            #[cfg(test)]
            resources.trace.record("discovery_error");
            tracing::debug!(%err, "NIP-17 kind:10050 discovery failed; falling back to seed relays");
            Vec::new()
        }
    }
}

/// Send a NIP-17 encrypted DM (NIP-44 v2 + NIP-59 Gift Wrap) after mandatory
/// native operator approval (`window.prompt`, never bypassed by `autopublish`).
pub async fn send_dm(
    recipient_raw: String,
    content: String,
    cx: &mut AsyncApp,
) -> Result<DmSendReport, String> {
    send_dm_with_detail(
        recipient_raw,
        content.clone(),
        content,
        MAX_CONTENT_CHARS,
        cx,
    )
    .await
}

/// Verify a signed WoN assessment DM before any approval prompt or send: the
/// event must be a Rubric Result, signed by its named assessor, and addressed
/// to its named submitter. Pure validation — no UI, network, keychain, clock.
fn validate_signed_assessment_dm(
    recipient_raw: &str,
    signed_event_json: &str,
) -> Result<hkask_won::VerifiedWonEvent, String> {
    let verified = hkask_won::decode_event_json(signed_event_json)
        .map_err(|error| format!("signed WoN assessment did not verify: {error}"))?;
    let hkask_won::WonEvent::RubricResult(result) = &verified.event else {
        return Err("the signed WoN event is not a Rubric Result".to_string());
    };
    if verified.author_pubkey != result.assessor {
        return Err("the Rubric Result signer is not its named assessor".to_string());
    }
    let recipient = parse_recipient_pubkey(recipient_raw)?;
    if result.submitter != recipient.to_hex() {
        return Err("the DM recipient is not the Rubric Result's submitter".to_string());
    }
    Ok(verified)
}

/// Send a signed WoN condition-of-work assessment as the content of a NIP-17
/// DM. The assessment is verified before the approval prompt; the prompt shows
/// the caller's human-readable summary plus the event identity, not raw JSON.
pub async fn send_signed_event_dm(
    recipient_raw: String,
    signed_event_json: String,
    summary: String,
    cx: &mut AsyncApp,
) -> Result<DmSendReport, String> {
    let verified = validate_signed_assessment_dm(&recipient_raw, &signed_event_json)?;
    let detail = format!(
        "{summary}\n\nSigned event: {}\nAuthor: {}\nKind: {}",
        verified.event_id,
        verified.author_pubkey,
        hkask_nostr_core::KIND_WON_RUBRIC_RESULT
    );
    send_dm_with_detail(
        recipient_raw,
        signed_event_json,
        detail,
        hkask_nostr_core::MAX_WON_CONTENT_BYTES,
        cx,
    )
    .await
}

/// Mandatory native operator approval for a NIP-17 DM. Returns `Ok(())` only
/// when the operator picks "Send DM"; Cancel, a dismissed prompt, or no open
/// window is an error, and the caller must not sign or send.
async fn request_dm_approval(
    cx: &mut AsyncApp,
    recipient: &PublicKey,
    relay_label: &str,
    recipient_relays: &[String],
    approval_detail: &str,
) -> Result<(), String> {
    let window = cx
        .update(|cx| {
            cx.active_window()
                .or_else(|| cx.windows().into_iter().next())
        })
        .ok_or_else(|| {
            "Sending a NIP-17 DM requires an open editor window for approval.".to_string()
        })?;
    let recipient_npub = recipient.to_bech32().unwrap_or_else(|_| recipient.to_hex());
    let prompt_msg =
        format!("Send encrypted NIP-17 DM (NIP-44 + NIP-59 Gift Wrap) to {recipient_npub}?");
    let detail = format!(
        "{relay_label}: {}\n\n{}",
        recipient_relays.join(", "),
        approval_detail
    );
    let answer = cx.update_window(window, |_, window, cx| {
        window.prompt(
            PromptLevel::Warning,
            &prompt_msg,
            Some(&detail),
            &["Send DM", "Cancel"],
            cx,
        )
    });
    match answer {
        Ok(rx) => match rx.await {
            Ok(0) => Ok(()),
            _ => Err("Cancelled: encrypted DM was not signed or sent.".to_string()),
        },
        Err(_) => Err("Cancelled: encrypted DM was not signed or sent.".to_string()),
    }
}

async fn send_dm_with_detail(
    recipient_raw: String,
    content: String,
    approval_detail: String,
    max_content_chars: usize,
    cx: &mut AsyncApp,
) -> Result<DmSendReport, String> {
    let recipient = parse_recipient_pubkey(&recipient_raw)?;
    if content.trim().is_empty() {
        return Err("Write a message before sending.".to_string());
    }
    if content.chars().count() > max_content_chars {
        return Err(format!(
            "Message is {} characters; maximum is {max_content_chars}.",
            content.chars().count()
        ));
    }

    let seed_relays = DmResources::seed_relays(cx)?;
    let relays: Vec<String> = seed_relays
        .into_iter()
        .filter(|r| is_public_wss_relay(r))
        .take(8)
        .collect();
    if relays.is_empty() {
        return Err(
            "No usable public wss:// seed relays configured in Settings → Kask → Nostr."
                .to_string(),
        );
    }

    // Discover recipient inbox relays before displaying their delivery targets.
    // The separate self-copy still uses the operator's configured seeds.
    let resources = DmResources::bind(cx)?;
    let inbox_relays = discover_recipient_dm_relays(recipient, &relays, &resources).await;
    let (recipient_relays, relay_label) = if !inbox_relays.is_empty() {
        (inbox_relays, "Recipient NIP-17 inbox relays (kind:10050)")
    } else {
        (
            relays.clone(),
            "Seed relays (fallback — no usable recipient inbox relays discovered)",
        )
    };

    // Mandatory operator confirmation before touching the keychain or signing.
    #[cfg(test)]
    resources.trace.record("approval_requested");
    request_dm_approval(
        cx,
        &recipient,
        relay_label,
        &recipient_relays,
        &approval_detail,
    )
    .await?;

    #[cfg(test)]
    resources.trace.record("approved");
    let (keys, password) = resources.load_identity().await?;
    let (recipient_wrap, rumor_id, created_at) = wrap_nip17_dm(&keys, &recipient, &content)?;
    #[cfg(test)]
    resources.trace.record("recipient_wrap");
    // Self-copy wrap so outgoing messages also sync back across devices per NIP-17,
    // using the exact same `created_at` and computed rumor ID so sync deduplicates.
    let mut self_rumor = EventBuilder::new(Kind::PrivateDirectMessage, &content)
        .custom_created_at(nostr_sdk::prelude::Timestamp::from(created_at))
        .tag(Tag::public_key(recipient))
        .finalize_unsigned(keys.public_key());
    self_rumor.ensure_id();
    let self_wrap = nip59::GiftWrapBuilder::new(keys.public_key(), self_rumor)
        .finalize(&keys)
        .map_err(|err| format!("NIP-59 self-copy gift wrap failed: {err}"))?;

    #[cfg(test)]
    resources.trace.record("self_wrap");
    let recipient_client = resources.client();
    for relay in &recipient_relays {
        if let Err(err) = recipient_client.add_relay(relay.as_str()).await {
            tracing::warn!(%relay, %err, "NIP-17 DM: failed to add recipient relay");
        }
    }
    recipient_client.connect().await;
    let send_out = recipient_client.send_event(&recipient_wrap).await;
    recipient_client.disconnect().await;
    let send_out = send_out.map_err(|err| format!("Failed to send NIP-17 gift wrap: {err}"))?;

    // Publish self-copy wrap to the operator's own seed relays.
    let self_client = resources.client();
    for relay in &relays {
        let _ = self_client.add_relay(relay.as_str()).await;
    }
    #[cfg(test)]
    if resources.remove_self_copy_relays {
        // Model an SDK-state failure after recipient success, not a network
        // outage: the real send_event must reject its now-empty relay set.
        assert!(!self_client.relays().await.is_empty());
        self_client
            .remove_all_relays()
            .await
            .expect("fixture relay removal");
        assert!(self_client.relays().await.is_empty());
        resources.trace.record("self_copy_relays_removed");
    }
    self_client.connect().await;
    if let Err(err) = self_client.send_event(&self_wrap).await {
        #[cfg(test)]
        resources
            .trace
            .record(&format!("self_copy_sdk_error:{err}"));
        tracing::warn!(%err, "NIP-17 DM: self-copy gift wrap send failed");
    }
    self_client.disconnect().await;

    let relays_accepted = send_out.success.len();
    let relays_failed = send_out.failed.len();
    if relays_accepted == 0 {
        return Err(format!(
            "No relay accepted the encrypted DM ({relays_failed} failed)."
        ));
    }

    let message = DmMessage {
        rumor_id,
        peer_pubkey_hex: recipient.to_hex(),
        sender_pubkey_hex: keys.public_key().to_hex(),
        created_at,
        content,
        outgoing: true,
    };
    let store = DmStore::open(&resources.db_path(&keys.public_key()), &password)?;
    store.insert(&message, Some(&recipient_wrap.id.to_hex()))?;
    #[cfg(test)]
    resources.trace.record("stored");

    Ok(DmSendReport {
        message,
        relays_accepted,
        relays_failed,
    })
}

#[cfg(test)]
mod tests;

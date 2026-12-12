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
//! - Local persistence uses a SQLCipher-encrypted SQLite database
//!   (`{data_dir}/nostr-dm/messages.db`) keyed with the operator's keychain
//!   password (`NOSTR_PASSWORD_CREDENTIAL_URL`).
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

fn dm_db_path() -> PathBuf {
    crate::resolve_data_dir()
        .join("nostr-dm")
        .join("messages.db")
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

    fn db_path(&self) -> PathBuf {
        #[cfg(test)]
        {
            self.db_path.clone()
        }
        #[cfg(not(test))]
        {
            dm_db_path()
        }
    }

    fn client(&self) -> Client {
        Client::builder()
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
    let (_, password) = load_keys_and_passphrase().await?;
    let path = dm_db_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let store = DmStore::open(&path, &password)?;
    store.list_threads()
}

/// Load locally stored messages for a specific peer (zero network calls).
pub async fn load_local_messages(peer_pubkey_hex: String) -> Result<Vec<DmMessage>, String> {
    let (_, password) = load_keys_and_passphrase().await?;
    let path = dm_db_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let store = DmStore::open(&path, &password)?;
    store.messages_for_peer(&peer_pubkey_hex)
}

/// Fetch `kind: 1059` NIP-59 gift wraps for the configured identity from
/// `kask.nostr.seed_relays`, unwrap NIP-17 `kind: 14` messages inside the editor,
/// and store them in the SQLCipher database.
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
    let client = resources.client();
    let mut failed_relays = Vec::new();
    for relay in &relays {
        if let Err(err) = client.add_relay(relay.as_str()).await {
            failed_relays.push(format!("{relay}: {err}"));
        }
    }
    client.connect().await;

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

    let store = DmStore::open(&resources.db_path(), &password)?;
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

/// Extract up to [`MAX_RECIPIENT_DM_RELAYS`] SSRF-validated public `wss://`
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
    // Self-copy wrap so outgoing messages also sync back across devices per NIP-17.
    let self_rumor = EventBuilder::new(Kind::PrivateDirectMessage, &content)
        .tag(Tag::public_key(recipient))
        .finalize_unsigned(keys.public_key());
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
    let store = DmStore::open(&resources.db_path(), &password)?;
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
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};

    use async_wsocket::Message;
    use futures::channel::mpsc;
    use futures::future::BoxFuture;
    use futures::{Sink, StreamExt};
    use nostr_sdk::error::Error as SdkError;
    use nostr_sdk::transport::websocket::{WebSocketSink, WebSocketStream};
    use serde_json::{Value, json};

    const FIXTURE_PASSWORD: &str = "synthetic-dm-fixture-password";

    pub(super) struct DmFixtureBinding {
        pub(super) seed_relays: Vec<String>,
        pub(super) resources: Option<DmResources>,
    }

    impl gpui::Global for DmFixtureBinding {}

    #[derive(Debug, Default)]
    pub(super) struct FixtureTrace {
        targets: Mutex<Vec<String>>,
        requests: Mutex<Vec<Value>>,
        publications: Mutex<Vec<(String, Event)>>,
        phases: Mutex<Vec<String>>,
        rejected_targets: Mutex<Vec<String>>,
        live_halves: AtomicUsize,
        closed_sinks: AtomicUsize,
    }

    impl FixtureTrace {
        pub(super) fn record(&self, phase: &str) {
            self.phases.lock().unwrap().push(phase.to_string());
        }
    }

    struct FixtureLease(Arc<FixtureTrace>);

    impl FixtureLease {
        fn new(trace: &Arc<FixtureTrace>) -> Self {
            trace.live_halves.fetch_add(1, Ordering::SeqCst);
            Self(trace.clone())
        }
    }

    impl Drop for FixtureLease {
        fn drop(&mut self) {
            self.0.live_halves.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[derive(Debug)]
    struct FixtureTransport {
        events: Vec<Event>,
        trace: Arc<FixtureTrace>,
    }

    impl WebSocketTransport for FixtureTransport {
        fn support_ping(&self) -> bool {
            false
        }

        fn connect<'a>(
            &'a self,
            url: &'a url::Url,
            proxy: Option<std::net::SocketAddr>,
        ) -> BoxFuture<'a, Result<(WebSocketSink, WebSocketStream), SdkError>> {
            Box::pin(async move {
                assert!(proxy.is_none(), "fixture must not use a proxy");
                self.trace.targets.lock().unwrap().push(url.to_string());
                let (tx, rx) = mpsc::unbounded();
                let sink = FixtureSink {
                    tx,
                    target: url.to_string(),
                    events: self.events.clone(),
                    lease: FixtureLease::new(&self.trace),
                };
                let stream = futures::stream::unfold(
                    (rx, FixtureLease::new(&self.trace)),
                    async |(mut rx, lease)| rx.next().await.map(|item| (item, (rx, lease))),
                );
                Ok((
                    Box::pin(sink) as WebSocketSink,
                    Box::pin(stream) as WebSocketStream,
                ))
            })
        }
    }

    struct FixtureSink {
        tx: mpsc::UnboundedSender<Result<Message, SdkError>>,
        target: String,
        events: Vec<Event>,
        lease: FixtureLease,
    }

    impl FixtureSink {
        fn reply(&self, value: Value) -> Result<(), SdkError> {
            self.tx
                .unbounded_send(Ok(Message::Text(value.to_string())))
                .map_err(SdkError::transport)
        }
    }

    impl Sink<Message> for FixtureSink {
        type Error = SdkError;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, message: Message) -> Result<(), SdkError> {
            let Message::Text(text) = message else {
                return Ok(());
            };
            let request: Value = serde_json::from_str(&text).map_err(SdkError::transport)?;
            self.lease.0.requests.lock().unwrap().push(request.clone());
            match request[0].as_str() {
                Some("REQ") => {
                    let id = &request[1];
                    let filters: Vec<Filter> = request.as_array().expect("SDK request array")[2..]
                        .iter()
                        .cloned()
                        .map(serde_json::from_value)
                        .collect::<Result<_, _>>()
                        .map_err(SdkError::transport)?;
                    for event in &self.events {
                        if filters
                            .iter()
                            .any(|filter| filter.match_event(event, Default::default()))
                        {
                            self.reply(json!(["EVENT", id, event]))?;
                        }
                    }
                    self.reply(json!(["EOSE", id]))?;
                }
                Some("EVENT") => {
                    let event: Event =
                        serde_json::from_value(request[1].clone()).map_err(SdkError::transport)?;
                    self.lease.0.record(&format!("publish:{}", self.target));
                    self.lease
                        .0
                        .publications
                        .lock()
                        .unwrap()
                        .push((self.target.clone(), event.clone()));
                    let accepted = !self
                        .lease
                        .0
                        .rejected_targets
                        .lock()
                        .unwrap()
                        .contains(&self.target);
                    self.reply(json!([
                        "OK",
                        event.id.to_hex(),
                        accepted,
                        if accepted {
                            ""
                        } else {
                            "blocked: synthetic refusal"
                        }
                    ]))?;
                }
                _ => {}
            }
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), SdkError>> {
            self.lease.0.closed_sinks.fetch_add(1, Ordering::SeqCst);
            self.tx.close_channel();
            Poll::Ready(Ok(()))
        }
    }

    fn bind_sync_fixture(
        cx: &mut gpui::TestAppContext,
        keys: Keys,
        seed_relays: Vec<String>,
        events: Vec<Event>,
    ) -> (tempfile::TempDir, PathBuf, Arc<FixtureTrace>) {
        let directory = tempfile::tempdir().expect("isolated DM fixture directory");
        let db_path = directory.path().join("messages.db");
        let trace = Arc::new(FixtureTrace::default());
        let resources = DmResources {
            keys,
            password: Zeroizing::new(FIXTURE_PASSWORD.to_string()),
            db_path: db_path.clone(),
            transport: Arc::new(FixtureTransport {
                events,
                trace: trace.clone(),
            }),
            trace: trace.clone(),
            fetch_max_events: None,
            remove_self_copy_relays: false,
        };
        cx.update(|cx| {
            cx.set_global(DmFixtureBinding {
                seed_relays,
                resources: Some(resources),
            });
        });
        (directory, db_path, trace)
    }

    fn fixture_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("offline fixture runtime")
    }

    async fn assert_fixture_disconnected(trace: &FixtureTrace) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while trace.live_halves.load(Ordering::SeqCst) != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("SDK must release both fake socket halves after disconnect");
        assert_eq!(
            trace.closed_sinks.load(Ordering::SeqCst),
            trace.targets.lock().unwrap().len(),
            "each connected fake sink must receive close, not just be abandoned"
        );
    }

    fn inbox_event(keys: &Keys, created_at: u64, relays: &[&str]) -> Event {
        let mut builder = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
            .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(created_at));
        for relay in relays {
            builder = builder.tag(Tag::parse(["relay", *relay]).unwrap());
        }
        builder.finalize(keys).unwrap()
    }

    async fn answer_fixture_send(
        cx: &mut gpui::TestAppContext,
        trace: &FixtureTrace,
        send: impl std::future::Future<Output = Result<DmSendReport, String>>,
        answer: &str,
    ) -> (Result<DmSendReport, String>, String) {
        futures::pin_mut!(send);
        let detail = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Poll::Ready(result) = futures::poll!(send.as_mut()) {
                    panic!("send returned before the actual native prompt: {result:?}");
                }
                cx.run_until_parked();
                if let Some((message, detail)) = cx.pending_prompt() {
                    assert!(message.contains("Send encrypted NIP-17 DM"));
                    break detail;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("discovery must reach the native approval prompt");
        assert!(
            trace
                .phases
                .lock()
                .unwrap()
                .iter()
                .any(|phase| phase == "discovery")
        );
        assert!(
            !trace
                .phases
                .lock()
                .unwrap()
                .iter()
                .any(|phase| phase == "identity")
        );
        assert!(trace.publications.lock().unwrap().is_empty());

        cx.simulate_prompt_answer(answer);
        let result = tokio::time::timeout(Duration::from_secs(15), send)
            .await
            .expect("fake ACK workflow must complete within its bound");
        assert_fixture_disconnected(trace).await;
        (result, detail)
    }

    fn assert_phase_order(trace: &FixtureTrace, expected: &[&str]) {
        let phases = trace.phases.lock().unwrap();
        let mut cursor = 0;
        for phase in expected {
            cursor += phases[cursor..]
                .iter()
                .position(|actual| actual == phase)
                .unwrap_or_else(|| {
                    panic!("missing ordered phase {phase:?} after {cursor}: {phases:?}")
                })
                + 1;
        }
    }

    #[gpui::test]
    fn send_m2_missing_resources_refuse_before_discovery_or_native_access(
        cx: &mut gpui::TestAppContext,
    ) {
        // No settings, window, Tokio runtime, keychain or store binding exists.
        let error = futures::executor::block_on(send_dm(
            Keys::generate().public_key().to_hex(),
            "synthetic".into(),
            &mut cx.to_async(),
        ))
        .expect_err("public send must fail before discovery can construct a client");
        assert_eq!(error, "DM fixture resources are not bound.");
        // The private discovery API requires a bound resource reference; there
        // is no default client/resource branch for a caller to fall back to.
        assert_eq!(DmResources::bind(&mut cx.to_async()).err().unwrap(), error);
    }

    #[gpui::test]
    fn send_m2_cancel_stops_after_discovery_and_native_prompt(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "cancelled synthetic DM".into(),
                    &mut async_cx,
                ),
                "Cancel",
            )
            .await;
            assert_eq!(
                result.unwrap_err(),
                "Cancelled: encrypted DM was not signed or sent."
            );
            assert!(detail.contains("Recipient NIP-17 inbox relays"));
            assert!(detail.contains("wss://inbox.example.com"));
        });
        assert_eq!(
            *trace.phases.lock().unwrap(),
            ["discovery", "discovery_events", "approval_requested"]
        );
        assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
        assert!(trace.publications.lock().unwrap().is_empty());
        assert!(!path.exists());
    }

    #[gpui::test]
    fn send_m2_approved_signed_event_uses_distinct_targets_and_real_wraps(
        cx: &mut gpui::TestAppContext,
    ) {
        let assessor = signer();
        let submitter = signer();
        let sender = Keys::new(SdkSecretKey::from_slice(&*assessor.to_zeroizing_bytes()).unwrap());
        let recipient =
            Keys::new(SdkSecretKey::from_slice(&*submitter.to_zeroizing_bytes()).unwrap());
        let assessment = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let content = signed_rubric_event(&assessor, &assessment, &pubkey_hex(&submitter));
        let metadata = inbox_event(
            &recipient,
            1_700_000_000,
            &[
                "wss://inbox1.example.com",
                "wss://127.0.0.1:9",
                "wss://inbox2.example.com",
            ],
        );
        let unrelated = inbox_event(
            &Keys::generate(),
            1_700_000_500,
            &["wss://unrelated.example.com"],
        );
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            sender.clone(),
            vec!["wss://seed.example.com".into()],
            vec![metadata, unrelated],
        );
        trace
            .rejected_targets
            .lock()
            .unwrap()
            .push("wss://inbox2.example.com/".into());
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        let report = fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_signed_event_dm(
                    recipient.public_key().to_hex(),
                    content.clone(),
                    "Synthetic assessment summary".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            assert!(detail.contains("Synthetic assessment summary"));
            assert!(detail.contains("Signed event:"));
            assert!(detail.contains("wss://inbox1.example.com"));
            assert!(detail.contains("wss://inbox2.example.com"));
            assert!(!detail.contains("127.0.0.1"));
            assert!(!detail.contains("unrelated.example.com"));
            result.expect("recipient success survives one rejected inbox")
        });
        assert_eq!(report.relays_accepted, 1);
        assert_eq!(report.relays_failed, 1);
        let publications = trace.publications.lock().unwrap();
        assert_eq!(publications.len(), 3);
        assert!(
            publications[..2]
                .iter()
                .all(|(target, _)| target.starts_with("wss://inbox"))
        );
        assert_eq!(publications[2].0, "wss://seed.example.com/");
        for (_, wrap) in &publications[..2] {
            let message = unwrap_nip17_dm(&recipient, wrap).unwrap().unwrap();
            assert_eq!(message.content, content);
            assert_eq!(message.rumor_id, report.message.rumor_id);
            assert_eq!(message.sender_pubkey_hex, sender.public_key().to_hex());
            assert!(unwrap_nip17_dm(&sender, wrap).is_err());
        }
        let self_copy = unwrap_nip17_dm(&sender, &publications[2].1)
            .unwrap()
            .unwrap();
        assert!(self_copy.outgoing);
        assert_eq!(self_copy.peer_pubkey_hex, recipient.public_key().to_hex());
        assert_eq!(self_copy.content, content);
        assert!(unwrap_nip17_dm(&recipient, &publications[2].1).is_err());
        let stored = DmStore::open(&path, FIXTURE_PASSWORD)
            .unwrap()
            .messages_for_peer(&recipient.public_key().to_hex())
            .unwrap();
        assert_eq!(stored, [report.message]);
        assert_phase_order(
            &trace,
            &[
                "discovery",
                "approval_requested",
                "approved",
                "identity",
                "recipient_wrap",
                "self_wrap",
                "publish:wss://seed.example.com/",
                "stored",
            ],
        );
        assert_eq!(
            trace
                .phases
                .lock()
                .unwrap()
                .iter()
                .filter(|phase| *phase == "identity")
                .count(),
            1
        );
    }

    #[gpui::test]
    fn send_m2_zero_recipient_acks_attempt_self_copy_before_error(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        trace
            .rejected_targets
            .lock()
            .unwrap()
            .push("wss://inbox.example.com/".into());
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, _) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "negative recipient ACK".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            assert_eq!(
                result.unwrap_err(),
                "No relay accepted the encrypted DM (1 failed)."
            );
        });
        let publications = trace.publications.lock().unwrap();
        assert_eq!(publications.len(), 2);
        assert_eq!(publications[0].0, "wss://inbox.example.com/");
        assert_eq!(publications[1].0, "wss://seed.example.com/");
        assert!(!path.exists());
    }

    #[gpui::test]
    fn send_m2_recipient_sdk_error_exits_before_self_copy(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        // A valid public-host URL whose path the SDK's RelayUrl parser refuses.
        // All registration fails, so actual SDK send_event returns Err(no relays),
        // unlike negative ACKs which aggregate to Ok with zero successes.
        let sdk_refused = "wss://inbox.example.com/path/https://other.example.com";
        assert!(is_public_wss_relay(sdk_refused));
        assert!(nostr_sdk::prelude::RelayUrl::parse(sdk_refused).is_err());
        let metadata = inbox_event(&recipient, 1_700_000_000, &[sdk_refused]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "registration refusal".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            assert!(detail.contains(sdk_refused));
            assert!(
                result
                    .unwrap_err()
                    .starts_with("Failed to send NIP-17 gift wrap:")
            );
        });
        assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
        assert!(trace.publications.lock().unwrap().is_empty());
        assert_phase_order(
            &trace,
            &["approved", "identity", "recipient_wrap", "self_wrap"],
        );
        assert!(!path.exists());
    }

    #[gpui::test]
    fn send_m2_self_copy_rejection_preserves_recipient_success(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        trace
            .rejected_targets
            .lock()
            .unwrap()
            .push("wss://seed.example.com/".into());
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, _) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "self-copy negative ACK".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            let report = result.expect("self-copy relay failure must not erase recipient success");
            assert_eq!(report.relays_accepted, 1);
            assert_eq!(report.relays_failed, 0);
        });
        assert_eq!(trace.publications.lock().unwrap().len(), 2);
        assert!(path.exists());
        assert_phase_order(
            &trace,
            &[
                "publish:wss://inbox.example.com/",
                "publish:wss://seed.example.com/",
                "stored",
            ],
        );
    }

    #[gpui::test]
    fn send_m2_self_copy_sdk_error_preserves_recipient_success_and_store(
        cx: &mut gpui::TestAppContext,
    ) {
        let recipient = Keys::generate();
        let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        cx.update(|cx| {
            cx.global_mut::<DmFixtureBinding>()
                .resources
                .as_mut()
                .unwrap()
                .remove_self_copy_relays = true;
        });
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        let report = fixture_runtime().block_on(async {
            let (result, _) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "self-copy SDK-state failure".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            result.expect("self-copy SDK Err must retain recipient success")
        });
        assert_eq!(report.relays_accepted, 1);
        assert_eq!(report.relays_failed, 0);
        assert!(report.message.outgoing);
        let publications = trace.publications.lock().unwrap();
        assert_eq!(
            publications.len(),
            1,
            "no self-copy EVENT can be sent without relays"
        );
        assert_eq!(publications[0].0, "wss://inbox.example.com/");
        let delivered = unwrap_nip17_dm(&recipient, &publications[0].1)
            .unwrap()
            .unwrap();
        assert_eq!(delivered.rumor_id, report.message.rumor_id);
        assert_eq!(delivered.content, "self-copy SDK-state failure");
        let stored = DmStore::open(&path, FIXTURE_PASSWORD)
            .unwrap()
            .messages_for_peer(&recipient.public_key().to_hex())
            .unwrap();
        assert_eq!(stored, [report.message]);
        let error_phase = trace
            .phases
            .lock()
            .unwrap()
            .iter()
            .find(|phase| phase.starts_with("self_copy_sdk_error:"))
            .expect("actual SDK Err must enter the existing warning arm")
            .clone();
        assert!(
            error_phase.contains("relay/s not specified"),
            "{error_phase}"
        );
        assert_phase_order(
            &trace,
            &[
                "approved",
                "identity",
                "publish:wss://inbox.example.com/",
                "self_copy_relays_removed",
                &error_phase,
                "stored",
            ],
        );
        assert_eq!(
            *trace.targets.lock().unwrap(),
            ["wss://seed.example.com/", "wss://inbox.example.com/"]
        );
        assert_eq!(trace.live_halves.load(Ordering::SeqCst), 0);
        assert_eq!(trace.closed_sinks.load(Ordering::SeqCst), 2);
    }

    #[gpui::test]
    fn send_m2_discovery_error_falls_back_to_seeds_before_cancel(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        let metadata = inbox_event(&recipient, 1_700_000_000, &["wss://inbox.example.com"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![metadata],
        );
        cx.update(|cx| {
            cx.global_mut::<DmFixtureBinding>()
                .resources
                .as_mut()
                .unwrap()
                .fetch_max_events = Some(0)
        });
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "discovery error fallback".into(),
                    &mut async_cx,
                ),
                "Cancel",
            )
            .await;
            assert!(result.unwrap_err().starts_with("Cancelled:"));
            assert!(detail.contains("Seed relays (fallback"));
            assert!(detail.contains("wss://seed.example.com"));
            assert!(!detail.contains("wss://inbox.example.com"));
        });
        assert_phase_order(
            &trace,
            &["discovery", "discovery_error", "approval_requested"],
        );
        assert!(!path.exists());
    }

    #[gpui::test]
    fn send_m2_newest_invalid_metadata_does_not_select_older_valid_list(
        cx: &mut gpui::TestAppContext,
    ) {
        let recipient = Keys::generate();
        let older = inbox_event(&recipient, 1_700_000_000, &["wss://older.example.com"]);
        let newest = inbox_event(&recipient, 1_700_000_001, &["ws://127.0.0.1:9"]);
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![older, newest],
        );
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "newest-invalid fallback".into(),
                    &mut async_cx,
                ),
                "Cancel",
            )
            .await;
            assert!(result.unwrap_err().starts_with("Cancelled:"));
            assert!(detail.contains("Seed relays (fallback"));
            assert!(!detail.contains("older.example.com"));
        });
        assert_phase_order(
            &trace,
            &["discovery", "discovery_events", "approval_requested"],
        );
        assert_eq!(*trace.targets.lock().unwrap(), ["wss://seed.example.com/"]);
        assert!(!path.exists());
    }

    #[gpui::test]
    fn send_m2_missing_metadata_falls_back_and_can_deliver(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate();
        let unrelated = inbox_event(
            &Keys::generate(),
            1_700_000_000,
            &["wss://unrelated.example.com"],
        );
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://seed.example.com".into()],
            vec![unrelated],
        );
        cx.add_empty_window();
        let mut async_cx = cx.to_async();
        fixture_runtime().block_on(async {
            let (result, detail) = answer_fixture_send(
                cx,
                &trace,
                send_dm(
                    recipient.public_key().to_hex(),
                    "no metadata fallback".into(),
                    &mut async_cx,
                ),
                "Send DM",
            )
            .await;
            assert_eq!(result.expect("fallback relay accepted").relays_accepted, 1);
            assert!(detail.contains("Seed relays (fallback"));
        });
        assert_phase_order(
            &trace,
            &[
                "discovery_empty",
                "approval_requested",
                "identity",
                "stored",
            ],
        );
        let publications = trace.publications.lock().unwrap();
        assert_eq!(publications.len(), 2);
        assert!(
            publications
                .iter()
                .all(|(target, _)| target == "wss://seed.example.com/")
        );
        assert!(path.exists());
    }

    #[test]
    fn discovery_m2_timestamp_tie_uses_event_id_before_screening() {
        let keys = Keys::generate();
        let first = inbox_event(&keys, 1_700_000_000, &["wss://first.example.com"]);
        let second = inbox_event(&keys, 1_700_000_000, &["ws://127.0.0.1:9"]);
        let expected = if first.id > second.id {
            vec!["wss://first.example.com".to_string()]
        } else {
            Vec::new()
        };
        assert_eq!(
            extract_dm_inbox_relays(&[first.clone(), second.clone()]),
            expected
        );
        assert_eq!(extract_dm_inbox_relays(&[second, first]), expected);
    }

    #[gpui::test]
    fn sync_m1_requires_fixture_before_native_resources(cx: &mut gpui::TestAppContext) {
        // No settings, Tokio runtime, keychain or store is initialized here.
        let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
            .expect_err("missing binding must refuse before native resource access");
        assert_eq!(error, "DM fixture resources are not bound.");
    }

    #[gpui::test]
    fn sync_m1_rejects_forbidden_seeds_before_client_or_store(cx: &mut gpui::TestAppContext) {
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["ws://127.0.0.1:9".into(), "wss://2130706433".into()],
            Vec::new(),
        );
        let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
            .expect_err("DM admission must reject the shared guard's plain-WS exception");
        assert!(error.contains("No usable public wss://"), "{error}");
        assert!(trace.targets.lock().unwrap().is_empty());
        assert!(!path.exists());
        cx.update(|cx| assert!(cx.global::<DmFixtureBinding>().resources.is_some()));
    }

    #[gpui::test]
    fn sync_m1_fetches_decrypts_and_stores_with_scoped_resources(cx: &mut gpui::TestAppContext) {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let bob_pubkey = bob.public_key().to_hex();
        let (wrap, rumor_id, _) = wrap_nip17_dm(&alice, &bob.public_key(), "synthetic sync DM")
            .expect("synthetic gift wrap");
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            bob,
            vec!["ws://127.0.0.1:9".into(), "wss://sync.example.com".into()],
            vec![wrap],
        );
        fixture_runtime().block_on(async {
            let report = sync_dms(&mut cx.to_async())
                .await
                .expect("actual sync workflow");
            assert_eq!(report.fetched_wraps, 1);
            assert_eq!(report.newly_stored, 1);
            assert!(report.failed_relays.is_empty());
            assert_eq!(report.threads.len(), 1);
            assert_eq!(
                report.threads[0].peer_pubkey_hex,
                alice.public_key().to_hex()
            );
            assert_fixture_disconnected(&trace).await;
        });
        assert_eq!(*trace.targets.lock().unwrap(), ["wss://sync.example.com/"]);
        let requests = trace.requests.lock().unwrap();
        let request = requests
            .iter()
            .find(|request| request[0] == "REQ")
            .expect("SDK REQ");
        assert_eq!(request[2]["kinds"], json!([1059]));
        assert_eq!(request[2]["#p"], json!([bob_pubkey]));
        assert_eq!(request[2]["limit"], 100);
        let store = DmStore::open(&path, FIXTURE_PASSWORD).expect("reopen fixture SQLCipher store");
        let messages = store
            .messages_for_peer(&alice.public_key().to_hex())
            .expect("stored messages");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].rumor_id, rumor_id);
        assert_eq!(messages[0].content, "synthetic sync DM");
        assert!(!messages[0].outgoing);
        let error = futures::executor::block_on(sync_dms(&mut cx.to_async()))
            .expect_err("consumed invocation binding must not fall back to native resources");
        assert_eq!(error, "DM fixture resources are not bound.");
    }

    #[gpui::test]
    fn sync_m1_wrong_recipient_is_not_stored(cx: &mut gpui::TestAppContext) {
        let (wrap, _, _) = wrap_nip17_dm(
            &Keys::generate(),
            &Keys::generate().public_key(),
            "not ours",
        )
        .expect("gift wrap for someone else");
        let (_directory, path, trace) = bind_sync_fixture(
            cx,
            Keys::generate(),
            vec!["wss://sync.example.com".into()],
            vec![wrap],
        );
        fixture_runtime().block_on(async {
            let report = sync_dms(&mut cx.to_async())
                .await
                .expect("sync rejects unrelated event");
            assert_eq!(report.newly_stored, 0);
            assert!(report.threads.is_empty());
            assert_fixture_disconnected(&trace).await;
        });
        assert!(
            DmStore::open(&path, FIXTURE_PASSWORD)
                .unwrap()
                .list_threads()
                .unwrap()
                .is_empty()
        );
    }

    #[gpui::test]
    fn sync_m1_fetch_error_disconnects_before_return(cx: &mut gpui::TestAppContext) {
        let bob = Keys::generate();
        let (wrap, _, _) = wrap_nip17_dm(&Keys::generate(), &bob.public_key(), "buffer failure")
            .expect("synthetic gift wrap");
        let (_directory, path, trace) =
            bind_sync_fixture(cx, bob, vec!["wss://sync.example.com".into()], vec![wrap]);
        cx.update(|cx| {
            cx.global_mut::<DmFixtureBinding>()
                .resources
                .as_mut()
                .unwrap()
                .fetch_max_events = Some(0);
        });
        fixture_runtime().block_on(async {
            let error = sync_dms(&mut cx.to_async())
                .await
                .expect_err("SDK buffer refusal");
            assert!(
                error.contains("Failed to fetch NIP-17 gift wraps:"),
                "{error}"
            );
            assert!(error.contains("too many fetched events"), "{error}");
            assert_fixture_disconnected(&trace).await;
        });
        assert!(!path.exists(), "fetch error must precede persistence");
    }

    #[test]
    fn nip17_gift_wrap_round_trips_for_recipient_and_fails_for_third_party() {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let eve = Keys::generate();

        let (wrap, rumor_id, _created_at) =
            wrap_nip17_dm(&alice, &bob.public_key(), "Meet at dawn (NIP-17)")
                .expect("gift wrap succeeds");
        assert_eq!(wrap.kind, Kind::GiftWrap);
        assert_ne!(
            wrap.pubkey,
            alice.public_key(),
            "ephemeral wrap pubkey hides sender"
        );

        let bob_msg = unwrap_nip17_dm(&bob, &wrap)
            .expect("bob unwraps")
            .expect("yields kind:14 DM");
        assert_eq!(bob_msg.rumor_id, rumor_id);
        assert_eq!(bob_msg.content, "Meet at dawn (NIP-17)");
        assert_eq!(bob_msg.sender_pubkey_hex, alice.public_key().to_hex());
        assert_eq!(bob_msg.peer_pubkey_hex, alice.public_key().to_hex());
        assert!(!bob_msg.outgoing);

        assert!(
            unwrap_nip17_dm(&eve, &wrap).is_err(),
            "unrelated third party must not decrypt NIP-44/NIP-59 gift wrap"
        );
    }

    #[test]
    fn dm_store_encrypts_at_rest_with_sqlcipher_and_lists_threads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("messages.db");
        let store = DmStore::open(&db_path, "strong-test-passphrase").expect("opens sqlcipher");
        let peer = Keys::generate().public_key().to_hex();
        let me = Keys::generate().public_key().to_hex();

        let m1 = DmMessage {
            rumor_id: "r1".into(),
            peer_pubkey_hex: peer.clone(),
            sender_pubkey_hex: peer.clone(),
            created_at: 100,
            content: "hello".into(),
            outgoing: false,
        };
        let m2 = DmMessage {
            rumor_id: "r2".into(),
            peer_pubkey_hex: peer.clone(),
            sender_pubkey_hex: me,
            created_at: 200,
            content: "hi back".into(),
            outgoing: true,
        };
        assert!(store.insert(&m1, Some("w1")).expect("insert m1"));
        assert!(!store.insert(&m1, Some("w1")).expect("idempotent m1"));
        assert!(store.insert(&m2, Some("w2")).expect("insert m2"));

        let threads = store.list_threads().expect("threads");
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].message_count, 2);
        assert_eq!(threads[0].last_message, "hi back");

        let msgs = store.messages_for_peer(&peer).expect("messages");
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].content, "hello");
        assert_eq!(msgs[1].content, "hi back");
        drop(store);

        // Opening with the wrong passphrase must fail.
        assert!(DmStore::open(&db_path, "wrong-passphrase").is_err());
    }

    #[test]
    fn parse_recipient_pubkey_rejects_secret_keys() {
        let err =
            parse_recipient_pubkey("nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq")
                .expect_err("nsec must be refused");
        assert!(err.contains("secret key"));
    }

    #[test]
    fn canonical_admission_preserves_public_wss_and_refuses_reserved_forms() {
        for allowed in [
            "wss://relay.example.com",
            "wss://relay.primal.net",
            "wss://RELAY.example.com:443/path",
            "wss://8.8.8.8",
            "wss://[2606:4700:4700::1111]",
        ] {
            assert!(
                is_public_wss_relay(allowed),
                "public WSS rejected: {allowed}"
            );
        }
        // Canonical IP/reserved-name checks deliberately tighten the old
        // hand-parsed admission; translation policy matches the shared guard.
        for denied in [
            "ws://127.0.0.1:9",
            "ws://relay.example.com",
            "ws://relay.primal.net",
            "wss://user:pass@relay.example.com",
            "wss://user:pass@relay.primal.net",
            "wss://127.0.0.1:43301",
            "wss://10.0.0.1",
            "wss://192.168.1.5",
            "wss://169.254.169.254",
            "wss://[fd00::1]",
            "wss://127.1",
            "wss://2130706433",
            "wss://0x7f000001",
            "wss://[::ffff:127.0.0.1]",
            "wss://[64:ff9b::808:808]",
            "wss://[64:ff9b:1::808:808]",
            "wss://192.0.2.1",
            "wss://[2001:db8::1]",
            "wss://relay.local.",
            "wss://relay.internal",
            "wss://localhost.",
            "wss://relay.example.com:bad",
            "wss://[::1",
        ] {
            assert!(
                !is_public_wss_relay(denied),
                "unsafe DM relay admitted: {denied}"
            );
        }
    }

    #[test]
    fn sync_m1_guard_refuses_private_dns_answer() {
        #[derive(Debug)]
        struct PrivateResolver(Arc<AtomicUsize>);

        impl hkask_mcp_server::nostr_transport::HostResolver for PrivateResolver {
            fn resolve<'a>(
                &'a self,
                host: &'a str,
                port: u16,
            ) -> BoxFuture<'a, std::io::Result<Vec<std::net::SocketAddr>>> {
                Box::pin(async move {
                    assert_eq!(host, "sync.example.com");
                    assert_eq!(port, 443);
                    self.0.fetch_add(1, Ordering::SeqCst);
                    Ok(vec!["127.0.0.1:9".parse().unwrap()])
                })
            }
        }

        let resolutions = Arc::new(AtomicUsize::new(0));
        let transport = hkask_mcp_server::nostr_transport::GuardedWebsocketTransport::with_resolver(
            Arc::new(PrivateResolver(resolutions.clone())),
            false,
        );
        let url = url::Url::parse("wss://sync.example.com").unwrap();
        assert!(is_public_wss_relay(url.as_str()));
        let error = fixture_runtime().block_on(async {
            match transport.connect(&url, None).await {
                Ok(_) => panic!("private DNS answer must be refused before dialing"),
                Err(error) => error,
            }
        });
        assert!(
            error.to_string().contains("non-public address 127.0.0.1"),
            "{error}"
        );
        assert_eq!(resolutions.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn extract_dm_inbox_relays_picks_newest_filters_ssrf_dedups_and_caps_at_three() {
        let keys = Keys::generate();
        let older = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
            .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(1_700_000_000))
            .tag(Tag::parse(["relay", "wss://old.example.com"]).expect("tag"))
            .finalize(&keys)
            .expect("sign older");
        let newer = EventBuilder::new(Kind::Custom(DM_INBOX_RELAYS_KIND), "")
            .custom_created_at(nostr_sdk::prelude::Timestamp::from_secs(1_700_000_500))
            .tag(Tag::parse(["relay", "ws://insecure.example.com"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://127.0.0.1:7447"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://10.0.0.5"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://inbox1.example.com/"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://INBOX1.example.com"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://inbox2.example.com"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://inbox3.example.com"]).expect("tag"))
            .tag(Tag::parse(["relay", "wss://inbox4.example.com"]).expect("tag"))
            .finalize(&keys)
            .expect("sign newer");

        let extracted = extract_dm_inbox_relays(&[older, newer]);
        assert_eq!(
            extracted,
            vec![
                "wss://inbox1.example.com".to_string(),
                "wss://inbox2.example.com".to_string(),
                "wss://inbox3.example.com".to_string(),
            ]
        );
    }

    #[test]
    fn filter_public_wss_seed_relays_blocks_loopback_private_and_ws() {
        let filtered = filter_public_wss_seed_relays(&[
            "ws://127.0.0.1:7447".to_string(),
            "wss://169.254.169.254/".to_string(),
            "wss://10.0.0.5".to_string(),
            "wss://relay.example.com/".to_string(),
            "wss://RELAY.example.com".to_string(),
            "".to_string(),
        ]);
        assert_eq!(filtered, vec!["wss://relay.example.com".to_string()]);
    }

    // --- Signed assessment DM path -------------------------------------

    use crate::won::test_fixtures::{
        pubkey_hex, rubric_result, signed_offer_event, signed_rubric_event, signer,
    };

    #[test]
    fn signed_assessment_dm_accepts_assessor_signed_rubric_result_for_submitter() {
        let assessor = signer();
        let submitter = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));
        let recipient_npub = PublicKey::from_hex(&pubkey_hex(&submitter))
            .expect("submitter pubkey")
            .to_bech32()
            .expect("submitter npub");

        let verified = validate_signed_assessment_dm(&recipient_npub, &json)
            .expect("assessor-signed Rubric Result addressed to the submitter verifies");

        assert_eq!(verified.author_pubkey, pubkey_hex(&assessor));
        assert!(matches!(
            verified.event,
            hkask_won::WonEvent::RubricResult(decoded) if decoded == result
        ));
    }

    #[test]
    fn signed_assessment_dm_rejects_wrong_signer() {
        let assessor = signer();
        let attacker = signer();
        let submitter = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        // The event names `assessor` but is signed by a different key.
        let json = signed_rubric_event(&attacker, &result, &pubkey_hex(&submitter));

        let err = validate_signed_assessment_dm(&pubkey_hex(&submitter), &json)
            .expect_err("a Rubric Result signed by anyone other than its assessor is refused");

        assert!(err.contains("signer is not its assessor"), "{err}");
    }

    #[test]
    fn signed_assessment_dm_rejects_wrong_recipient() {
        let assessor = signer();
        let submitter = signer();
        let other = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));

        let err = validate_signed_assessment_dm(&pubkey_hex(&other), &json)
            .expect_err("a Rubric Result addressed to a different recipient is refused");

        assert!(
            err.contains("DM recipient is not the Rubric Result's submitter"),
            "{err}"
        );
    }

    #[test]
    fn signed_assessment_dm_rejects_non_rubric_result_won_event() {
        let signer = signer();
        let json = signed_offer_event(&signer);

        let err = validate_signed_assessment_dm(&pubkey_hex(&signer), &json)
            .expect_err("a non-Rubric-Result WoN event is refused");

        assert!(err.contains("not a Rubric Result"), "{err}");
    }

    #[gpui::test]
    async fn send_signed_event_dm_rejects_wrong_recipient_before_approval(
        cx: &mut gpui::TestAppContext,
    ) {
        let assessor = signer();
        let submitter = signer();
        let other = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));
        let mut async_cx = cx.to_async();

        let err = send_signed_event_dm(
            pubkey_hex(&other),
            json,
            "summary".to_string(),
            &mut async_cx,
        )
        .await
        .expect_err("wrong recipient must fail before any approval prompt");

        assert!(
            err.contains("DM recipient is not the Rubric Result's submitter"),
            "{err}"
        );
    }

    #[gpui::test]
    async fn deliver_assessment_dm_rejects_non_rubric_result_before_approval(
        cx: &mut gpui::TestAppContext,
    ) {
        let signer = signer();
        let json = signed_offer_event(&signer);
        let mut async_cx = cx.to_async();

        let err = crate::won::deliver_assessment_dm(
            json,
            pubkey_hex(&signer),
            "summary".to_string(),
            &mut async_cx,
        )
        .await
        .expect_err("non-Rubric-Result WoN event must fail before any approval prompt");

        assert!(err.contains("not a Rubric Result"), "{err}");
    }

    #[gpui::test]
    async fn assessment_dm_approval_requires_an_open_window(cx: &mut gpui::TestAppContext) {
        let recipient = Keys::generate().public_key();
        let mut async_cx = cx.to_async();

        let err = request_dm_approval(&mut async_cx, &recipient, "label", &[], "detail")
            .await
            .expect_err("no open window must refuse the send");

        assert!(
            err.contains("requires an open editor window for approval"),
            "{err}"
        );
    }

    #[test]
    fn dm_store_rejects_nul_passphrase_before_creating_database() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("dm.db");
        let synthetic_passphrase = "bad\0passphrase";

        let error = match DmStore::open(&path, synthetic_passphrase) {
            Ok(_) => panic!("NUL passphrase must be refused"),
            Err(error) => error,
        };

        assert!(error.contains("NUL"), "the refusal names the NUL problem");
        assert!(
            !error.contains(synthetic_passphrase),
            "the refusal must not echo the passphrase"
        );
        assert!(!path.exists(), "refusal must not create the database file");
    }
}

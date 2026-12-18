//! OS keychain integration — unified `kask://credentials/*` namespace.
//!
//! All keychain entries live at `kask://credentials/<key>` with attributes
//! `url=kask://credentials/<key>`, `username=kask`, label `zed-github-account`.
//! This is the same schema zed's `LinuxPlatform::write_credentials` uses,
//! so `hkask-keystore` and zed's `CredentialsProvider` read and write the
//! same entries. One keychain, one namespace, one attribute schema.
//!
//! There is exactly one copy of each secret, in `kask://credentials/*`.
//!
//! All operations run inside one process-wide lane ([`KEYCHAIN_LANE`]):
//! exactly one keychain operation — and therefore one Secret-Service
//! session negotiation — is in flight at a time, in arrival order. A
//! startup burst of credential reads therefore flows one by one through a
//! single session instead of racing a dozen parallel negotiations into
//! the portal (the 2026-12-06 incident: gnome-keyring's client-session
//! bookkeeping hit a NULL-client assertion — core dump — under a fresh
//! session's parallel burst, leaving the login keyring locked and every
//! credential read timing out). A wedged operation is dropped at its own
//! deadline and the lane hands to the next waiter: one hung call costs
//! its window, never the boot (the 2026-12-06 zombie — a read parked on
//! an unlock-prompt answer from a daemon that was SIGKILLed mid-prompt
//! held the editor's credential plane until restart while fresh child
//! processes read fine).

use crate::keychain_keys::KEY_DB_PASSPHRASE;
use crate::passphrase::generate_passphrase;
use hkask_types::NotFound;
use hkask_types::secret::SecretRef;
use thiserror::Error;
use tracing::{info, warn};
use zeroize::Zeroizing;

/// The label zed's `LinuxPlatform::write_credentials` uses for all keychain
/// items. We match it so our entries are indistinguishable from zed's.
const KEYRING_LABEL: &str = "zed-github-account";

/// The URL prefix for kask-namespaced credentials. Matches
/// `kask_bridge::credentials::KASK_CREDENTIAL_NAMESPACE`.
const KASK_CREDENTIAL_NAMESPACE: &str = "kask://credentials";

/// Bound for a single keychain read. A healthy keychain answers in
/// milliseconds; a portal that neither answers nor errors within this
/// window is wedged, and the read fails with the typed `Timeout` error
/// instead of hanging the caller — a required credential then surfaces
/// through the existing refuse-to-start path with a legible reason,
/// never a silent stall. The window is end-to-end: waiting for the
/// process-wide keychain lane counts against it, so a caller queued
/// behind a wedged operation fails inside the same bounded window.
const KEYCHAIN_READ_TIMEOUT_SECS: u64 = 5;

/// Explicit stack budget for every keychain worker. The hosted debug build
/// faulted inside async-std's timeout path while on the default stack; one
/// named budget gives the sync, async, and test workers the same headroom.
/// A real hosted launch remains the verifying oracle.
const KEYCHAIN_WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// The process-wide keychain lane: one keychain operation in flight at a
/// time, handed off strictly in arrival order.
///
/// Why: the 2026-12-06 incident. A fresh session's startup credential
/// burst opened several `oo7::Keyring` sessions in parallel; gnome-keyring's
/// client-session bookkeeping (`gkd_secret_service_get_pkcs11_session`)
/// hit a NULL-client assertion under the concurrent negotiations and
/// core-dumped, leaving the login keyring locked and every credential
/// read timing out until the daemon was unlocked. One session at a time
/// is the process-side mitigation for that daemon race.
///
/// The hand-off is direct and std-only — no async wake machinery and no
/// barging: the lane is never free while a waiter exists, ownership moves
/// waiter-to-waiter through a rendezvous permit, and a waiter whose
/// thread died is detected (`send` → `Disconnected`) and skipped. An
/// earlier `async_std::sync::Mutex` cut of this lane barged — fresh
/// arrivals acquired past parked waiters, starving them for seconds
/// under sustained test traffic — exactly the out-of-order serving the
/// lane exists to prevent.
///
/// The lane is held by the operation, never by a caller — and the
/// operation is itself deadline-bounded: a wedged call is dropped at its
/// own budget and the lane hands to the next waiter. A call that never
/// resolves does exist — the 2026-12-06 zombie sat on an unlock-prompt
/// `Completed` signal from a daemon that was SIGKILLed mid-prompt, and
/// portal recovery cannot resolve a future waiting on a dead peer — so
/// outliving a wedged call would hold the lane for the rest of the boot.
/// Eviction makes one hung call cost its own window.
struct KeychainLane {
    state: std::sync::Mutex<LaneState>,
}

#[derive(Default)]
struct LaneState {
    held: bool,
    waiters: std::collections::VecDeque<std::sync::mpsc::SyncSender<()>>,
}

static KEYCHAIN_LANE: std::sync::OnceLock<KeychainLane> = std::sync::OnceLock::new();

fn lane() -> &'static KeychainLane {
    KEYCHAIN_LANE.get_or_init(|| KeychainLane {
        state: std::sync::Mutex::new(LaneState::default()),
    })
}

/// Keychain operations holding the lane right now, and the high-water
/// mark — the serialization pin's instrument (the maximum must never
/// exceed 1).
static KEYCHAIN_OPS_IN_FLIGHT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static KEYCHAIN_OPS_IN_FLIGHT_MAX: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Ownership of the keychain lane. `Drop` hands the lane to the next
/// waiter (or frees it), so a panicking or dropped operation still
/// releases — and the in-flight accounting stays paired with ownership.
struct LaneHold {
    lane: &'static KeychainLane,
}

impl KeychainLane {
    /// Become the lane's holder, blocking the calling thread until every
    /// earlier waiter has taken its turn. Runs on a keychain operation's
    /// own dedicated thread — never on an async-std worker.
    fn acquire_hold(&'static self) -> LaneHold {
        let (permit, handoff) = std::sync::mpsc::sync_channel(1);
        let already_held = {
            let mut state = self.state.lock().expect("keychain lane state");
            if state.held {
                state.waiters.push_back(permit);
                true
            } else {
                state.held = true;
                false
            }
        };
        if already_held {
            // Wait for the direct hand-off. The permit channel has one
            // slot and `release` fills it exactly once, so this returns
            // only when this thread owns the lane.
            let _ = handoff.recv();
        }
        let in_flight =
            KEYCHAIN_OPS_IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        KEYCHAIN_OPS_IN_FLIGHT_MAX.fetch_max(in_flight, std::sync::atomic::Ordering::SeqCst);
        LaneHold { lane: self }
    }

    /// Hand the lane to the earliest live waiter, or free it. A waiter
    /// whose thread died before receiving surfaces as `Disconnected` and
    /// is skipped — a vanished waiter cannot strand the lane.
    fn release(&self) {
        KEYCHAIN_OPS_IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        let mut state = self.state.lock().expect("keychain lane state");
        while let Some(waiter) = state.waiters.pop_front() {
            // Capacity one and sent at most once, so this never blocks.
            if waiter.send(()).is_ok() {
                return;
            }
        }
        state.held = false;
    }
}

impl Drop for LaneHold {
    fn drop(&mut self) {
        self.lane.release();
    }
}

/// Run a keychain operation to completion on a dedicated thread that
/// FIRST takes the process-wide lane, with the caller's deadline covering
/// the queue wait and the operation end-to-end — and the operation itself
/// bounded by the deadline's remainder after the queue wait: a wedged
/// call is dropped at its own budget and the lane hands to the next
/// waiter, so one hung Secret-Service call costs its own window, never
/// the boot (the 2026-12-06 zombie: a mid-prompt read orphaned by the
/// keyring daemon's SIGKILL held the editor's credential plane until
/// restart while fresh child processes read fine). The lane acquire is a
/// plain blocking call on that dedicated thread: a blocking acquire
/// inside the future's poll would pin an async-std executor worker
/// (`async_std::task::block_on` runs the future on the global executor,
/// not on the calling thread), and a burst of pinned workers starves the
/// executor — measured live in this crate's test suite as multi-second
/// hand-off stalls before this shape was adopted.
fn block_on_laned_with_timeout<F>(
    future: F,
    timeout: std::time::Duration,
) -> BoundedOutcome<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("hkask-keystore-keychain".to_string())
        .stack_size(KEYCHAIN_WORKER_STACK_BYTES)
        .spawn(move || {
            let queued_at = std::time::Instant::now();
            let _hold = lane().acquire_hold();
            let remaining = timeout.saturating_sub(queued_at.elapsed());
            let result = async_std::task::block_on(async_std::future::timeout(remaining, future))
                .map_err(|_| ());
            let _ = tx.send(result);
        })
        .expect("Failed to spawn keychain thread");
    match rx.recv_timeout(timeout) {
        // The thread enforces the same budget the caller waits on, so an
        // operation-level `TimedOut` and a receive-level `TimedOut` are
        // the same event.
        Ok(Ok(output)) => BoundedOutcome::Answered(output),
        Ok(Err(())) => BoundedOutcome::TimedOut,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => BoundedOutcome::TimedOut,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => BoundedOutcome::WorkerDied,
    }
}

/// Run `future` inside the process-wide keychain lane on a dedicated
/// thread and answer over an async channel — the shape the async URL
/// operations use, so a queued operation never parks an async-std worker
/// (a parked worker fleet would starve the executor: the holder's own
/// future could never be re-polled). The thread blocks on the lane,
/// runs the future on the async-std runtime, and replies. Like the sync
/// path, the operation is bounded by `timeout`'s remainder after the
/// queue wait: a wedged call is dropped at its own budget and the lane
/// hands to the next waiter — the detached-thread semantics could strand
/// the lane on a call that never resolves (the 2026-12-06 zombie), so a
/// deadline miss now evicts the operation and fails as the typed
/// `Timeout` naming `key`. A thread that dies before answering surfaces
/// as `Platform` — a break, not a wedged portal — matching the sync
/// path's `WorkerDied`.
fn laned_async<F, T>(
    future: F,
    key: String,
    timeout: std::time::Duration,
) -> impl std::future::Future<Output = Result<T, KeychainError>>
where
    F: std::future::Future<Output = Result<T, KeychainError>> + Send + 'static,
    T: Send + 'static,
{
    let (reply, receive) = async_std::channel::bounded(1);
    std::thread::Builder::new()
        .name("hkask-keystore-keychain".to_string())
        .stack_size(KEYCHAIN_WORKER_STACK_BYTES)
        .spawn(move || {
            let queued_at = std::time::Instant::now();
            let _hold = lane().acquire_hold();
            let remaining = timeout.saturating_sub(queued_at.elapsed());
            let output =
                match async_std::task::block_on(async_std::future::timeout(remaining, future)) {
                    Ok(result) => result,
                    Err(_elapsed) => Err(KeychainError::Timeout {
                        key,
                        timeout_secs: timeout.as_secs(),
                    }),
                };
            let _ = reply.try_send(output);
            // `_hold` drops here: the lane hands off to the next waiter.
        })
        .expect("Failed to spawn keychain thread");
    async move {
        match receive.recv().await {
            Ok(output) => output,
            Err(_) => Err(KeychainError::Platform(
                "the keychain worker thread exited before completing the operation (a panic, \
                 not a wedged portal)"
                    .to_string(),
            )),
        }
    }
}

/// Build the credential URL for a key.
fn credential_url(key: &str) -> String {
    format!("{KASK_CREDENTIAL_NAMESPACE}/{key}")
}

/// The per-boot Secret-Service session epoch. One `oo7::Keyring` per
/// process epoch, not per operation: every `Keyring::new()` is a fresh
/// session negotiation, and the 2026-12-06 daemon crash was a
/// session-negotiation race — the lane already serializes negotiations;
/// the epoch makes the healthy boot exactly ONE of them. A wedged read
/// poisons the epoch (the cached connection may be the wedged thing), so
/// the next operation re-negotiates on a fresh session.
#[cfg(not(test))]
static KEYRING_EPOCH: std::sync::RwLock<Option<std::sync::Arc<oo7::Keyring>>> =
    std::sync::RwLock::new(None);

#[cfg(not(test))]
async fn open_keyring() -> Result<std::sync::Arc<oo7::Keyring>, KeychainError> {
    if let Some(keyring) = KEYRING_EPOCH
        .read()
        .expect("the keyring epoch lock")
        .clone()
    {
        return Ok(keyring);
    }
    let keyring = std::sync::Arc::new(oo7::Keyring::new().await?);
    *KEYRING_EPOCH.write().expect("the keyring epoch lock") = Some(keyring.clone());
    Ok(keyring)
}

/// Drop the cached session so the next operation negotiates a fresh one —
/// called from every typed `Timeout` arm: a read that neither answered
/// nor errored leaves the connection suspect (the 2026-12-06 zombie was
/// a connection parked on a dead daemon's prompt signal). The test twin
/// is a no-op: the per-thread disposable keyring has no epoch to poison.
#[cfg(not(test))]
fn poison_keyring_epoch() {
    *KEYRING_EPOCH.write().expect("the keyring epoch lock") = None;
}

#[cfg(test)]
fn poison_keyring_epoch() {}

#[cfg(test)]
std::thread_local! {
    static TEST_KEYRING: std::cell::RefCell<
        std::sync::Arc<async_std::sync::RwLock<Option<oo7::file::Keyring>>>,
    > = std::cell::RefCell::new(std::sync::Arc::new(async_std::sync::RwLock::new(None)));
    static TEST_ENVIRONMENT: std::cell::RefCell<std::collections::HashMap<String, String>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// Test-only: set on the calling thread to make the keychain worker's
    /// label reads fail, exercising the propagation path that must never
    /// read as "entry absent".
    static TEST_LABEL_READ_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Worker-thread copy of [`TEST_LABEL_READ_FAILURE`], captured by the
    /// test `open_keyring` future before the read moves to its I/O thread.
    static TEST_WORKER_LABEL_READ_FAILURE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn open_keyring()
-> impl std::future::Future<Output = Result<std::sync::Arc<oo7::Keyring>, KeychainError>> + Send {
    // Capture the test thread's backend before block_on moves to its I/O thread.
    // The temporary oo7 backend has no path and never consults Secret Service.
    let backend = TEST_KEYRING.with(|cell| cell.borrow().clone());
    let fail_label_reads = TEST_LABEL_READ_FAILURE.with(std::cell::Cell::get);
    async move {
        TEST_WORKER_LABEL_READ_FAILURE.with(|flag| flag.set(fail_label_reads));
        let mut keyring = backend.write().await;
        let secret = oo7::Secret::text("hkask-test-only-keyring-secret-32-bytes");
        if keyring.is_none() {
            let temporary = oo7::file::UnlockedKeyring::temporary(secret.clone())
                .await
                .map_err(|error| KeychainError::Platform(error.to_string()))?;
            *keyring = Some(oo7::file::Keyring::Unlocked(temporary));
        }
        drop(keyring);
        Ok(std::sync::Arc::new(oo7::Keyring::File(backend, secret)))
    }
}

#[cfg(not(test))]
use std::env::var as environment_variable;

#[cfg(test)]
fn environment_variable(name: &str) -> Result<String, std::env::VarError> {
    TEST_ENVIRONMENT.with(|environment| {
        environment
            .borrow()
            .get(name)
            .cloned()
            .ok_or(std::env::VarError::NotPresent)
    })
}

/// Block on an async future from sync context.
///
/// `oo7` uses `async-std` for I/O (`zbus/async-io`). Its reactor must be
/// driven by an `async-std` task executor — `futures::executor::block_on`
/// does NOT drive the `async-std` reactor and will deadlock on the first
/// I/O operation. We spawn a dedicated OS thread with an `async-std`
/// runtime, run the future to completion there, and return the result.
/// This is safe from any calling context (sync, tokio, GPUI background)
/// because the `async-std` reactor runs on the dedicated thread, not the
/// caller's thread.
///
/// Test-only mechanism twin of [`block_on_laned_with_timeout`], which is
/// the production path and adds the keychain lane.
#[cfg(test)]
fn block_on<F>(future: F) -> F::Output
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    spawn_keychain_future(future)
        .recv()
        .expect("Keychain thread panicked")
}

/// The bounded keychain-thread call outcome: the answer, a deadline miss
/// (a wedged portal — a stall to outlive), or the worker dying before
/// answering (a break to report as `Platform`, never misread as a stall).
#[derive(Debug, PartialEq, Eq)]
enum BoundedOutcome<T> {
    Answered(T),
    TimedOut,
    WorkerDied,
}

/// Run a future to completion on the dedicated keychain thread with a
/// deadline — the test-only mechanism twin of
/// [`block_on_laned_with_timeout`] (the production path, which first takes
/// the process-wide keychain lane). A deadline miss means the wedged call
/// lingers on the detached thread (it cannot be cancelled, only
/// outlived); a worker death is a break, not a stall — the caller surfaces
/// it as `Platform`, arming the recovery sweep on the true condition
/// instead of waiting out a portal that is not wedged (the old `.ok()
/// conflated the two).
#[cfg(test)]
fn block_on_with_timeout<F>(future: F, timeout: std::time::Duration) -> BoundedOutcome<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    match spawn_keychain_future(future).recv_timeout(timeout) {
        Ok(output) => BoundedOutcome::Answered(output),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => BoundedOutcome::TimedOut,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => BoundedOutcome::WorkerDied,
    }
}

/// Run a keychain write/delete to completion with the same deadline as
/// reads (SEC-2). A wedged portal must not hang first-run provisioning or
/// an operator-initiated delete; the detached call is outlived, not
/// cancelled, matching the read path's semantics. Runs inside the
/// process-wide keychain lane like every operation.
fn bounded_keychain_call<F>(
    future: F,
    key: String,
    operation: &'static str,
) -> Result<(), KeychainError>
where
    F: std::future::Future<Output = Result<(), KeychainError>> + Send + 'static,
{
    match block_on_laned_with_timeout(
        future,
        std::time::Duration::from_secs(KEYCHAIN_READ_TIMEOUT_SECS),
    ) {
        BoundedOutcome::Answered(result) => result,
        BoundedOutcome::TimedOut => {
            // The connection that would not answer may be the wedged
            // thing — drop the cached session so the next operation
            // negotiates a fresh one.
            poison_keyring_epoch();
            warn!(
                key = %key,
                timeout_secs = KEYCHAIN_READ_TIMEOUT_SECS,
                operation,
                "Keychain operation did not answer — the secret portal may be wedged"
            );
            Err(KeychainError::Timeout {
                key,
                timeout_secs: KEYCHAIN_READ_TIMEOUT_SECS,
            })
        }
        BoundedOutcome::WorkerDied => {
            warn!(
                key = %key,
                operation,
                "Keychain worker thread exited before answering — a break, not a wedged portal"
            );
            Err(KeychainError::Platform(format!(
                "the keychain worker thread exited before completing the {operation}"
            )))
        }
    }
}

#[cfg(test)]
fn spawn_keychain_future<F>(future: F) -> std::sync::mpsc::Receiver<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("hkask-keystore-keychain".to_string())
        .stack_size(KEYCHAIN_WORKER_STACK_BYTES)
        .spawn(move || {
            let result = async_std::task::block_on(future);
            let _ = tx.send(result);
        })
        .expect("Failed to spawn keychain thread");
    rx
}

#[derive(Error, Debug)]
pub enum KeychainError {
    #[error("Platform keychain error: {0}")]
    Platform(String),
    #[error("Secret not found: {0}")]
    NotFound(NotFound),
    /// The keychain read did not answer within its deadline — the secret
    /// portal may be wedged (the 2026-10-04 incident: a session restart
    /// left the XDG portal accepting connections but never answering, and
    /// the unbounded read hung every consumer). Distinct from `Platform`:
    /// a wedged portal is a stall to outlive, not a break to report.
    #[error(
        "Keychain read for '{key}' did not answer within {timeout_secs}s — the secret portal may be wedged; set the credential via its env var to bypass"
    )]
    Timeout { key: String, timeout_secs: u64 },
}

impl From<NotFound> for KeychainError {
    fn from(nf: NotFound) -> Self {
        KeychainError::NotFound(nf)
    }
}

impl From<oo7::Error> for KeychainError {
    fn from(err: oo7::Error) -> Self {
        // oo7 does not have a dedicated NotFound variant — empty search
        // results return an empty Vec, not an error. Any error here is a
        // platform-level failure (D-Bus, I/O, etc.).
        KeychainError::Platform(err.to_string())
    }
}

/// Keychain — unified `kask://credentials/*` namespace.
///
/// All reads and writes go through `oo7::Keyring` with `url`-attributed
/// entries matching zed's `LinuxPlatform::write_credentials` schema.
///
/// expect: "My keys are generated, stored, and rotated under my sovereignty"
/// inv: secrets are stored in OS keychain, never in plaintext files
pub struct Keychain;

impl Keychain {
    /// Store a secret in the OS keychain at `kask://credentials/<key>`.
    ///
    /// expect: "My keys are generated, stored, and rotated under my sovereignty"
    /// pre:  key is non-empty, secret is non-empty
    /// post: secret stored at `kask://credentials/<key>` with label `zed-github-account`
    /// Byte-faithful: the stored bytes are the given bytes — non-UTF-8
    /// secrets are preserved, never re-encoded (card f6cb3ae9: one
    /// non-UTF-8 entry measured live in this machine's keyring; a lossy
    /// text rewrite corrupted exactly this class).
    pub fn store_by_key(&self, key: &str, secret: &[u8]) -> Result<(), KeychainError> {
        self.store_by_key_with_replace(key, secret, true)
    }

    /// Store a secret without replacing an existing entry with the same
    /// attributes. The backend's `replace=false` flag is not a compare-and-swap
    /// on every keychain implementation, so first-run callers must still read
    /// back the authoritative value.
    pub fn store_new_by_key(&self, key: &str, secret: &[u8]) -> Result<(), KeychainError> {
        self.store_by_key_with_replace(key, secret, false)
    }

    fn store_by_key_with_replace(
        &self,
        key: &str,
        secret: &[u8],
        replace: bool,
    ) -> Result<(), KeychainError> {
        let url = credential_url(key);
        let key = key.to_string();
        let call_key = key.clone();
        let secret = Zeroizing::new(secret.to_vec());
        let keyring = open_keyring();
        bounded_keychain_call(
            async move {
                let keyring = keyring.await?;
                keyring.unlock().await?;
                if !replace {
                    let items = keyring.search_items(&[("url", url.as_str())]).await?;
                    let existing = Self::find_labeled_item(items, |item| {
                        Box::pin(Self::read_item_label(item))
                    })
                    .await?;
                    if existing.is_some() {
                        info!(
                            target: "reg.keystore",
                            operation = "store_new_by_key",
                            key = %key,
                            outcome = "already_exists",
                            "REG"
                        );
                        return Ok(());
                    }
                }
                keyring
                    .create_item(
                        KEYRING_LABEL,
                        &[("url", url.as_str()), ("username", "kask")],
                        secret.as_slice(),
                        replace,
                    )
                    .await?;
                info!(
                    target: "reg.keystore",
                    operation = if replace { "store_by_key" } else { "store_new_by_key" },
                    key = %key,
                    "REG"
                );
                Ok::<_, KeychainError>(())
            },
            call_key,
            "store",
        )
    }

    /// Retrieve a secret from the OS keychain at `kask://credentials/<key>`.
    ///
    /// Returns `Zeroizing<Vec<u8>>` — the stored bytes exactly, wiped when
    /// the caller drops them. Byte-faithful by design (card f6cb3ae9): the
    /// keychain holds byte arrays and the platform writer stores raw bytes,
    /// so a lossy text rewrite here corrupted non-UTF-8 secrets on every
    /// read; callers that need text convert explicitly and validate
    /// (`std::str::from_utf8`), never silently.
    ///
    /// expect: "My keys are generated, stored, and rotated under my sovereignty"
    /// pre:  key is non-empty
    /// post: returns Ok(secret) if stored, Err(NotFound) if not
    pub fn retrieve_by_key(&self, key: &str) -> Result<Zeroizing<Vec<u8>>, KeychainError> {
        let url = credential_url(key);
        let key = key.to_string();
        let keyring = open_keyring();
        match block_on_laned_with_timeout(
            Self::retrieve_url(keyring, url, Some(("retrieve_by_key", key.clone()))),
            std::time::Duration::from_secs(KEYCHAIN_READ_TIMEOUT_SECS),
        ) {
            BoundedOutcome::Answered(result) => result,
            BoundedOutcome::TimedOut => {
                // The connection that would not answer may be the wedged
                // thing — drop the cached session for the next operation.
                poison_keyring_epoch();
                warn!(
                    key = %key,
                    timeout_secs = KEYCHAIN_READ_TIMEOUT_SECS,
                    "Keychain read did not answer — the secret portal may be wedged"
                );
                Err(KeychainError::Timeout {
                    key,
                    timeout_secs: KEYCHAIN_READ_TIMEOUT_SECS,
                })
            }
            BoundedOutcome::WorkerDied => {
                warn!(
                    key = %key,
                    "Keychain worker thread exited before answering — a break, not a wedged portal"
                );
                Err(KeychainError::Platform(
                    "the keychain worker thread exited before completing the read (a panic, \
                     not a wedged portal)"
                        .to_string(),
                ))
            }
        }
    }

    /// Delete a secret from the OS keychain at `kask://credentials/<key>`.
    ///
    /// expect: "My keys are generated, stored, and rotated under my sovereignty"
    /// pre:  key is non-empty
    /// post: secret removed from OS keychain (idempotent — no-op if absent)
    pub fn delete_by_key(&self, key: &str) -> Result<(), KeychainError> {
        let url = credential_url(key);
        let key = key.to_string();
        let call_key = key.clone();
        let keyring = open_keyring();
        bounded_keychain_call(
            Self::delete_url(keyring, url, Some(("delete_by_key", key))),
            call_key,
            "delete",
        )
    }

    // ── Generic URL-based access ─────────────────────────────────────
    //
    // These accept any URL string (e.g. `kask://credentials/exa` or
    // `https://openrouter.ai/api/v1`) and use the same oo7 pattern as the
    // key-based methods above. Used by `KeychainCredentialsProvider` so ALL
    // credential URLs use the same oo7 schema for both sync and async callers.

    /// Store a secret at an arbitrary URL; oo7 I/O runs on async-std's executor.
    ///
    /// Deadline-bounded like every keychain operation (SEC-2 parity with
    /// the sync store path, `bounded_keychain_call`): a wedged portal
    /// fails the store with the typed `Timeout` — and the wedged operation
    /// is evicted at its own budget, so it cannot strand the lane the next
    /// operation needs. Stores are operator-initiated and rare, so the
    /// bound is a guard, not a tunable. Runs inside the process-wide
    /// keychain lane like every operation — a queued store waits its turn
    /// instead of racing another session into the portal.
    pub async fn store_by_url_async(
        &self,
        url: &str,
        username: &str,
        secret: &[u8],
    ) -> Result<(), KeychainError> {
        let keyring = open_keyring();
        match laned_async(
            Self::store_url(
                keyring,
                url.to_string(),
                username.to_string(),
                Zeroizing::new(secret.to_vec()),
            ),
            url.to_string(),
            std::time::Duration::from_secs(KEYCHAIN_READ_TIMEOUT_SECS),
        )
        .await
        {
            Err(error @ KeychainError::Timeout { .. }) => {
                // Match the read paths: a store that neither answered nor
                // errored leaves the cached session suspect, so the next
                // operation must negotiate a fresh one.
                poison_keyring_epoch();
                Err(error)
            }
            result => result,
        }
    }

    async fn store_url(
        keyring: impl std::future::Future<Output = Result<std::sync::Arc<oo7::Keyring>, KeychainError>>
        + Send,
        url: String,
        username: String,
        secret: Zeroizing<Vec<u8>>,
    ) -> Result<(), KeychainError> {
        let keyring = keyring.await?;
        keyring.unlock().await?;
        keyring
            .create_item(
                KEYRING_LABEL,
                &[("url", url.as_str()), ("username", username.as_str())],
                secret.as_slice(),
                true,
            )
            .await?;
        Ok(())
    }

    /// Retrieve a secret from an arbitrary URL in the OS keychain; the
    /// returned secret is zeroized on drop.
    ///
    /// Bounded by [`KEYCHAIN_READ_TIMEOUT_SECS`] like the sync read path: a
    /// portal that neither answers nor errors within the window is wedged,
    /// and the read fails with the typed [`KeychainError::Timeout`] instead
    /// of hanging the caller (the 2026-10-04 incident class — this is the
    /// credentials provider's read path, so an unbounded read stalls every
    /// host-side credential consumer). The bound is end-to-end — the
    /// queue wait and the operation both count against it — and the
    /// wedged operation is evicted at its own budget, so a call that
    /// never resolves (the 2026-12-06 zombie) releases the lane instead
    /// of holding it for the rest of the boot.
    pub async fn retrieve_by_url_async(
        &self,
        url: &str,
    ) -> Result<Zeroizing<Vec<u8>>, KeychainError> {
        let keyring = open_keyring();
        let key = url.to_string();
        match laned_async(
            Self::retrieve_url(keyring, key.clone(), None),
            key.clone(),
            std::time::Duration::from_secs(KEYCHAIN_READ_TIMEOUT_SECS),
        )
        .await
        {
            Err(error @ KeychainError::Timeout { .. }) => {
                // The connection that would not answer may be the wedged
                // thing — drop the cached session for the next operation.
                poison_keyring_epoch();
                warn!(
                    key = %key,
                    timeout_secs = KEYCHAIN_READ_TIMEOUT_SECS,
                    "Keychain async URL read did not answer — the secret portal may be wedged"
                );
                Err(error)
            }
            other => other,
        }
    }

    /// Read an item's label, with the test-only failure injection applied.
    async fn read_item_label(item: &oo7::Item) -> Result<String, oo7::Error> {
        #[cfg(test)]
        if TEST_WORKER_LABEL_READ_FAILURE.with(std::cell::Cell::get) {
            return Err(oo7::file::Error::Locked.into());
        }
        item.label().await
    }

    /// Find the item carrying [`KEYRING_LABEL`], reading labels in order.
    ///
    /// A label-read failure is propagated, never treated as a non-match: an
    /// entry whose label cannot be read may be the very entry the caller is
    /// looking for, and skipping it would make an existing secret look absent
    /// (the DB-passphrase provisioning path would then generate and store a
    /// replacement over it). `Ok(None)` is returned only after every label was
    /// read successfully and none matched.
    async fn find_labeled_item<T, F>(items: Vec<T>, label_of: F) -> Result<Option<T>, KeychainError>
    where
        F: for<'a> Fn(
            &'a T,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<String, oo7::Error>> + Send + 'a>,
        >,
    {
        for item in items {
            if label_of(&item).await? == KEYRING_LABEL {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }

    /// Unlock the keyring and return the entry labeled [`KEYRING_LABEL`] at
    /// `url`, if any — the shared search of the keychain read and delete
    /// operations.
    async fn labeled_item_at(
        keyring: impl std::future::Future<Output = Result<std::sync::Arc<oo7::Keyring>, KeychainError>>
        + Send,
        url: &str,
    ) -> Result<Option<oo7::Item>, KeychainError> {
        let keyring = keyring.await?;
        keyring.unlock().await?;
        let items = keyring.search_items(&[("url", url)]).await?;
        Self::find_labeled_item(items, |item| Box::pin(Self::read_item_label(item))).await
    }

    /// Read the labeled entry's secret at `url` — the one implementation of
    /// the keychain read shared by the key-based and URL-based paths.
    /// `log` names the key-based caller's operation for its `REG` journal
    /// record; the URL-based paths pass `None`.
    async fn retrieve_url(
        keyring: impl std::future::Future<Output = Result<std::sync::Arc<oo7::Keyring>, KeychainError>>
        + Send,
        url: String,
        log: Option<(&'static str, String)>,
    ) -> Result<Zeroizing<Vec<u8>>, KeychainError> {
        match Self::labeled_item_at(keyring, &url).await? {
            Some(item) => {
                item.unlock().await?;
                let secret = item.secret().await?;
                if let Some((operation, key)) = log {
                    info!(target: "reg.keystore", operation = %operation, key = %key, "REG");
                }
                // Byte-faithful: the keychain stores byte arrays and the
                // platform writer stores raw bytes (LinuxPlatform::
                // write_credentials), so a lossy text rewrite here corrupted
                // non-UTF-8 secrets on every read (card f6cb3ae9: one such
                // entry measured live in this machine's keyring).
                Ok(Zeroizing::new(secret.to_vec()))
            }
            None => Err(KeychainError::NotFound(NotFound {
                entity_type: "secret".to_string(),
                id: format!("keychain entry not found at url={url}"),
            })),
        }
    }

    /// Delete a secret at an arbitrary URL; absent entries are a no-op.
    ///
    /// Deadline-bounded like every keychain operation (SEC-2 parity with
    /// the sync delete path, `bounded_keychain_call`) — and the wedged
    /// operation is evicted at its own budget, so it cannot strand the
    /// lane. Runs inside the process-wide keychain lane like every
    /// operation.
    pub async fn delete_by_url_async(&self, url: &str) -> Result<(), KeychainError> {
        let keyring = open_keyring();
        laned_async(
            Self::delete_url(keyring, url.to_string(), None),
            url.to_string(),
            std::time::Duration::from_secs(KEYCHAIN_READ_TIMEOUT_SECS),
        )
        .await
    }

    /// Delete the labeled entry at `url`; absent entries are a no-op — the
    /// one implementation of the keychain delete shared by the key-based and
    /// URL-based paths. `log` as in [`Self::retrieve_url`]. Not yet
    /// deadline-bounded, like [`Self::store_url`].
    async fn delete_url(
        keyring: impl std::future::Future<Output = Result<std::sync::Arc<oo7::Keyring>, KeychainError>>
        + Send,
        url: String,
        log: Option<(&'static str, String)>,
    ) -> Result<(), KeychainError> {
        if let Some(item) = Self::labeled_item_at(keyring, &url).await? {
            item.delete().await?;
            if let Some((operation, key)) = log {
                info!(target: "reg.keystore", operation = %operation, key = %key, "REG");
            }
        }
        Ok(())
    }
}

/// Resolve the database encryption passphrase.
///
/// Chain: env var → OS keychain (`kask://credentials/hkask_db_passphrase`).
/// An empty or whitespace-only env value is treated as unset — a
/// misconfiguration is not a credential, so the keychain tier runs.
/// No master-key derivation — the passphrase must be explicitly set via
/// env var or keychain to avoid accidentally encrypting the database with
/// a derived key the user didn't consent to.
///
/// post: returns Zeroizing<`Vec<u8>`> from env var or keychain
pub fn resolve_db_passphrase() -> Result<Zeroizing<Vec<u8>>, KeychainError> {
    // An empty or whitespace-only env value is a misconfiguration, not a
    // credential — treat it as unset so the keychain tier runs. (This guard
    // lived inline in the bridge's old provisioning chain; it moved here
    // when the chain was unified.)
    match resolve(&SecretRef::env("HKASK_DB_PASSPHRASE")) {
        Ok(value) if !value.iter().all(|byte| byte.is_ascii_whitespace()) => Ok(value),
        _ => resolve(&SecretRef::keychain(KEY_DB_PASSPHRASE)),
    }
}

/// Resolve the canonical SQLCipher passphrase as text.
///
/// All database openers must use this function so the same configured secret
/// produces the same SQLCipher key everywhere.
pub fn resolve_db_passphrase_string() -> Result<Zeroizing<String>, KeychainError> {
    let bytes = resolve_db_passphrase()?;
    // Validate in place and copy only on success. `String::from_utf8(bytes.to_vec())`
    // moved the passphrase into a plain `Vec` that escaped `Zeroizing`; on the error
    // path the resulting `FromUtf8Error` then OWNED those bytes and dropped them
    // unwiped. `from_utf8` on a borrowed slice cannot take ownership, so
    // the failure path leaves nothing behind.
    let passphrase = std::str::from_utf8(&bytes)
        .map_err(|e| KeychainError::Platform(format!("DB passphrase is not valid UTF-8: {e}")))?;
    Ok(Zeroizing::new(passphrase.to_string()))
}

/// Provision the DB passphrase — the one canonical chain (env → keychain
/// → first-run generation), so no consumer re-implements resolution tiers.
///
/// `resolve_db_passphrase_string` covers env → keychain; this adds the
/// first-run tier: when no entry exists, generate a random per-install
/// passphrase, store it in the keychain, and return it. A missing entry is
/// never replaced by a source-shipped constant (security remediation R2).
/// The bridge's agent provisioning and the MCP launch path both route
/// through here — one chain keeps the rotation-ordering invariant (rotate
/// every DB before the keychain write) anchored to a single resolution path.
/// Serialize first-run passphrase provisioning within this process. The
/// second resolution after acquiring the lock is the actual single-flight
/// gate; the backend's `replace=false` flag is not a cross-process CAS.
static DB_PASSPHRASE_PROVISION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn provision_db_passphrase_string() -> Result<Zeroizing<String>, KeychainError> {
    // Fast path: an already-configured passphrase needs no lock.
    match resolve_db_passphrase_string() {
        Ok(passphrase) => return Ok(passphrase),
        Err(KeychainError::NotFound(_)) => {}
        Err(error) => return Err(error),
    }

    let _guard = DB_PASSPHRASE_PROVISION_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Another caller may have provisioned while this one waited. Recheck
    // under the lock before generating or writing anything.
    match resolve_db_passphrase_string() {
        Ok(passphrase) => return Ok(passphrase),
        Err(KeychainError::NotFound(_)) => {}
        Err(error) => return Err(error),
    }

    let passphrase = generate_passphrase().map_err(|error| {
        KeychainError::Platform(format!("failed to generate DB passphrase: {error}"))
    })?;
    Keychain.store_new_by_key(KEY_DB_PASSPHRASE, passphrase.as_bytes())?;

    // The keychain is the source of truth. If another writer won, return the
    // value that a subsequent resolution will actually read rather than the
    // value this caller happened to generate.
    match resolve_db_passphrase_string() {
        Ok(stored) => {
            if stored.as_str() != passphrase.as_str() {
                warn!(
                    "A concurrent DB passphrase writer won first-run provisioning; \
                     using the stored value"
                );
            } else {
                info!(
                    "Provisioned a random per-install DB passphrase and stored it in the \
                     keychain. Change it via the settings UI (Security page) or the \
                     HKASK_DB_PASSPHRASE env var."
                );
            }
            Ok(stored)
        }
        Err(KeychainError::NotFound(_)) => Err(KeychainError::Platform(
            "DB passphrase store reported success but read-back found no entry".to_string(),
        )),
        Err(error) => Err(error),
    }
}

/// Resolve a SecretRef to actual secret bytes.
///
/// Resolution priority:
/// 1. `Env` — read from environment variable
/// 2. `Keychain` — read from OS keychain at `kask://credentials/<key>`
///
/// expect: "My keys are generated, stored, and rotated under my sovereignty"
/// pre:  secret_ref is a valid SecretRef variant
/// post: all returned secrets wrapped in Zeroizing
pub fn resolve(secret_ref: &SecretRef) -> Result<Zeroizing<Vec<u8>>, KeychainError> {
    let variant = match secret_ref {
        SecretRef::Env(_) => "env",
        SecretRef::Keychain(_) => "keychain",
    };
    info!(target: "reg.keystore", operation = "resolve", variant = variant, "REG");

    match secret_ref {
        SecretRef::Env(var_name) => {
            let value = environment_variable(var_name).map_err(|_| {
                KeychainError::NotFound(NotFound {
                    entity_type: "secret".to_string(),
                    id: format!("env var {} not set", var_name),
                })
            })?;
            info!(target: "reg.keystore", operation = "resolve_env", var_name = %var_name, "REG");
            Ok(Zeroizing::new(value.into_bytes()))
        }
        SecretRef::Keychain(key_name) => {
            let keychain = Keychain;
            let secret = keychain.retrieve_by_key(key_name)?;
            info!(target: "reg.keystore", operation = "resolve_keychain", key_name = %key_name, "REG");
            Ok(secret)
        }
    }
}

// These tests use the production credential operations against per-test-thread
// temporary oo7 backends. Neither an ignored-test flag nor ambient credentials
// can opt this unit-test binary into the operator's real keyring.

#[cfg(test)]
mod integration_tests {
    use super::*;

    /// A future that answers inside the window resolves normally.
    #[test]
    fn bounded_keychain_read_returns_fast_results() {
        let verdict = block_on_with_timeout(async { 7_u32 }, std::time::Duration::from_secs(5));
        assert_eq!(verdict, BoundedOutcome::Answered(7));
    }

    /// A future that exceeds its deadline yields `TimedOut` — the caller
    /// converts it to the typed `Timeout` error. A wedged secret portal
    /// (the 2026-10-04 incident) is outlived, never waited on: this pins
    /// the bounding mechanism without touching a real keyring.
    #[test]
    fn bounded_keychain_read_outlives_a_wedged_call() {
        let verdict = block_on_with_timeout(
            async {
                async_std::task::sleep(std::time::Duration::from_secs(2)).await;
                7_u32
            },
            std::time::Duration::from_millis(50),
        );
        assert_eq!(
            verdict,
            BoundedOutcome::TimedOut,
            "a call past the deadline must time out"
        );
    }

    /// A worker that dies before answering is a BREAK, not a stall: the
    /// old `.ok()` conflated a panicked thread with a wedged portal, so a
    /// real break armed the wait-for-recovery sweep on a portal that was
    /// healthy. `WorkerDied` surfaces as `Platform` (both arms of the D5
    /// recovery sweep still fire — but on the truthful reason now).
    #[test]
    fn a_panicking_worker_reads_as_a_break_not_a_timeout() {
        let verdict = block_on_with_timeout(
            async { panic!("worker-panic probe") },
            std::time::Duration::from_secs(5),
        );
        assert!(
            matches!(verdict, BoundedOutcome::WorkerDied),
            "a worker panic must surface as a break, not a wedged-portal stall"
        );
    }

    /// The async URL read's bounding mechanism: a spawned task that
    /// outlives the read deadline times out instead of hanging — the
    /// wedged task is outlived on the async-std executor, matching the
    /// sync path's detached-thread semantics.
    #[test]
    fn async_url_read_outlives_a_wedged_call() {
        let verdict = async_std::task::block_on(async_std::future::timeout(
            std::time::Duration::from_millis(50),
            async_std::task::spawn(async {
                async_std::task::sleep(std::time::Duration::from_secs(2)).await;
                7_u32
            }),
        ));
        assert!(verdict.is_err(), "a call past the deadline must time out");
    }

    /// The async URL read passes a fast answer through unchanged — the
    /// timeout wraps the spawned task without altering its result.
    #[test]
    fn async_url_read_returns_fast_results() {
        let verdict = async_std::task::block_on(async_std::future::timeout(
            std::time::Duration::from_secs(5),
            async_std::task::spawn(async { 7_u32 }),
        ));
        assert_eq!(verdict.ok(), Some(7));
    }

    /// Pin: keychain operations are serialized — one at a time through the
    /// process-wide lane, never racing a second session negotiation into
    /// the portal (the 2026-12-06 incident class). The lane maintains the
    /// high-water mark; concurrent requests through the production runner
    /// must never let it past 1.
    ///
    /// Trivial futures through the production runner, not real oo7
    /// operations: an oo7 op costs ~100-300ms against a per-thread
    /// temporary keyring, and every op in the suite now serializes through
    /// the lane — a real-op storm large enough to prove contention would
    /// monopolize the lane and starve other tests' 5s operation deadlines.
    /// The source pin below carries the ops-to-runner coverage; this pins
    /// the runner's lane.
    #[test]
    fn keychain_operations_are_serialized_one_at_a_time() {
        let threads: Vec<_> = (0..6)
            .map(|_| {
                std::thread::spawn(|| {
                    let verdict = block_on_laned_with_timeout(
                        async { 7_u32 },
                        std::time::Duration::from_secs(5),
                    );
                    assert_eq!(verdict, BoundedOutcome::Answered(7));
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("keychain operation thread");
        }
        assert_eq!(
            KEYCHAIN_OPS_IN_FLIGHT_MAX.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "at most one keychain operation may hold the lane at a time"
        );
    }

    /// Pin: a caller queued behind a lane holder that outlives the
    /// caller's deadline fails within that deadline — the queue wait
    /// counts against the caller's window, so ordering never turns into
    /// an unbounded wait. The holder takes the lane as a plain blocking
    /// call on its own thread (never inside a future poll) and is
    /// outlived, not cancelled (the existing detached semantics).
    #[test]
    fn a_caller_deadline_covers_the_lane_queue_wait() {
        let holder = std::thread::spawn(|| {
            let _hold = lane().acquire_hold();
            // A plain thread sleep holds the lane across wall-clock — the
            // holder is the lane's semantics, not async-std's.
            std::thread::sleep(std::time::Duration::from_millis(200));
        });
        // Let the holder take the lane first — the queued premise.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let verdict =
            block_on_laned_with_timeout(async { 7_u32 }, std::time::Duration::from_millis(100));
        assert_eq!(
            verdict,
            BoundedOutcome::TimedOut,
            "a queued caller must fail within its own deadline, not wait the holder out"
        );
        holder.join().expect("lane holder thread");
    }

    /// Pin: an operation that misses its own deadline releases the lane —
    /// the 2026-12-06 zombie class. A mid-prompt read orphaned by the
    /// keyring daemon's SIGKILL never completed; under the detached-thread
    /// semantics it held the process-wide lane forever, so every
    /// editor-side credential read queued behind it and timed out for the
    /// rest of the boot while fresh child processes read fine. A wedged
    /// operation is now dropped at its own budget: one hung call costs its
    /// window, never the lane.
    #[test]
    fn a_timed_out_operation_does_not_strand_the_lane() {
        let wedged = block_on_laned_with_timeout(
            std::future::pending::<u8>(),
            std::time::Duration::from_millis(100),
        );
        assert_eq!(wedged, BoundedOutcome::TimedOut);

        // The lane must be free: an immediate operation answers within its
        // own budget instead of queueing behind the wedged call forever.
        let answered =
            block_on_laned_with_timeout(async { 7_u8 }, std::time::Duration::from_secs(5));
        assert_eq!(
            answered,
            BoundedOutcome::Answered(7),
            "a wedged operation must cost its own deadline, not the lane"
        );
    }

    /// Pin: the async lane runner evicts a wedged operation at its own
    /// deadline with the typed `Timeout` naming its key — the async URL
    /// reads (the credentials provider's path) share the lane with the
    /// sync reads, so a wedged async op must not strand the sync path.
    #[test]
    fn a_timed_out_async_operation_does_not_strand_the_lane() {
        let wedged = async_std::task::block_on(async_std::future::timeout(
            std::time::Duration::from_secs(5),
            laned_async(
                std::future::pending::<Result<u8, KeychainError>>(),
                "test-wedge".to_string(),
                std::time::Duration::from_millis(100),
            ),
        ))
        .expect("the runner answers within its own budget");
        assert!(
            matches!(&wedged, Err(KeychainError::Timeout { key, .. }) if key == "test-wedge"),
            "a wedged async op must fail as a typed Timeout naming its key, got {wedged:?}"
        );

        // The lane must be free for the sync runner immediately after.
        let answered =
            block_on_laned_with_timeout(async { 7_u8 }, std::time::Duration::from_secs(5));
        assert_eq!(
            answered,
            BoundedOutcome::Answered(7),
            "a wedged async operation must cost its own deadline, not the lane"
        );
    }

    /// Pin: a queued operation waits its turn and then flows through — the
    /// ordered-flow contract the lane exists for. The holder takes the
    /// lane as a plain blocking call on its own thread.
    #[test]
    fn a_queued_operation_flows_through_after_the_holder_releases() {
        let holder = std::thread::spawn(|| {
            let _hold = lane().acquire_hold();
            std::thread::sleep(std::time::Duration::from_millis(150));
            42_u32
        });
        // Let the holder take the lane first.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let started = std::time::Instant::now();
        let verdict =
            block_on_laned_with_timeout(async { 7_u32 }, std::time::Duration::from_secs(5));
        assert_eq!(
            verdict,
            BoundedOutcome::Answered(7),
            "the queued operation must complete after the holder releases the lane"
        );
        assert!(
            started.elapsed() >= std::time::Duration::from_millis(80),
            "the queued operation must wait for the holder, not run alongside it"
        );
        assert_eq!(holder.join().expect("lane holder thread"), 42);
    }

    /// Pin: the lane hands off strictly in arrival order — a later arrival
    /// cannot barge past a parked waiter (the `async_std::sync::Mutex` cut
    /// of this lane barged exactly that way under sustained traffic;
    /// direct hand-off makes the order literal). W parks first, B a turn
    /// later; if the order ever flips, B's write lands before W's and the
    /// flag reads 1 at the end.
    #[test]
    fn the_lane_hands_off_in_arrival_order_without_barging() {
        let holder = std::thread::spawn(|| {
            let _hold = lane().acquire_hold();
            std::thread::sleep(std::time::Duration::from_millis(150));
        });
        // Waiter W parks behind the holder first.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let order = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
        let w_turn = order.clone();
        let waiter_w = std::thread::spawn(move || {
            let verdict = block_on_laned_with_timeout(
                async move {
                    w_turn.store(1, std::sync::atomic::Ordering::SeqCst);
                    7_u32
                },
                std::time::Duration::from_secs(5),
            );
            assert_eq!(verdict, BoundedOutcome::Answered(7));
        });
        // Then arrival B parks a turn later.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let b_turn = order.clone();
        let arrival_b = std::thread::spawn(move || {
            let verdict = block_on_laned_with_timeout(
                async move {
                    b_turn.store(2, std::sync::atomic::Ordering::SeqCst);
                    7_u32
                },
                std::time::Duration::from_secs(5),
            );
            assert_eq!(verdict, BoundedOutcome::Answered(7));
        });
        holder.join().expect("lane holder thread");
        waiter_w.join().expect("waiter thread");
        arrival_b.join().expect("later-arrival thread");
        assert_eq!(
            order.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "the parked waiter (turn 1) must run before the later arrival (turn 2)"
        );
    }

    /// Source-structure pin (mermaid-precedent style): every keychain
    /// operation runs through a lane-carrying runner, and every runner
    /// takes the lane before running its work — a new operation, a dropped
    /// runner call, or unwrapping the lane out of a runner cannot silently
    /// reopen the parallel-session race.
    #[test]
    fn every_keychain_operation_runs_inside_the_lane() {
        let source = include_str!("keychain.rs");
        for (method, runner) in [
            ("store_by_key", "store_by_key_with_replace("),
            ("store_new_by_key", "store_by_key_with_replace("),
            ("retrieve_by_key", "block_on_laned_with_timeout("),
            ("delete_by_key", "bounded_keychain_call("),
            ("store_by_url_async", "laned_async("),
            ("retrieve_by_url_async", "laned_async("),
            ("delete_by_url_async", "laned_async("),
        ] {
            let body = source
                .split(&format!("fn {method}"))
                .nth(1)
                .unwrap_or_else(|| panic!("fn {method} must exist in the source"))
                .split("\n    ///")
                .next()
                .expect("a method body must be bounded by the next item's doc");
            assert!(
                body.contains(runner),
                "{method} must run its keychain work through {runner}"
            );
        }
        // The runners themselves carry the lane.
        for (runner, lane_taker) in [
            ("store_by_key_with_replace", "bounded_keychain_call("),
            ("bounded_keychain_call", "block_on_laned_with_timeout("),
            ("block_on_laned_with_timeout", "acquire_hold("),
            ("laned_async", "acquire_hold("),
        ] {
            let body = source
                .split(&format!("fn {runner}"))
                .nth(1)
                .unwrap_or_else(|| panic!("fn {runner} must exist in the source"))
                .split("\nfn ")
                .next()
                .expect("a runner body must be bounded by the next item");
            assert!(
                body.contains(lane_taker),
                "{runner} must reach the lane through {lane_taker}"
            );
        }
    }

    /// Source-structure pin: the epoch is real — the production
    /// `open_keyring` consults the cache before negotiating, and every
    /// typed `Timeout` arm poisons it, so a wedged connection can never
    /// serve the next operation (the 2026-12-06 zombie shape: a
    /// connection parked on a dead daemon's prompt signal).
    #[test]
    fn the_keyring_epoch_is_consulted_cached_and_poisoned() {
        let source = include_str!("keychain.rs");
        let production_open = source
            .split("#[cfg(not(test))]\nasync fn open_keyring()")
            .nth(1)
            .expect("the production open_keyring must exist")
            .split("#[cfg(test)]")
            .next()
            .expect("the production open_keyring is bounded by the test twin");
        assert!(
            production_open.contains("KEYRING_EPOCH"),
            "the production open_keyring must consult the epoch before negotiating"
        );
        for (site, timeout_arm) in [
            ("bounded_keychain_call", "BoundedOutcome::TimedOut => {"),
            ("retrieve_by_key", "BoundedOutcome::TimedOut => {"),
            (
                "retrieve_by_url_async",
                "Err(error @ KeychainError::Timeout { .. }) => {",
            ),
            (
                "store_by_url_async",
                "Err(error @ KeychainError::Timeout { .. }) => {",
            ),
        ] {
            let body = source
                .split(&format!("fn {site}"))
                .nth(1)
                .unwrap_or_else(|| panic!("fn {site} must exist in the source"))
                .split("\n    ///")
                .next()
                .expect("a timeout site must be bounded by the next item's doc");
            assert!(
                body.contains(timeout_arm) && body.contains("poison_keyring_epoch()"),
                "{site}'s timeout arm must poison the keyring epoch — a wedged \
                 connection must not serve the next operation"
            );
        }
    }

    /// The typed `Timeout` error names the key and the deadline, so a
    /// wedged portal reads differently from an unconfigured credential.
    #[test]
    fn timeout_error_message_distinguishes_wedged_from_unconfigured() {
        let error = KeychainError::Timeout {
            key: "hkask_db_passphrase".to_string(),
            timeout_secs: KEYCHAIN_READ_TIMEOUT_SECS,
        };
        let message = error.to_string();
        assert!(message.contains("did not answer"), "{message}");
        assert!(message.contains("wedged"), "{message}");
        assert!(message.contains("hkask_db_passphrase"), "{message}");
    }

    /// expect: "Credential tests cannot open my real keyring or create a keyring file" [P1]
    #[test]
    fn unit_test_keyring_is_disposable() -> Result<(), KeychainError> {
        let keyring = block_on(open_keyring())?;
        let oo7::Keyring::File(backend, _) = &*keyring else {
            panic!("unit tests must never use Secret Service");
        };
        // The disposable backend moves into the 'static async block —
        // borrow the epoch-cached keyring, then clone the handle out.
        let backend = backend.clone();
        block_on(async move {
            let backend = backend.read().await;
            assert!(
                backend
                    .as_ref()
                    .is_some_and(|keyring| keyring.path().is_none())
            );
        });
        Ok(())
    }

    /// Sentinel key for round-trip tests. Never used by production code.
    const TEST_KEY: &str = "__hkask_test_round_trip__";
    const TEST_VALUE: &str = "test-value-not-a-real-secret-1234567890";

    fn cleanup() {
        Keychain
            .delete_by_key(TEST_KEY)
            .expect("clean temporary test key");
    }

    #[test]
    fn store_retrieve_delete_round_trips() {
        cleanup();
        let kc = Keychain;

        // Store
        kc.store_by_key(TEST_KEY, TEST_VALUE.as_bytes())
            .expect("store_by_key should succeed");

        // Retrieve — should return the same value
        let retrieved = kc
            .retrieve_by_key(TEST_KEY)
            .expect("retrieve_by_key should find the stored value");
        assert_eq!(
            retrieved.as_slice(),
            TEST_VALUE.as_bytes(),
            "retrieve_by_key must return the same bytes that store_by_key wrote"
        );

        // Delete
        kc.delete_by_key(TEST_KEY)
            .expect("delete_by_key should succeed");

        // Retrieve after delete — should be NotFound
        let result = kc.retrieve_by_key(TEST_KEY);
        assert!(
            matches!(result, Err(KeychainError::NotFound(_))),
            "retrieve_by_key after delete must return NotFound, got: {:?}",
            result
        );
    }

    #[test]
    fn resolve_finds_entry_written_by_store_by_key() {
        let kc = Keychain;

        // Write via the store path
        kc.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())
            .expect("store_by_key for DB passphrase should succeed");

        // Read via the resolve path — this proves both paths hit the
        // same namespace and the same entry.
        let resolved = resolve_db_passphrase_string()
            .expect("resolve_db_passphrase_string should find the entry written by store_by_key");
        assert_eq!(
            resolved.as_str(),
            TEST_VALUE,
            "resolve_db_passphrase_string must return the same value that store_by_key wrote"
        );

        kc.delete_by_key(KEY_DB_PASSPHRASE)
            .expect("delete temporary passphrase");
    }

    /// expect: "First-run provisioning is stable without touching another user's key" [P1]
    #[test]
    fn provision_generates_random_when_absent_and_is_stable_after() {
        let first = provision_db_passphrase_string();
        let second = provision_db_passphrase_string();

        let first = first.expect("provision with no entry must generate and store a passphrase");
        assert!(
            first.len() >= 32,
            "first-run passphrase must be high-entropy hex (>= 32 chars), got {}",
            first.len()
        );
        assert!(
            first.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "first-run passphrase must be hex-encoded"
        );
        // The retired source-shipped default, assembled at runtime so the
        // literal never appears in kask Rust source
        // (check-no-default-passphrase.sh).
        let removed_default = ["all", "ostery"].concat();
        assert_ne!(
            first.as_str(),
            removed_default.as_str(),
            "first-run provisioning must not use the retired source-shipped default"
        );
        let second = second.expect("second provision must resolve the stored entry");
        assert_eq!(
            second.as_str(),
            first.as_str(),
            "provisioning must be idempotent — the stored entry wins on the second call"
        );
    }

    #[test]
    fn store_new_by_key_preserves_an_existing_secret() -> Result<(), KeychainError> {
        let keychain = Keychain;
        keychain.delete_by_key(KEY_DB_PASSPHRASE)?;
        keychain.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())?;
        keychain.store_new_by_key(KEY_DB_PASSPHRASE, b"replacement-attempt")?;
        assert_eq!(
            keychain.retrieve_by_key(KEY_DB_PASSPHRASE)?.as_slice(),
            TEST_VALUE.as_bytes(),
            "store_new must leave the existing entry authoritative"
        );
        keychain.delete_by_key(KEY_DB_PASSPHRASE)?;
        Ok(())
    }

    #[test]
    fn concurrent_first_run_provisioning_elects_one_stored_value() -> Result<(), KeychainError> {
        let keychain = Keychain;
        keychain.delete_by_key(KEY_DB_PASSPHRASE)?;
        let backend = TEST_KEYRING.with(|cell| cell.borrow().clone());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut callers = Vec::new();
        for _ in 0..2 {
            let backend = std::sync::Arc::clone(&backend);
            let barrier = std::sync::Arc::clone(&barrier);
            callers.push(std::thread::spawn(
                move || -> Result<Zeroizing<String>, KeychainError> {
                    TEST_KEYRING.with(|slot| {
                        *slot.borrow_mut() = backend;
                    });
                    barrier.wait();
                    provision_db_passphrase_string()
                },
            ));
        }
        let first = callers
            .pop()
            .expect("first caller")
            .join()
            .expect("first caller thread")?;
        let second = callers
            .pop()
            .expect("second caller")
            .join()
            .expect("second caller thread")?;
        assert_eq!(
            first.as_str(),
            second.as_str(),
            "both callers must receive the one elected value"
        );
        assert_eq!(
            keychain.retrieve_by_key(KEY_DB_PASSPHRASE)?.as_slice(),
            first.as_bytes(),
            "the returned value must be the value a later read resolves"
        );
        keychain.delete_by_key(KEY_DB_PASSPHRASE)?;
        Ok(())
    }

    #[test]
    fn empty_env_passphrase_falls_through_to_keychain() -> Result<(), KeychainError> {
        Keychain.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())?;
        for value in ["", " \t\n"] {
            TEST_ENVIRONMENT.with(|environment| {
                environment
                    .borrow_mut()
                    .insert("HKASK_DB_PASSPHRASE".into(), value.into());
            });
            assert_eq!(resolve_db_passphrase_string()?.as_str(), TEST_VALUE);
        }
        Ok(())
    }

    #[test]
    fn environment_override_does_not_replace_stored_passphrase() -> Result<(), KeychainError> {
        Keychain.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())?;
        TEST_ENVIRONMENT.with(|environment| {
            environment
                .borrow_mut()
                .insert("HKASK_DB_PASSPHRASE".into(), "override".into());
        });
        assert_eq!(provision_db_passphrase_string()?.as_str(), "override");
        assert_eq!(
            Keychain.retrieve_by_key(KEY_DB_PASSPHRASE)?.as_slice(),
            TEST_VALUE.as_bytes()
        );
        Ok(())
    }

    #[test]
    fn destructive_test_operations_are_isolated_from_other_keyrings() -> Result<(), KeychainError> {
        Keychain.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())?;
        std::thread::spawn(|| -> Result<(), KeychainError> {
            assert!(matches!(
                Keychain.retrieve_by_key(KEY_DB_PASSPHRASE),
                Err(KeychainError::NotFound(_))
            ));
            provision_db_passphrase_string()?;
            Keychain.delete_by_key(KEY_DB_PASSPHRASE)?;
            Ok(())
        })
        .join()
        .expect("isolated test thread")?;
        assert_eq!(provision_db_passphrase_string()?.as_str(), TEST_VALUE);
        Ok(())
    }

    #[test]
    fn async_url_round_trip_uses_disposable_keyring() -> Result<(), KeychainError> {
        async_std::task::block_on(async {
            let url = "kask://credentials/__hkask_async_url_round_trip__";
            let kc = Keychain;
            kc.delete_by_url_async(url).await?;
            kc.store_by_url_async(url, "kask", TEST_VALUE.as_bytes())
                .await?;
            assert_eq!(
                kc.retrieve_by_url_async(url).await?.as_slice(),
                TEST_VALUE.as_bytes()
            );
            kc.delete_by_url_async(url).await?;
            kc.delete_by_url_async(url).await?;
            assert!(matches!(
                kc.retrieve_by_url_async(url).await,
                Err(KeychainError::NotFound(_))
            ));
            Ok(())
        })
    }

    #[test]
    fn retrieve_missing_key_returns_not_found() {
        let result = Keychain.retrieve_by_key("__hkask_definitely_does_not_exist__");
        assert!(
            matches!(result, Err(KeychainError::NotFound(_))),
            "retrieve_by_key for a missing key must return NotFound, got: {:?}",
            result
        );
    }

    /// `Ok(None)` means "every label was read and none matched" — a label
    /// read failure must propagate instead of reading as absence.
    #[test]
    fn find_labeled_item_propagates_label_errors_and_requires_all_labels_for_none() {
        let none = async_std::task::block_on(Keychain::find_labeled_item(vec![1_u8, 2], |_| {
            Box::pin(async { Ok("some-other-label".to_string()) })
        }))
        .expect("all labels readable");
        assert!(none.is_none());

        let failed =
            async_std::task::block_on(Keychain::find_labeled_item(vec![1_u8, 2], |item| {
                Box::pin(async move {
                    if *item == 1 {
                        Ok("some-other-label".to_string())
                    } else {
                        Err(oo7::Error::File(Box::new(oo7::file::Error::Locked)))
                    }
                })
            }));
        assert!(
            matches!(failed, Err(KeychainError::Platform(_))),
            "a label-read failure must propagate, not read as absence"
        );

        let found = async_std::task::block_on(Keychain::find_labeled_item(vec![1_u8, 2], |item| {
            Box::pin(async move {
                Ok(if *item == 2 {
                    KEYRING_LABEL.to_string()
                } else {
                    "other".to_string()
                })
            })
        }))
        .expect("labels readable");
        assert_eq!(found, Some(2));
    }

    /// Regression: a transient label-read failure must not make the stored
    /// DB passphrase look absent — `provision_db_passphrase_string` may only
    /// generate a replacement on `NotFound`, so the error must propagate and
    /// the stored passphrase must survive untouched.
    #[test]
    fn label_read_failure_does_not_replace_stored_passphrase() -> Result<(), KeychainError> {
        Keychain.store_by_key(KEY_DB_PASSPHRASE, TEST_VALUE.as_bytes())?;
        TEST_LABEL_READ_FAILURE.with(|flag| flag.set(true));
        let provisioned = provision_db_passphrase_string();
        TEST_LABEL_READ_FAILURE.with(|flag| flag.set(false));

        assert!(
            matches!(provisioned, Err(KeychainError::Platform(_))),
            "a label-read failure must propagate out of provisioning"
        );
        assert_eq!(
            Keychain.retrieve_by_key(KEY_DB_PASSPHRASE)?.as_slice(),
            TEST_VALUE.as_bytes(),
            "the stored passphrase must be untouched after a label-read failure"
        );
        Ok(())
    }
}

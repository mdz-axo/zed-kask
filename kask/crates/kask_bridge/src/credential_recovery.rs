//! Startup credential-recovery sweep — the actuator for the wedged-portal
//! class (the 2026-10-04, 2026-10-25 and 2026-10-26 incidents).
//!
//! Detection for this class is complete and typed: the keystore's keychain
//! reads are deadline-bounded and distinguish `Timeout` (the secret portal
//! may be wedged) and `Platform` (D-Bus/keyring failure) from `NotFound`
//! (the key genuinely does not exist). What was missing is the actuator.
//! Nothing ever re-read after a transient failure, and both startup retry
//! loops (the inference-stack re-wire, the edit-prediction port) are keyed
//! on registry events that never fire after a failed credential read. A
//! session whose startup sweep hit a wedged portal therefore stayed
//! degraded until an operator restart even when the portal recovered
//! within seconds (live 2026-10-25: the keyring respawned at 21:36:26 and
//! the 21:46:24 distillation pass still failed on the unresolved model).
//!
//! This module owns the sweep's decision core — outcome classification,
//! the bounded backoff schedule, the next-action state machine, and the
//! canary probe itself. The composition root (zed's main.rs) drives the
//! loop and acts on the decisions: it re-probes on a GPUI timer and, when
//! the portal recovers, re-fires `SettingsStore::notify_observers` — the
//! same push the credential-write settings-UI path uses — which
//! re-triggers every credential load: the provider stack's
//! `ApiKeyState::load_if_needed` retries from `NotPresent`,
//! `build_mcp_server_env` re-reads its env (its diff restarts affected
//! children), and the registry events the startup retry loops wait for
//! actually fire. All three were observed recovering through *incidental*
//! observer fires on 2026-10-26; this sweep arms the same recovery
//! deterministically.
//!
//! Honest-failure contract preserved: the sweep adds an actuator, never a
//! suppression. The startup warnings stand; the sweep logs its arming at
//! info, its retries at debug, and one warn when the bounded fast schedule
//! gives way to the reduced lifetime watch — a resignation warn would be
//! a lie twice over (the 2026-12-06 incident: the portal recovered ~3
//! minutes after the budget expired, and the sweep had already told the
//! operator reads "stay failed until a restart").

use std::time::Duration;

/// Delay before the sweep's first canary probe. On a healthy startup the
/// provider credentials resolve within seconds (the edit-prediction port
/// wires through the configured model in ~3s), so a probe this late reads a
/// healthy portal and disarms without ever firing a credential re-load.
pub const FIRST_PROBE_DELAY: Duration = Duration::from_secs(20);

/// The bounded fast backoff between probes once a transient failure is
/// observed: five retries whose delays sum to 750s (~12.5 minutes).
/// Exhausting the schedule does NOT end the sweep — it begins the reduced
/// lifetime watch ([`LIFETIME_WATCH_DELAY`]): the 2026-12-06 incident
/// recovered ~3 minutes after this budget expired.
const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(240),
    Duration::from_secs(300),
];

/// The reduced lifetime-watch cadence after the fast schedule exhausts.
/// The sweep slows down, it never gives up: the startup warnings stand,
/// each probe costs one bounded read, and a recovery still fires the
/// credential re-load no matter how late it comes. Once a portal has
/// wedged, the sweep watches it for the session's life — a portal that
/// recovered once has demonstrated it can wedge again.
pub const LIFETIME_WATCH_DELAY: Duration = Duration::from_secs(300);

/// The canary credential slot for portal-reachability probing: the single
/// internal key (`kask://credentials/hkask_db_passphrase`, D5) — the most
/// load-bearing slot in the install (it gates every SQLCipher database) and
/// one first-run provisioning guarantees exists. Both live wedges were
/// portal-wide (every URL timed out together), so one slot's reachability
/// classifies the portal. The secret itself is never read by the sweep.
const CANARY_CREDENTIAL_KEY: &str = "hkask_db_passphrase";

/// How a canary keychain probe classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// The portal answered and the canary key read.
    Healthy,
    /// The portal answered; the canary key itself is absent. A genuinely
    /// absent key is the operator's configuration state — the per-credential
    /// startup warnings own it; the sweep does not act on it.
    Absent,
    /// The portal did not answer within its deadline (`Timeout`), failed at
    /// the platform layer (`Platform` — D-Bus, locked keyring), or refused
    /// the read because its bounded queue was full (`Busy`). The key may
    /// exist and recovery is possible, so the sweep arms.
    Transient,
}

impl ProbeOutcome {
    /// Classify a canary probe result. Generic over the success payload —
    /// the sweep never reads the secret, only the portal's reachability.
    pub fn classify<T>(result: &Result<T, hkask_keystore::KeychainError>) -> Self {
        match result {
            Ok(_) => Self::Healthy,
            Err(hkask_keystore::KeychainError::NotFound(_)) => Self::Absent,
            Err(hkask_keystore::KeychainError::Timeout { .. })
            | Err(hkask_keystore::KeychainError::Platform(_))
            | Err(hkask_keystore::KeychainError::Busy { .. }) => Self::Transient,
        }
    }
}

/// What the sweep does after observing a probe outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Nothing to recover: the portal answered on the healthy-startup
    /// probe and no transient was ever seen. Exit — the happy path never
    /// fires a credential re-load.
    Disarm,
    /// The portal answered after transient failures: re-fire the credential
    /// loads (the observer notify). The sweep then keeps the reduced watch —
    /// recovery is not an exit.
    FireNotify,
    /// Probe again after the delay. The fast schedule's delays run first;
    /// once they exhaust, the delay becomes [`LIFETIME_WATCH_DELAY`] for
    /// the rest of the session — the sweep slows down, it never disarms on
    /// exhaustion (the 2026-12-06 resignation retired). A healthy probe
    /// while watching (nothing outstanding to recover) also returns this —
    /// the watch's silent keep-alive.
    ProbeAgain(Duration),
}

/// The sweep's decision state: whether a transient failure is outstanding
/// (the FireNotify edge), how many fast-schedule delays have been consumed,
/// and whether the reduced lifetime watch has begun.
#[derive(Debug, Default)]
pub struct CredentialRecoverySweep {
    awaiting_recovery: bool,
    retry_index: usize,
    watching: bool,
}

impl CredentialRecoverySweep {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a transient failure is outstanding — the composition root
    /// logs the sweep's arming (info) vs its retries (debug) on this edge.
    pub fn awaiting_recovery(&self) -> bool {
        self.awaiting_recovery
    }

    /// Whether the reduced lifetime watch has begun — the composition
    /// root logs the one watch-begins warn on this edge.
    pub fn is_watching(&self) -> bool {
        self.watching
    }

    /// Observe a canary probe outcome and decide the next action.
    pub fn observe(&mut self, outcome: ProbeOutcome) -> RecoveryAction {
        match outcome {
            ProbeOutcome::Healthy | ProbeOutcome::Absent => {
                if self.awaiting_recovery {
                    // The portal recovered — including when the canary key
                    // is now absent: the keys that failed DURING the wedge
                    // may read, so the re-fire must happen either way.
                    // Recovery is not an exit and it begins the watch: a
                    // portal that timed out once has demonstrated it can
                    // wedge again, so the sweep keeps a reduced probe for
                    // the session's life. The fast schedule resets for a
                    // possible re-wedge.
                    self.awaiting_recovery = false;
                    self.retry_index = 0;
                    self.watching = true;
                    RecoveryAction::FireNotify
                } else if self.watching {
                    // A healthy tick with nothing outstanding: the watch's
                    // silent keep-alive.
                    RecoveryAction::ProbeAgain(LIFETIME_WATCH_DELAY)
                } else {
                    RecoveryAction::Disarm
                }
            }
            ProbeOutcome::Transient => {
                self.awaiting_recovery = true;
                let delay = match RETRY_DELAYS.get(self.retry_index).copied() {
                    Some(fast) => {
                        self.retry_index += 1;
                        fast
                    }
                    None => {
                        self.watching = true;
                        LIFETIME_WATCH_DELAY
                    }
                };
                RecoveryAction::ProbeAgain(delay)
            }
        }
    }
}

/// Probe the secret portal's reachability through the canary credential slot
/// and classify the outcome. The secret itself is dropped unread (its
/// `Zeroizing` wrapper wipes it on drop); only the portal's reachability
/// matters to the sweep.
pub async fn probe_canary_outcome() -> ProbeOutcome {
    let url = crate::inference_providers::credential_url_for_key(CANARY_CREDENTIAL_KEY);
    let result = hkask_keystore::Keychain.retrieve_by_url_async(&url).await;
    ProbeOutcome::classify(&result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_keystore::KeychainError;
    use hkask_types::NotFound;

    fn timeout_error() -> KeychainError {
        KeychainError::Timeout {
            key: "kask://credentials/hkask_db_passphrase".to_string(),
            timeout_secs: 5,
        }
    }

    fn platform_error() -> KeychainError {
        // The D-Bus failure observed live 2026-10-25: the keyring daemon
        // died under an in-flight read.
        KeychainError::Platform(
            "Message recipient disconnected from message bus without replying".to_string(),
        )
    }

    fn busy_error() -> KeychainError {
        KeychainError::Busy {
            key: "kask://credentials/hkask_db_passphrase".to_string(),
        }
    }

    fn not_found_error() -> KeychainError {
        KeychainError::NotFound(NotFound {
            entity_type: "credential".to_string(),
            id: "kask://credentials/hkask_db_passphrase".to_string(),
        })
    }

    /// A healthy first probe never arms anything: no transient observed, no
    /// notify ever fires — the happy path costs one bounded read and
    /// disarms. This is every ordinary startup.
    #[test]
    fn healthy_first_probe_disarms_without_arming() {
        let mut sweep = CredentialRecoverySweep::new();
        let result: Result<String, _> = Ok("canary-secret".to_string());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&result)),
            RecoveryAction::Disarm
        );
    }

    /// A genuinely absent canary key is portal health, not a recovery
    /// condition: the operator's per-credential startup warnings own that
    /// state and the sweep must not treat it as recoverable.
    #[test]
    fn absent_canary_key_disarms_without_arming() {
        let mut sweep = CredentialRecoverySweep::new();
        let result: Result<String, _> = Err(not_found_error());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&result)),
            RecoveryAction::Disarm
        );
    }

    /// All transient classes arm the sweep: the deadline expiry, the
    /// platform failure, and the bounded queue's overload refusal.
    #[test]
    fn timeout_platform_and_busy_failures_arm_the_sweep() {
        let mut sweep = CredentialRecoverySweep::new();
        let timeout: Result<String, _> = Err(timeout_error());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&timeout)),
            RecoveryAction::ProbeAgain(Duration::from_secs(30))
        );

        let mut sweep = CredentialRecoverySweep::new();
        let platform: Result<String, _> = Err(platform_error());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&platform)),
            RecoveryAction::ProbeAgain(Duration::from_secs(30))
        );

        let mut sweep = CredentialRecoverySweep::new();
        let busy: Result<String, _> = Err(busy_error());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&busy)),
            RecoveryAction::ProbeAgain(Duration::from_secs(30))
        );
    }

    /// Portal recovery after a transient arms exactly one credential
    /// re-fire — the actuator the 2026-10-25 session lacked — and the fire
    /// is an edge, not a state: a second healthy probe while watching
    /// keeps the watch silently instead of re-firing.
    #[test]
    fn recovered_portal_after_transient_fires_notify_once() {
        let mut sweep = CredentialRecoverySweep::new();
        let transient: Result<String, _> = Err(timeout_error());
        assert!(matches!(
            sweep.observe(ProbeOutcome::classify(&transient)),
            RecoveryAction::ProbeAgain(_)
        ));
        let recovered: Result<String, _> = Ok("canary-secret".to_string());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&recovered)),
            RecoveryAction::FireNotify
        );
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&recovered)),
            RecoveryAction::ProbeAgain(LIFETIME_WATCH_DELAY),
            "a healthy tick while watching keeps the watch; it does not re-fire"
        );
    }

    /// Recovery is portal-level, not key-level: the canary key turning out
    /// absent after a transient still means the portal answers again, so the
    /// keys that failed during the wedge get their re-fire.
    #[test]
    fn absent_canary_after_transient_still_fires_notify() {
        let mut sweep = CredentialRecoverySweep::new();
        let transient: Result<String, _> = Err(timeout_error());
        sweep.observe(ProbeOutcome::classify(&transient));
        let absent: Result<String, _> = Err(not_found_error());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&absent)),
            RecoveryAction::FireNotify
        );
    }

    /// Exhausting the fast schedule does not end the sweep: the next
    /// transient begins the reduced lifetime watch — the 2026-12-06
    /// lesson (recovery arrived ~3 minutes after the budget expired, and
    /// the old sweep had already resigned) — and further transients keep
    /// the watch cadence. The sweep slows down; it never disarms on
    /// exhaustion.
    #[test]
    fn fast_schedule_exhaustion_begins_the_lifetime_watch() {
        let mut sweep = CredentialRecoverySweep::new();
        let transient: Result<String, _> = Err(timeout_error());
        for expected in RETRY_DELAYS {
            assert_eq!(
                sweep.observe(ProbeOutcome::classify(&transient)),
                RecoveryAction::ProbeAgain(expected)
            );
        }
        assert!(!sweep.is_watching());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&transient)),
            RecoveryAction::ProbeAgain(LIFETIME_WATCH_DELAY)
        );
        assert!(sweep.is_watching());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&transient)),
            RecoveryAction::ProbeAgain(LIFETIME_WATCH_DELAY),
            "the watch cadence persists across further transients"
        );
    }

    /// Recovery is still recovery no matter how late: a portal that answers
    /// after the watch began fires the credential re-load exactly like a
    /// fast-schedule recovery.
    #[test]
    fn recovery_from_the_watch_fires_notify() {
        let mut sweep = CredentialRecoverySweep::new();
        let transient: Result<String, _> = Err(timeout_error());
        for _ in RETRY_DELAYS {
            sweep.observe(ProbeOutcome::classify(&transient));
        }
        sweep.observe(ProbeOutcome::classify(&transient)); // the watch begins
        assert!(sweep.is_watching());
        let recovered: Result<String, _> = Ok("canary-secret".to_string());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&recovered)),
            RecoveryAction::FireNotify
        );
    }

    /// A re-wedge after recovery re-runs the fast schedule — recovery
    /// resets the budget so the next outage is caught quickly, and the
    /// watch-begins edge does not repeat (the warn fires once per
    /// session).
    #[test]
    fn recovery_resets_the_fast_schedule_for_a_re_wedge() {
        let mut sweep = CredentialRecoverySweep::new();
        let transient: Result<String, _> = Err(timeout_error());
        for _ in RETRY_DELAYS {
            sweep.observe(ProbeOutcome::classify(&transient));
        }
        sweep.observe(ProbeOutcome::classify(&transient)); // the watch begins
        let recovered: Result<String, _> = Ok("canary-secret".to_string());
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&recovered)),
            RecoveryAction::FireNotify
        );
        assert_eq!(
            sweep.observe(ProbeOutcome::classify(&transient)),
            RecoveryAction::ProbeAgain(Duration::from_secs(30)),
            "a re-wedge re-runs the fast schedule, not the watch cadence"
        );
        assert!(
            sweep.is_watching(),
            "the watch persists — the portal has demonstrated it can wedge"
        );
    }

    /// The first transient marks the sweep — the composition root uses this
    /// to log the arming at info and the retries at debug; recovery clears
    /// it, so a re-wedge re-arms the same edge.
    #[test]
    fn awaiting_recovery_flips_on_the_first_transient_and_clears_on_recovery() {
        let mut sweep = CredentialRecoverySweep::new();
        assert!(!sweep.awaiting_recovery());
        let transient: Result<String, _> = Err(timeout_error());
        sweep.observe(ProbeOutcome::classify(&transient));
        assert!(sweep.awaiting_recovery());
        let recovered: Result<String, _> = Ok("canary-secret".to_string());
        sweep.observe(ProbeOutcome::classify(&recovered));
        assert!(!sweep.awaiting_recovery());
    }
}

//! Recovery lifecycle for the durable regulation archive upgrade.
//!
//! The archive upgrade runs once in the deferred startup block. When the
//! credential plane is wedged at boot, `provision_agent` (or the archive
//! open) fails and both regulation sinks stay on `NoopEventSink` for the
//! whole boot — exactly when credential outages need recording. This module
//! is the pure decision core of the retry: it decides whether a recovery
//! signal should re-run the upgrade, counts attempts, and latches success so
//! a later recovery signal never re-provisions.
//!
//! Residual risk, stated plainly: the recorder depends on the credential
//! plane until its retry lands. If the sweep never observes a transient
//! (the portal answers at its first probe) or the failure is not
//! credential-related (for example a malformed `curator.db`), no recovery
//! signal fires and the archive stays unwired for that boot. The startup
//! warning names the condition; a restart after repair is the remedy.

/// What the composition root should do with a recovery signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRetryDecision {
    /// The archive is already wired, or no failed startup armed a retry.
    Idle,
    /// Re-run provision → open → upgrade.
    Retry,
}

/// The retry decision state: whether the archive is wired, whether a failed
/// startup armed the retry, and how many retries have been attempted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegulationArchiveRecovery {
    wired: bool,
    retry_armed: bool,
    attempts: u32,
}

impl Default for RegulationArchiveRecovery {
    fn default() -> Self {
        Self::new()
    }
}

impl RegulationArchiveRecovery {
    pub fn new() -> Self {
        Self {
            wired: false,
            retry_armed: false,
            attempts: 0,
        }
    }

    /// The first-pass upgrade succeeded: never retry.
    pub fn note_startup_wired(&mut self) {
        self.wired = true;
        self.retry_armed = false;
    }

    /// The first-pass upgrade did not land: arm the recovery retry.
    pub fn note_startup_unwired(&mut self) {
        if !self.wired {
            self.retry_armed = true;
        }
    }

    /// Decide whether a recovery signal should re-run the upgrade.
    pub fn on_recovery_signal(&mut self) -> ArchiveRetryDecision {
        if self.wired || !self.retry_armed {
            return ArchiveRetryDecision::Idle;
        }
        self.attempts = self.attempts.saturating_add(1);
        ArchiveRetryDecision::Retry
    }

    /// Record a retry's outcome. Success latches; failure leaves the retry
    /// armed for the next recovery signal.
    pub fn complete_attempt(&mut self, wired: bool) {
        self.wired = wired;
        self.retry_armed = !wired;
    }

    pub fn is_wired(&self) -> bool {
        self.wired
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_startup_never_retries() {
        let mut recovery = RegulationArchiveRecovery::new();
        recovery.note_startup_wired();
        assert_eq!(
            recovery.on_recovery_signal(),
            ArchiveRetryDecision::Idle,
            "a wired archive must not re-provision on recovery signals"
        );
        assert_eq!(recovery.attempts(), 0);
        assert!(recovery.is_wired());
    }

    #[test]
    fn a_signal_before_the_startup_outcome_is_ignored() {
        let mut recovery = RegulationArchiveRecovery::new();
        assert_eq!(
            recovery.on_recovery_signal(),
            ArchiveRetryDecision::Idle,
            "nothing is armed until the startup upgrade reports failure"
        );
    }

    #[test]
    fn failed_startup_retries_on_each_recovery_signal_until_wired() {
        let mut recovery = RegulationArchiveRecovery::new();
        recovery.note_startup_unwired();

        assert_eq!(recovery.on_recovery_signal(), ArchiveRetryDecision::Retry);
        recovery.complete_attempt(false);
        assert_eq!(
            recovery.on_recovery_signal(),
            ArchiveRetryDecision::Retry,
            "a failed retry stays armed for the next recovery signal"
        );
        recovery.complete_attempt(true);
        assert_eq!(
            recovery.on_recovery_signal(),
            ArchiveRetryDecision::Idle,
            "success latches; later signals must not re-provision"
        );
        assert_eq!(recovery.attempts(), 2);
        assert!(recovery.is_wired());
    }
}

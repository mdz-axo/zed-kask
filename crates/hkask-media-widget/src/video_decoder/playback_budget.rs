//! Cooperative playback work budget and permit admission for video decoding.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::DECODE_POLL_INTERVAL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackWork {
    Command,
    Open,
    Seek,

    #[cfg(any(feature = "video", test))]
    PacketRead,
    #[cfg(feature = "video")]
    PacketSend,
    #[cfg(feature = "video")]
    FrameReceive,
    #[cfg(any(feature = "video", test))]
    FrameScale,
    #[cfg(any(feature = "video", test))]
    FrameCopy,
    #[cfg(any(feature = "video", test))]
    AudioResample,
    #[cfg(feature = "video")]
    AudioSampleCopy,
    #[cfg(feature = "video")]
    AudioAppend,
    WorkerSnapshot,
    ForegroundFrame,
    ForegroundEvent,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackBudgetConfig {
    pub cap: u64,
    pub window: Duration,
    pub open_cost: u64,
    pub seek_cost: u64,
}

/// Provisional cooperative scheduling values, not calibrated CPU-time limits.
/// Target-hardware measurements and operator approval are required before these
/// numbers can be treated as a production capacity plan.
impl Default for PlaybackBudgetConfig {
    fn default() -> Self {
        Self {
            cap: 16,
            window: DECODE_POLL_INTERVAL,
            open_cost: 8,
            seek_cost: 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PlaybackBudgetError {
    #[cfg(test)]
    #[error(
        "playback budget requires nonzero cap, window, and command costs, with cap covering open and seek"
    )]
    InvalidConfig,
    #[error("playback command permit was not admitted for the required work")]
    InvalidPermit,
    #[error("playback work budget exhausted; retry after {retry_after:?}")]
    Exhausted { retry_after: Duration },
}

pub(super) type PlaybackClock = dyn Fn() -> Instant + Send + Sync + 'static;

/// Cooperative allowance for application-originated playback operations.
/// External FFmpeg and rodio threads are not metered; this is not a hard CPU-time cap.
pub(crate) struct PlaybackBudget {
    config: PlaybackBudgetConfig,
    clock: std::sync::Arc<PlaybackClock>,
    state: parking_lot::Mutex<PlaybackBudgetState>,
}

struct PlaybackBudgetState {
    window_started: Instant,
    remaining: u64,
}

impl Default for PlaybackBudget {
    fn default() -> Self {
        Self::from_valid_config(PlaybackBudgetConfig::default(), Arc::new(Instant::now))
    }
}

impl PlaybackBudget {
    #[cfg(test)]
    pub(crate) fn new(config: PlaybackBudgetConfig) -> Result<Self, PlaybackBudgetError> {
        Self::with_clock(config, Instant::now)
    }

    #[cfg(test)]
    pub(crate) fn with_clock(
        config: PlaybackBudgetConfig,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Result<Self, PlaybackBudgetError> {
        if config.cap == 0
            || config.window.is_zero()
            || config.open_cost == 0
            || config.seek_cost == 0
            || config.cap < config.open_cost.max(config.seek_cost)
        {
            return Err(PlaybackBudgetError::InvalidConfig);
        }
        Ok(Self::from_valid_config(config, std::sync::Arc::new(clock)))
    }

    fn from_valid_config(
        config: PlaybackBudgetConfig,
        clock: std::sync::Arc<PlaybackClock>,
    ) -> Self {
        let window_started = clock();
        Self {
            state: parking_lot::Mutex::new(PlaybackBudgetState {
                window_started,
                remaining: config.cap,
            }),
            config,
            clock,
        }
    }

    pub(crate) fn now(&self) -> Instant {
        (self.clock)()
    }

    /// Admit one whole command. The private permit proves the charge was paid;
    /// nested open/seek work must carry it instead of bypassing metering.
    pub(crate) fn admit(&self, work: PlaybackWork) -> Result<PlaybackPermit, PlaybackBudgetError> {
        self.charge(work)?;
        Ok(PlaybackPermit {
            admitted: true,
            work,
        })
    }

    pub(crate) fn charge(&self, work: PlaybackWork) -> Result<(), PlaybackBudgetError> {
        let cost = match work {
            PlaybackWork::Open => self.config.open_cost,
            PlaybackWork::Seek => self.config.seek_cost,
            _ => 1,
        };
        let now = (self.clock)();
        let mut state = self.state.lock();
        let elapsed = now.saturating_duration_since(state.window_started);
        let window_nanos = self.config.window.as_nanos();
        let elapsed_nanos = elapsed.as_nanos();

        if elapsed_nanos >= window_nanos {
            let within_window = elapsed_nanos % window_nanos;
            state.window_started = now - nanos_to_duration(within_window);
            state.remaining = self.config.cap;
        }

        if cost > state.remaining {
            let within_window = elapsed_nanos % window_nanos;
            return Err(PlaybackBudgetError::Exhausted {
                retry_after: nanos_to_duration(window_nanos - within_window),
            });
        }
        state.remaining -= cost;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn remaining_for_test(&self) -> u64 {
        self.state.lock().remaining
    }
}

fn nanos_to_duration(nanos: u128) -> Duration {
    Duration::from_nanos(nanos.min(u128::from(u64::MAX)) as u64)
}

/// Proof that one whole command was admitted by `PlaybackBudget::admit`.
/// Private fields prevent callers from manufacturing authorization.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackPermit {
    admitted: bool,
    pub(super) work: PlaybackWork,
}

impl PlaybackPermit {
    pub(crate) fn ensure_admitted(&self) -> Result<(), PlaybackBudgetError> {
        if self.admitted {
            Ok(())
        } else {
            Err(PlaybackBudgetError::InvalidPermit)
        }
    }

    pub(crate) fn ensure_work(&self, work: PlaybackWork) -> Result<(), PlaybackBudgetError> {
        if self.admitted && self.work == work {
            Ok(())
        } else {
            Err(PlaybackBudgetError::InvalidPermit)
        }
    }
}

#[cfg(feature = "video")]
#[derive(Clone, Copy)]
pub(super) enum PlaybackAuthorization<'a> {
    Admitted(&'a PlaybackPermit),
    Metered(&'a PlaybackBudget),
}

#[cfg(feature = "video")]
pub(super) fn charge_inner(
    authorization: PlaybackAuthorization<'_>,
    work: PlaybackWork,
) -> anyhow::Result<Option<Duration>> {
    let result = match authorization {
        PlaybackAuthorization::Admitted(permit) => permit.ensure_admitted(),
        PlaybackAuthorization::Metered(budget) => budget.charge(work),
    };
    match result {
        Ok(()) => Ok(None),
        Err(PlaybackBudgetError::Exhausted { retry_after }) => Ok(Some(retry_after)),
        Err(error) => Err(error.into()),
    }
}

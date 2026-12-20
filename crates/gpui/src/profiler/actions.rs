use std::time::Duration;

use itertools::Itertools;
use scheduler::Instant;

use crate::WindowId;
#[cfg(feature = "profiler")]
use crate::action::Action;

#[doc(hidden)]
#[derive(Clone)]
pub struct ActionStatistics {
    runtime_to_beat: Duration,

    longest_runtimes: heapless::Vec<ActionTiming, 5>,
    running: smallvec::SmallVec<[(WindowId, &'static str, Instant); 4]>,
}

impl std::fmt::Debug for ActionStatistics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionStatistics")
            .field("runtime_to_beat", &self.runtime_to_beat)
            .field("longest_runtimes", &self.longest_runtimes)
            .field(
                "running",
                &self
                    .running
                    .iter()
                    .map(|(_, id, started)| (*id, started.elapsed()))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl std::fmt::Display for ActionStatistics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Actions that blocked the longest\n")?;
        for action in self
            .longest_runtimes(true)
            .sorted_by_key(|action| action.runtime())
            .rev()
        {
            f.write_fmt(format_args!(
                "{:<20} - {}",
                format!("{:?}", action.runtime()), // impl dbg does not support alignment
                action.name
            ))?;
            writeln!(f)?;
        }
        Ok(())
    }
}

impl Default for ActionStatistics {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionStatistics {
    const fn new() -> Self {
        Self {
            // This keeps more calls on the fast path by only tracking
            // problematic polls
            runtime_to_beat: Duration::from_micros(100),
            longest_runtimes: heapless::Vec::new(),
            running: smallvec::SmallVec::new_const(),
        }
    }

    pub fn take(&mut self) -> Self {
        let taken = std::mem::take(self);
        self.running = taken.running.clone();
        taken
    }

    pub fn is_empty(&self) -> bool {
        self.longest_runtimes.is_empty()
    }

    #[cfg(feature = "profiler")]
    pub fn update_running_action(
        &mut self,
        window_id: WindowId,
        action: &'static str,
        started: Instant,
    ) {
        self.running.push((window_id, action, started));
    }
    #[cfg(not(feature = "profiler"))]
    pub fn update_running_action(
        &mut self,
        _window_id: WindowId,
        _action: &'static str,
        _started: Instant,
    ) {
    }

    #[cfg(feature = "profiler")]
    pub fn cancel_running_actions(&mut self, window_id: WindowId) {
        self.running
            .retain(|(running_window, _, _)| *running_window != window_id);
    }

    #[cfg(feature = "profiler")]
    pub fn save_action_timing(&mut self, window_id: WindowId) {
        let now = Instant::now();

        let Some(index) = self
            .running
            .iter()
            .rposition(|(running_window, _, _)| *running_window == window_id)
        else {
            std::hint::cold_path();
            return;
        };
        let (_, action, started) = self.running.remove(index);

        let timing = ActionTiming {
            name: action,
            start: started,
            end: now,
        };

        let runtime = now.duration_since(started);
        if runtime >= self.runtime_to_beat {
            std::hint::cold_path(); // most actions are not the worst, optimize for that

            if self.longest_runtimes.is_full()
                && let Some(to_replace) = self
                    .longest_runtimes
                    .iter_mut()
                    .min_by_key(|action| runtime >= action.runtime())
            {
                *to_replace = timing;
            } else {
                self.longest_runtimes
                    .push(timing)
                    .expect("just checked it is not full");
            };

            self.runtime_to_beat = self
                .longest_runtimes
                .iter()
                .map(|action| action.runtime())
                .min()
                .expect("never empty");
        }
    }
    #[cfg(not(feature = "profiler"))]
    pub fn save_action_timing(&mut self, _window_id: WindowId) {}

    pub fn longest_runtimes(&self, include_running: bool) -> impl Iterator<Item = ActionTiming> {
        self.longest_runtimes.iter().copied().chain(
            self.running
                .iter()
                .copied()
                .filter(move |_| include_running)
                .map(|(_, name, start)| ActionTiming {
                    name,
                    start,
                    end: Instant::now(),
                }),
        )
    }
}

#[doc(hidden)]
/// UNSTABLE only for use in the profiler and zed-reliability
#[derive(Copy, Clone)]
pub struct ActionTiming {
    pub name: &'static str,
    pub start: Instant,
    pub end: Instant,
}

impl core::fmt::Debug for ActionTiming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionTiming")
            .field("name", &self.name)
            .field("runtime", &self.runtime())
            .finish()
    }
}

impl ActionTiming {
    pub fn duration(&self) -> Duration {
        self.end.saturating_duration_since(self.start)
    }
}

impl ActionTiming {
    #[doc(hidden)]
    pub fn runtime(&self) -> Duration {
        self.end - self.start
    }
}

// The profiler is careful to never block when the lock is held, therefore a
// spinlock is optimal.
#[cfg(feature = "profiler")]
static ACTION_STATISTICS: spin::Mutex<ActionStatistics> =
    const { spin::Mutex::new(ActionStatistics::new()) };

#[cfg(all(test, feature = "profiler"))]
mod tests {
    use super::*;

    fn timing_named(stats: &ActionStatistics, name: &str) -> Option<ActionTiming> {
        stats
            .longest_runtimes(false)
            .find(|timing| timing.name == name)
    }

    #[test]
    fn nested_actions_on_one_window_keep_their_own_start_times() {
        let now = Instant::now();
        let outer_start = now - Duration::from_millis(20);
        let inner_start = now - Duration::from_millis(10);
        let window_id = WindowId::from(1);
        let mut stats = ActionStatistics::new();

        stats.update_running_action(window_id, "outer", outer_start);
        stats.update_running_action(window_id, "inner", inner_start);
        stats.save_action_timing(window_id);

        let inner = timing_named(&stats, "inner").expect("inner timing");
        assert_eq!(inner.start, inner_start);
        assert!(timing_named(&stats, "outer").is_none());

        stats.save_action_timing(window_id);
        let outer = timing_named(&stats, "outer").expect("outer timing");
        assert_eq!(outer.start, outer_start);
    }

    #[test]
    fn interleaved_actions_on_different_windows_keep_their_own_start_times() {
        let now = Instant::now();
        let first_start = now - Duration::from_millis(30);
        let second_start = now - Duration::from_millis(40);
        let first_window = WindowId::from(1);
        let second_window = WindowId::from(2);
        let mut stats = ActionStatistics::new();
        stats.runtime_to_beat = Duration::ZERO;

        stats.update_running_action(first_window, "first", first_start);
        stats.update_running_action(second_window, "second", second_start);
        stats.save_action_timing(first_window);
        stats.save_action_timing(second_window);

        let first = timing_named(&stats, "first").expect("first timing");
        let second = timing_named(&stats, "second").expect("second timing");
        assert_eq!(first.start, first_start);
        assert_eq!(second.start, second_start);
    }

    #[test]
    fn cancelled_window_drops_only_its_in_flight_actions() {
        let now = Instant::now();
        let started = now - Duration::from_millis(10);
        let first_window = WindowId::from(1);
        let second_window = WindowId::from(2);
        let mut stats = ActionStatistics::new();
        stats.update_running_action(first_window, "first", started);
        stats.update_running_action(second_window, "second", started);

        stats.cancel_running_actions(first_window);

        assert_eq!(stats.running.len(), 1);
        assert_eq!(stats.running[0].0, second_window);
    }

    #[test]
    fn take_preserves_in_flight_actions_in_both_statistics() {
        let now = Instant::now();
        let started = now - Duration::from_millis(10);
        let window_id = WindowId::from(1);
        let mut stats = ActionStatistics::new();
        stats.update_running_action(window_id, "in_flight", started);

        let mut taken = stats.take();
        assert_eq!(stats.running.len(), 1);
        assert_eq!(taken.running.len(), 1);

        stats.save_action_timing(window_id);
        taken.save_action_timing(window_id);
        assert!(timing_named(&stats, "in_flight").is_some());
        assert!(timing_named(&taken, "in_flight").is_some());
    }
}

#[doc(hidden)]
#[cfg(feature = "profiler")]
pub(crate) fn update_running_action(
    window_id: WindowId,
    action: &(dyn Action + 'static),
    cx: &mut crate::App,
) -> &'static str {
    let now = Instant::now();
    let action = action.type_id();
    let action = cx.actions.try_resolve_action(&action).unwrap_or("un-named");
    ACTION_STATISTICS
        .lock()
        .update_running_action(window_id, action, now);
    action
}

#[doc(hidden)]
#[cfg(feature = "profiler")]
pub(crate) fn save_action_timing(window_id: WindowId) {
    ACTION_STATISTICS.lock().save_action_timing(window_id);
}

#[doc(hidden)]
#[cfg(feature = "profiler")]
pub(crate) fn cancel_action_timings(window_id: WindowId) {
    ACTION_STATISTICS.lock().cancel_running_actions(window_id);
}

#[doc(hidden)]
#[cfg(feature = "profiler")]
pub fn take_action_stats() -> ActionStatistics {
    ACTION_STATISTICS.lock().take()
}

#[doc(hidden)]
#[cfg(not(feature = "profiler"))]
pub fn take_action_stats() -> ActionStatistics {
    ActionStatistics::default()
}

---
title: "Cooperative Media Playback Budget and Timeline"
audience: [architects, developers, agents]
last_updated: 2026-12-21
version: "0.1.1"
status: "Active"
domain: "Media playback"
mds_categories: [domain, composition, trust, lifecycle]
---

# Cooperative Media Playback Budget and Timeline

## Decision

Use **Option A**: one cooperative, resumable work allowance per `MediaWidget`, shared by standalone audio, video decode, replacement players, the worker, and foreground delivery. This is an application-level operation budget, not an OS-enforced CPU-time limit. FFmpeg and rodio threads outside the instrumented boundaries are not metered.

`PlaybackPermit` binds admission to `PlaybackWork`. Open and seek are admitted once as whole commands and their nested work carries that permit. Other transport is `Command`; packet I/O, frame receive/scale/copy, audio resample/flush/copy/append, worker publication, and foreground frame/event delivery are charged at their actual operation boundaries. There is no umbrella worker-tick charge and no second charge for nested work. If a stale generic Play reaches a finished worker, the reset is a distinct operation and requires its own `Seek` admission before any reset work; exhaustion requeues that Play instead of emitting failure.

Exhaustion returns a retry duration and preserves the current command or resume state. It is backpressure, not playback failure. FIFO command order and resumable packet/sample/event state survive refill. `LatestFrameMailbox` intentionally coalesces an unconsumed older frame to the newest frame when the foreground is slow; that explicit latest-frame policy is separate from retry duplication. Lifecycle suspend and shutdown may stop or cancel output without admission; they perform no decode, seek, resample, or publication work. Operator suspension also fences the old generation, while budget suspension retains resumable work.

A visible widget with a fresh render heartbeat applies delivery backpressure: the worker waits for the current frame to be consumed before decoding or publishing another. Each wait arms a bounded `DECODE_POLL_INTERVAL` retry, newer paid commands cannot overtake the older publication, and the worker never enters an unbounded receive with pending work. Direct player use and stale or suspended heartbeats retain latest-frame coalescing, so a stalled foreground can still catch up to the newest presentation. Idle `Decoded(None)` ticks neither charge `WorkerSnapshot` nor publish a mailbox update; real frames and the terminal `Finished` notification still publish. Terminal completion is recorded per generation and rearmed by restart. Play, Pause, and Restart emit an internal sequence-numbered transport acknowledgement; once drained, an older frame or `Completed` snapshot cannot remain the foreground's final transport state. Outstanding acknowledgements keep foreground polling alive until they drain or their generation is fenced. Terminal transport outcomes acknowledge once; delayed failures do not erase newer pending acknowledgements, and disconnect clears them. Frame payloads and transport snapshots use separate sequence cursors, so fencing an older snapshot never discards its payload. Acknowledgements add no public event or duplicate worker charge; foreground delivery retains its normal `ForegroundEvent` charge.

## One governing timeline

Audio and video use one `MediaTimeline`: anchored media time plus elapsed monotonic time at the current rate, rebased before transitions. Independent wall/audio candidates, clamping, catch-up debt, and correction clocks are removed.

Both streams share one raw timestamp origin chosen at open: the minimum known stream origin, the video origin when audio is absent, or raw zero when a required origin is unknown. NOPTS therefore never becomes a late post-seek origin. Open anchors playback at the first presented video frame; audio before that anchor is intentionally excluded. Initial and midstream gaps at or after the anchor are represented by resumable silence, and overlapping audio is trimmed rather than allowed to extend the timeline. Delayed audio cannot play early.

Playing rate changes wait for the current output queue to drain instead of seeking across a live rodio chunk. The pending rate carries its original permit and is applied at the empty-queue boundary. Paused and deterministic virtual-output paths may rebase immediately. Queue length and cursor position are accepted only as a stable pair; an unstable observation freezes the current timeline rather than introducing wall-clock catch-up.

The sync invariant is **no independent drift**, not zero physical latency. Residual presentation difference is bounded by the fixture frame interval plus measured output-queue delay. Speaker/device latency remains unmeasured and must not be claimed as zero.

## Consequences

- Cooperative exhaustion can reduce decode or delivery throughput; it must not drop, reorder, or duplicate resumable work. Fresh-visible backpressure preserves every publication in order. Latest-frame mailbox coalescing remains the explicit exception only for direct player use or a stale/suspended foreground heartbeat.
- Whole-command open/seek admission is coarser than incremental admission. If measurements show that it causes unacceptable stalls, replace it with resumable open/seek state machines rather than adding a bypass.
- A foreground-priority reserve was considered and removed: priority must not create a second allowance or starve one-unit worker windows.
- Current defaults—16 units per 4 ms, open 8, seek 4, other work 1—are **provisional scheduling values, not calibrated production capacities**.

## Alternatives

- OS CPU bandwidth controls (cgroups or equivalent) would be a separate systems task and would not provide resumable media semantics.
- Independent audio and wall clocks were rejected because they can drift and require another correction layer.
- Fully incremental open/seek state machines remain an alternative if whole-command admission is too coarse; they are not silently approximated by an unmarked `Authorized` path.
- Another A/V correction loop was rejected in favor of one timeline and truthful timestamp/sample accounting.

## Removed legacy paths

The strangler phase deleted the independent position/wall-debt/tail clocks, umbrella `WorkerTick` charging, blocking retry sleeps, independent stream origins and late NOPTS fallback, the single best-frame slot, duplicate audio-seek wrappers, the unused direct stop wrapper, idle snapshot publications, and the proposed foreground reserve. Due frames now use an ordered ready queue with discard-before-target on reset. Obsolete tests and comments were removed or rewritten with the replacement behavior; this was not an additions-only change.

## Calibration required before production values

Measure operation-cost distributions on the target hardware for open, seek, packet I/O, frame receive/scale/copy, audio resample/copy/append, publication, and foreground delivery. Measure output-queue delay and physical output latency separately on the actual audio device. Select cap, window, and command costs from those distributions with operator approval, then repeat default and no-default-feature tests plus starvation/refill tests on that target. Do not present the current numbers as evidence-based limits.

## References

- FFmpeg ffplay clock anchoring and rate rebasing: <https://raw.githubusercontent.com/FFmpeg/FFmpeg/master/fftools/ffplay.c>
- Chromium `TimeDeltaInterpolator`: <https://chromium.googlesource.com/chromium/src/+/HEAD/media/base/time_delta_interpolator.cc>
- Chromium `FakeAudioWorker` output pacing: <https://chromium.googlesource.com/chromium/src/+/HEAD/media/base/fake_audio_worker.cc>
- GStreamer running time versus stream time: <https://gstreamer.freedesktop.org/documentation/additional/design/synchronisation.html>
- Rust API Guidelines checklist: <https://rust-lang.github.io/api-guidelines/checklist.html>
- Diataxis documentation framework: <https://diataxis.fr/>
- Nygard, *Release It!*, 2nd ed., integration timeouts and bounded retries: <https://pragprog.com/titles/mnee2/release-it-second-edition/>

Clock research runs: `59404b9896f029c1` and `c543cfe94f1108a7`. Private permit fields, explicit `Result` boundaries, feature-gated implementation details, and rustdoc on retry/suspension semantics follow the Rust API guidance above; no new public settings or blanket `allow(dead_code)` were added.

## Delivery verification

`cargo bench -p hkask-media-benchmarks --bench playback` covers visible and cached players at 1, 8, and 32 instances. Its ready-wait loop refreshes `mark_visible` so the visibility watchdog does not suspend fixtures before their poster arrives; cached mode still suspends after the widgets leave the render tree. This is a delivery and lifecycle check, not a CPU-time measurement or proof of physical output synchronization. Hardware performance counters and physical speaker/frame latency remain unmeasured on the current machine.

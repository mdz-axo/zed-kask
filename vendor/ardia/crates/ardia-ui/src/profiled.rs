use std::cell::RefCell;
use std::rc::Rc;

use ardia_profile::{FrameSlot, InputKind, InputLatency, PresentedFrame, WindowFrames};
use gpui::{
    AnyElement, App, Bounds, DispatchPhase, Element, GlobalElementId, InputLatencyKind,
    InputLatencySample, InspectorElementId, IntoElement, LayoutId, MouseDownEvent, Pixels,
    ScrollEvent, Window, WindowFrameTiming,
};

pub struct ProfiledRoot {
    slot: FrameSlot,
    child: AnyElement,
}

pub fn profiled_root(slot: FrameSlot, child: impl IntoElement) -> ProfiledRoot {
    let child = child.into_any_element();
    ardia_profile::strict::frame_began();
    ProfiledRoot { slot, child }
}

pub fn presented_frame(timing: &WindowFrameTiming) -> PresentedFrame {
    PresentedFrame {
        draw_start: timing.draw_start,
        layout_start: timing.layout_start,
        layout: timing.phases.request_layout,
        prepaint: timing.phases.prepaint,
        paint: timing.phases.paint,
        draw_end: timing.draw_end,
        submitted_at: timing.submitted_at,
        target_presented_at: timing.target_presented_at,
    }
}

pub fn input_kind(kind: InputLatencyKind) -> InputKind {
    match kind {
        InputLatencyKind::Scroll => InputKind::Scroll,
        InputLatencyKind::Momentum => InputKind::Momentum,
        InputLatencyKind::Magnify => InputKind::Magnify,
    }
}

pub fn input_latency(sample: &InputLatencySample) -> InputLatency {
    InputLatency {
        kind: input_kind(sample.kind),
        event_time: sample.event_time,
        presented_time: sample.presented_time,
        late: sample.late,
    }
}

pub fn watch_window(slot: FrameSlot, window: &Window, cx: &App) {
    if !ardia_profile::ENABLED {
        return;
    }
    let id = window.window_handle().window_id().as_u64();
    watch_window_with(
        Rc::new(RefCell::new(WindowFrames::new(slot, id))),
        window,
        cx,
    );
}

fn watch_window_with(frames: Rc<RefCell<WindowFrames>>, window: &Window, cx: &App) {
    let slot = frames.borrow().slot();
    window
        .on_frame_presented(move |timing, _, _| {
            let frame = presented_frame(timing);
            if crate::sidebar::drag::lifted_anywhere() {
                ardia_profile::record(ardia_profile::Span::SidebarDragFrame, frame.draw());
            }
            if let Ok(mut frames) = frames.try_borrow_mut() {
                frames.presented(&frame);
            }
        })
        .detach();
    window
        .on_input_latency(cx, move |sample, _, _| {
            ardia_profile::record_input_latency(slot, &input_latency(sample));
        })
        .detach();
}

fn listen<const SLOT: u8>(window: &mut Window) {
    window.on_mouse_event(
        |_: &MouseDownEvent, phase: DispatchPhase, window: &mut Window, _| {
            if phase.capture()
                && let Some(slot) = FrameSlot::from_index(SLOT as usize)
            {
                ardia_profile::note_input(slot, window.window_handle().window_id().as_u64());
            }
        },
    );
    window.on_mouse_event(
        |_: &ScrollEvent, phase: DispatchPhase, window: &mut Window, _| {
            if phase.capture()
                && let Some(slot) = FrameSlot::from_index(SLOT as usize)
            {
                ardia_profile::note_input(slot, window.window_handle().window_id().as_u64());
            }
        },
    );
}

fn listen_for(slot: FrameSlot, window: &mut Window) {
    match slot {
        FrameSlot::Main => listen::<{ FrameSlot::Main as u8 }>(window),
        FrameSlot::Settings => listen::<{ FrameSlot::Settings as u8 }>(window),
        FrameSlot::Onboarding => listen::<{ FrameSlot::Onboarding as u8 }>(window),
        FrameSlot::Little => listen::<{ FrameSlot::Little as u8 }>(window),
    }
}

impl Element for ProfiledRoot {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if ardia_profile::ENABLED {
            listen_for(self.slot, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, DrawPhases, Render, TestAppContext, div};

    use super::*;

    #[test]
    fn a_presented_frame_keeps_gpui_phases_and_hand_off() {
        let draw_start = Instant::now();
        let layout_start = draw_start + Duration::from_micros(150);
        let timing = WindowFrameTiming {
            draw_start,
            layout_start,
            phases: DrawPhases {
                request_layout: Duration::from_millis(2),
                prepaint: Duration::from_millis(3),
                paint: Duration::from_millis(1),
            },
            draw_end: layout_start + Duration::from_millis(6),
            submitted_at: layout_start + Duration::from_millis(9),
            target_presented_at: Some(layout_start + Duration::from_millis(16)),
        };
        let frame = presented_frame(&timing);
        assert_eq!(frame.layout, Duration::from_millis(2));
        assert_eq!(
            frame.prepaint_start(),
            layout_start + Duration::from_millis(2)
        );
        assert_eq!(frame.paint_start(), layout_start + Duration::from_millis(5));
        assert_eq!(frame.draw(), Duration::from_micros(6_150));
        assert_eq!(frame.handoff(), Duration::from_millis(3));
        assert_eq!(frame.total(), Duration::from_micros(9_150));
        assert_eq!(frame.target_presented_at, timing.target_presented_at);
        assert!(!frame.late());
    }

    #[test]
    fn input_samples_keep_their_kind_latency_and_lateness() {
        let event_time = Instant::now();
        for (kind, expected) in [
            (InputLatencyKind::Scroll, InputKind::Scroll),
            (InputLatencyKind::Momentum, InputKind::Momentum),
            (InputLatencyKind::Magnify, InputKind::Magnify),
        ] {
            let sample = InputLatencySample {
                kind,
                event_time,
                received_time: event_time + Duration::from_millis(1),
                frame_start: event_time + Duration::from_millis(3),
                target_presented_time: Some(event_time + Duration::from_millis(16)),
                presented_time: event_time + Duration::from_millis(18),
                late: Some(true),
            };
            let mapped = input_latency(&sample);
            assert_eq!(mapped.kind, expected);
            assert_eq!(mapped.latency(), sample.latency());
            assert_eq!(mapped.late, Some(true));
        }
    }

    struct Plain;

    impl Render for Plain {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            profiled_root(FrameSlot::Settings, div())
        }
    }

    #[gpui::test]
    fn a_window_is_watched_once_and_lets_go_when_it_closes(cx: &mut TestAppContext) {
        let frames = Rc::new(RefCell::new(WindowFrames::new(FrameSlot::Settings, 1)));
        let watched = frames.clone();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), move |window, cx| {
                watch_window_with(watched, window, cx);
                cx.new(|_| Plain)
            })
            .expect("a test window")
        });
        cx.run_until_parked();
        assert_eq!(Rc::strong_count(&frames), 2, "one subscription holds it");
        window
            .update(cx, |_, window, _| window.remove_window())
            .expect("the window is open");
        cx.run_until_parked();
        assert_eq!(
            Rc::strong_count(&frames),
            1,
            "closing the window drops its frame hook"
        );
    }
}

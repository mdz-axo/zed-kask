use super::*;
use gpui::{TestAppContext, px, size};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/test_data/playback-opus.mp4");

/// Host view: fills the window so the widget under test gets a definite
/// size to lay out against (as the viewer pane does in production).
struct WidgetHost {
    widget: Entity<MediaWidget>,
}

impl gpui::Render for WidgetHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.widget.clone())
    }
}

/// The panel transcript row's host (operator report 2026-11-06): the
/// sub-surface's bounded player row is a 140px flex row with min_w_0
/// and overflow_hidden, the widget as its direct child —
/// media_viewer.rs `render_workspace_header_item` (item 0 of the
/// workspace list). Mirrors the production row construction exactly:
/// the widget root resolves the row's height fine; the shipped defect
/// was the img INSIDE the video area — img.rs injects the frame's
/// intrinsic aspect ratio into the style whenever none is set, and
/// that width-derived height overrode the img's height percentage —
/// so a 16:9 frame laid out ~450px tall inside the ~100px area and
/// overflow_hidden clipped the row to its top third, with the
/// transport clipped past the row's bottom.
struct TranscriptRowHost {
    widget: Entity<MediaWidget>,
}

impl gpui::Render for TranscriptRowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(140.))
            .flex()
            .min_w_0()
            .overflow_hidden()
            .child(self.widget.clone())
    }
}

/// The transcript row pin (2026-11-06 operator report): inside the
/// panel's 140px player row, the decoded frame AND the transport must
/// both lay out INSIDE the row. The shipped bug showed the top third
/// of the image with the transport clipped past the row's bottom —
/// so the transcript surface carried no visible play controls at all.
/// Hermetic: a 16:9 frame injected directly, no decoder, no fixture.
#[gpui::test]
fn transcript_row_fits_frame_and_transport(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);

    let (_, cx) = cx.add_window_view(|_window, cx| {
        let widget = hermetic_video_widget(Some((1920, 1080)), cx);
        TranscriptRowHost { widget }
    });
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();

    let frame_bounds = cx
        .debug_bounds("media-video-frame")
        .expect("video frame laid out with debug bounds");
    let transport_bounds = cx
        .debug_bounds("media-transport")
        .expect("transport laid out with debug bounds");
    assert!(
        frame_bounds.bottom() <= px(141.),
        "the frame must fit the 140px transcript row, got bottom {:?}",
        frame_bounds.bottom()
    );
    assert!(
        transport_bounds.bottom() <= px(141.),
        "the transport must stay inside the 140px row, got bottom {:?}",
        transport_bounds.bottom()
    );
}

/// Layout ground truth: the video area's laid-out bounds must respond to
/// the window size. This is the property that was FALSE in both shipped
/// broken versions (scroll-wrapper collapse: constant ~120px; fraction-
/// width img: constant natural 480px) while every unit test passed —
/// the assertions here read GPUI's actual laid-out pixel bounds, not the
/// element tree I wrote.
#[gpui::test]
fn video_area_scales_with_window_size(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);
    let body = format!(r#"{{"kind":"video","src":"{FIXTURE}"}}"#);

    let (_, cx) = cx.add_window_view(|window, cx| {
        let widget =
            crate::create_media_widget(&body, window, cx).expect("video block renders a widget");
        WidgetHost { widget }
    });
    // add_window_view opens maximized — resize to the measurement size
    // before reading bounds.
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();

    let short_bounds = cx
        .debug_bounds("media-video-area")
        .expect("video area laid out with debug bounds");

    // Simulate the operator resizing the window taller.
    cx.simulate_resize(size(px(800.), px(900.)));
    cx.run_until_parked();

    let tall_bounds = cx
        .debug_bounds("media-video-area")
        .expect("video area laid out with debug bounds after resize");

    // Width fills the window (minus the container's 1px borders).
    assert!(
        short_bounds.size.width > px(700.),
        "video area must fill the window width, got {:?}",
        short_bounds.size.width
    );
    // The discriminating property: height tracks the window height
    // exactly — flex_1 absorbs the entire 300px resize delta.
    assert_eq!(
        tall_bounds.size.height - short_bounds.size.height,
        px(300.),
        "video area height must scale with window height: {:?} at 600px vs {:?} at 900px",
        short_bounds.size.height,
        tall_bounds.size.height
    );
    assert!(
        short_bounds.size.height > px(400.),
        "video area must fill most of a 600px window, got {:?}",
        short_bounds.size.height
    );
}

/// A decoded ultra-wide (21:9) frame must not re-inflate the layout:
/// gpui's `img` injects the frame's intrinsic aspect ratio into the
/// img style (`img.rs` request_layout), so this probe pins that the
/// frame element's laid-out bounds still derive from the video area's
/// bounds — never from the frame's natural 2560px width. Hermetic: the
/// frame is injected directly (no decoder, no fixture file).
#[gpui::test]
fn wide_frame_fits_narrow_host(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);
    let body = r#"{"kind":"video","src":"/hermetic/probe.mp4"}"#;
    let block = MediaBlockBody::parse(body).expect("valid media block");
    let media_ref = block.to_media_ref().expect("video media ref");

    let (_, cx) = cx.add_window_view(|_window, cx| {
        // with_storage initializes the video player + transport WITHOUT
        // loading from disk — no error state — and the synthetic frame
        // below stands in for the decoder's output.
        let widget = cx.new(|cx| {
            let mut widget = MediaWidget::with_storage(
                media_ref.clone(),
                Arc::new(PathMediaStorage::default()),
                cx,
            );
            let buffer = image::ImageBuffer::from_pixel(2560, 1080, image::Rgba([16, 16, 16, 255]));
            let frame = image::Frame::new(buffer);
            widget.current_frame = Some(Arc::new(RenderImage::new(SmallVec::from_elem(frame, 1))));
            widget
        });
        WidgetHost { widget }
    });
    // A narrow host: 320px wide — far narrower than the frame's natural
    // 2560px width.
    cx.simulate_resize(size(px(320.), px(240.)));
    cx.run_until_parked();

    let video_bounds = cx
        .debug_bounds("media-video-area")
        .expect("video area laid out with debug bounds");
    let frame_bounds = cx
        .debug_bounds("media-video-frame")
        .expect("video frame laid out with debug bounds");
    assert!(
        video_bounds.right() <= px(320.) + px(1.),
        "video area must fit the 320px host: right {:?}",
        video_bounds.right()
    );
    assert!(
        frame_bounds.size.width <= video_bounds.size.width + px(1.)
            && frame_bounds.right() <= video_bounds.right() + px(1.),
        "the 21:9 frame element must derive its width from the video area \
         (contain-fit), not its natural 2560px width: frame {frame_bounds:?} vs \
         video area {video_bounds:?}"
    );
}

/// The content-flow embedding contract host (block_renderer's wrapper):
/// a scroll container gives its content INDEFINITE height (rows are
/// content-sized, the viewport scrolls) — the chat's contract, where a
/// bare auto div would instead be stretched by the window and measure
/// definite-pane semantics. block_renderer holds the player open with
/// min_h(240) (hkask_viz_core.rs:383); the widget survives on
/// content-driven sizing alone (the frame's aspect derivation).
struct FlowHost {
    widget: Entity<MediaWidget>,
}

impl gpui::Render for FlowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // The chat's content-flow contract: a scroll container gives its
        // content INDEFINITE height (rows are content-sized, the viewport
        // scrolls) — the first probe draft used a bare `div().w_full()`
        // root, which the window stretched to a definite 600px and
        // measured definite-pane semantics instead. block_renderer's
        // wrapper holds the player open with min_h(240)
        // (hkask_viz_core.rs:383).
        div()
            .id("media-flow-host-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .child(div().size_full().min_h(px(240.)).child(self.widget.clone())),
            )
    }
}

/// A hermetic video widget: `with_storage` initializes the player +
/// transport without touching disk; `frame` optionally injects a
/// synthetic decoded frame (the decoder output's stand-in).
fn hermetic_video_widget(frame: Option<(u32, u32)>, cx: &mut App) -> Entity<MediaWidget> {
    let body = r#"{"kind":"video","src":"/hermetic/probe.mp4"}"#;
    let block = MediaBlockBody::parse(body).expect("valid media block");
    let media_ref = block.to_media_ref().expect("video media ref");
    cx.new(|cx| {
        let mut widget =
            MediaWidget::with_storage(media_ref, Arc::new(PathMediaStorage::default()), cx);
        if let Some((width, height)) = frame {
            let buffer =
                image::ImageBuffer::from_pixel(width, height, image::Rgba([16, 16, 16, 255]));
            let frame = image::Frame::new(buffer);
            widget.current_frame = Some(Arc::new(RenderImage::new(SmallVec::from_elem(frame, 1))));
        }
        widget
    })
}

/// THE operator-defect pin (2026-11-04): the workspace player lost its
/// transport — play/stop buttons and the seek slider — because the
/// video area's 120px min-height floor pushed the transport row past
/// the pane's clipped bottom (pre-fix measurement at a 56px host:
/// transport laid out at y=125..159, fully outside the box, while the
/// same shared widget kept its slider in the chat flow). The floor is
/// gone; the invariant: the transport stays INSIDE the player box at
/// every definite host height, at its natural height, and the video
/// area yields to it rather than pushing it out.
#[gpui::test]
fn transport_stays_visible_at_every_host_height(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);
    let (_, cx) = cx.add_window_view(|_window, cx| {
        let widget = hermetic_video_widget(Some((320, 180)), cx);
        WidgetHost { widget }
    });
    for host_height in [px(240.), px(150.), px(56.)] {
        cx.simulate_resize(size(px(320.), host_height));
        cx.run_until_parked();
        let video_area = cx
            .debug_bounds("media-video-area")
            .expect("video area lays out");
        let transport = cx
            .debug_bounds("media-transport")
            .expect("transport lays out");
        let widget_bounds = cx.debug_bounds("media-widget").expect("widget lays out");
        assert!(
            transport.bottom() <= widget_bounds.bottom() + px(1.),
            "the transport (play/stop + seek slider) must stay inside the \
             player box at host height {host_height:?}: transport {transport:?} \
             vs widget {widget_bounds:?}"
        );
        assert!(
            transport.size.height >= px(24.),
            "the transport row must render at its natural height, never \
             crushed ({host_height:?}): {transport:?}"
        );
        assert!(
            transport.top() >= video_area.bottom() - px(1.),
            "the video area yields to the transport — the transport sits \
             below it, never displaced by it ({host_height:?}): video \
             {video_area:?} transport {transport:?}"
        );
    }

    // The floor's absence IS the fix: at the shortest host the video
    // area yields to 16px (pre-fix it held 120px and pushed the
    // transport 103px past the box).
    cx.simulate_resize(size(px(320.), px(56.)));
    cx.run_until_parked();
    let video_area = cx
        .debug_bounds("media-video-area")
        .expect("video area lays out at the shortest host");
    assert!(
        video_area.size.height < px(20.),
        "the video area must yield below its former 120px floor at short \
         hosts — it no longer floors: {video_area:?}"
    );
}

/// The legitimate-case pin for the floor removal: the content-flow
/// embedding must keep a DECODED video usable without the removed floor
/// — gpui's img aspect derivation against the definite flow width holds
/// the video open (measured 798x449 for a 320x180 frame at an 800px
/// window: width x 9/16).
#[gpui::test]
fn flow_embedding_keeps_decoded_video_open(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);
    let (_, cx) = cx.add_window_view(|_window, cx| {
        let widget = hermetic_video_widget(Some((320, 180)), cx);
        FlowHost { widget }
    });
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    let video_area = cx
        .debug_bounds("media-video-area")
        .expect("video area lays out in flow");
    assert!(
        (px(440.)..px(460.)).contains(&video_area.size.height),
        "the decoded frame's aspect derivation must hold the flow video \
         open (798px width x 9/16 for a 320x180 frame): {video_area:?}"
    );
}

/// The pre-decode placeholder in flow is the floor removal's only cost:
/// it shrinks to its text height instead of 120px, but never collapses
/// the player to zero, and the transport stays inside the
/// content-sized widget.
#[gpui::test]
fn flow_placeholder_does_not_collapse_the_player(cx: &mut TestAppContext) {
    init_layout_test_globals(cx);
    let (_, cx) = cx.add_window_view(|_window, cx| {
        let widget = hermetic_video_widget(None, cx);
        FlowHost { widget }
    });
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    let video_area = cx
        .debug_bounds("media-video-area")
        .expect("video area lays out in flow");
    let transport = cx
        .debug_bounds("media-transport")
        .expect("transport lays out in flow");
    let widget_bounds = cx
        .debug_bounds("media-widget")
        .expect("widget lays out in flow");
    assert!(
        (px(10.)..px(100.)).contains(&video_area.size.height),
        "the placeholder video area is text-sized — never collapsed to \
         zero, never floored back at 120px: {video_area:?}"
    );
    assert!(
        transport.bottom() <= widget_bounds.bottom() + px(1.),
        "the transport must stay inside the content-sized flow player: \
         {transport:?} vs {widget_bounds:?}"
    );
}

/// The theme/settings globals the widget's render reads — shared by
/// this module's layout tests.
fn init_layout_test_globals(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
}

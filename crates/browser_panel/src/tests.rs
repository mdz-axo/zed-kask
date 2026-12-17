//! Browser panel tests: the fixture route, the wiring pins, and one exercise of
//! the real pane against the real engine in GPUI's test context.
//!
//! The engine scenario is a single test on purpose: GTK is initialized once per
//! process and must be used from one thread, and every test runs on its own
//! thread. Its scenarios are ports of Ardia's focus contract (`9bba5d7d`,
//! `page_focus_chrome_press.rs`): the shown page starts with the keyboard, a
//! press on inert chrome does not take it away, and handing focus back is
//! explicit and lands on the editor.

#[cfg(target_os = "linux")]
mod linux_tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use editor::Editor;
    use fs::FakeFs;
    use gpui::{
        AppContext, Entity, Modifiers, MouseButton, Pixels, Point, RenderImage, ScrollDelta,
        ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext, point, px,
    };
    use project::Project;
    use workspace::MultiWorkspace;

    use crate::{BrowserPanel, FocusEditor, Toggle, fixtures, linux};

    /// Real time the web process gets to load and paint before the test gives up.
    const ENGINE_BUDGET: Duration = Duration::from_secs(20);

    /// The viewport the page is opened at (`linux::INITIAL_VIEWPORT`).
    const INITIAL: (f32, f32) = (1024.0, 768.0);

    /// Page coordinates of the link to the second bundled page.
    const LINK: Point<Pixels> = point(px(60.0), px(94.0));

    /// Page coordinates inside the first page's text field.
    const FIELD: Point<Pixels> = point(px(200.0), px(148.0));

    /// Device pixels per logical pixel, for a frame painted at `viewport`
    /// logical pixels wide. The first frame is painted at the opening viewport;
    /// later frames at the pane's body size.
    fn scale(frame: &RenderImage, viewport: f32) -> f32 {
        frame.size(0).width.0 as f32 / viewport
    }

    /// The frame's pixel at page coordinates `(x, y)`, as the engine wrote it:
    /// B, G, R, A — the order GPUI's `RenderImage` expects.
    fn pixel(frame: &RenderImage, scale: f32, x: usize, y: usize) -> [u8; 4] {
        let x = (x as f32 * scale) as usize;
        let y = (y as f32 * scale) as usize;
        let width = frame.size(0).width.0 as usize;
        let bytes = frame.as_bytes(0).expect("frame bytes");
        let index = (y * width + x) * 4;
        bytes[index..index + 4].try_into().expect("a BGRA pixel")
    }

    fn banner(frame: &RenderImage, scale: f32) -> [u8; 4] {
        pixel(frame, scale, 20, 20)
    }

    fn is_red(pixel: [u8; 4]) -> bool {
        pixel[2] > 180 && pixel[0] < 80 && pixel[1] < 80
    }

    fn is_green(pixel: [u8; 4]) -> bool {
        pixel[1] > 140 && pixel[0] < 80 && pixel[2] < 80
    }

    fn is_dark(frame: &RenderImage, scale: f32, x: usize, y: usize) -> bool {
        let pixel = pixel(frame, scale, x, y);
        pixel[0] < 100 && pixel[1] < 100 && pixel[2] < 100
    }

    /// Dark (text) pixels inside the field's interior, in page coordinates.
    fn dark_pixels_in_field(frame: &RenderImage, scale: f32) -> usize {
        (136..160)
            .flat_map(|y| (114..398).map(move |x| (x, y)))
            .filter(|(x, y)| is_dark(frame, scale, *x, *y))
            .count()
    }

    /// Advance the panel's engine tick and give the web process real time
    /// until `ready` holds or the budget runs out.
    fn pump_until(
        cx: &mut VisualTestContext,
        mut ready: impl FnMut(&mut VisualTestContext) -> bool,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < ENGINE_BUDGET {
            cx.executor().advance_clock(linux::TICK);
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(4));
            if ready(cx) {
                return true;
            }
        }
        false
    }

    fn click(cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    fn current_frame(
        panel: &Entity<BrowserPanel>,
        cx: &mut VisualTestContext,
    ) -> Option<Arc<RenderImage>> {
        panel.read_with(cx, |panel, _| panel.frame().cloned())
    }

    /// Wait for a frame painted at the pane's current body size.
    fn pump_until_body_sized_frame(
        panel: &Entity<BrowserPanel>,
        cx: &mut VisualTestContext,
        device_scale: f32,
    ) -> Option<Arc<RenderImage>> {
        pump_until(cx, |cx| {
            let body = panel.read_with(cx, |panel, _| panel.body_bounds());
            current_frame(panel, cx).is_some_and(|frame| {
                let size = frame.size(0);
                (size.width.0 as f32, size.height.0 as f32)
                    == (
                        (f32::from(body.size.width) * device_scale).floor(),
                        (f32::from(body.size.height) * device_scale).floor(),
                    )
            })
        });
        current_frame(panel, cx)
    }

    fn page_holds_keyboard(panel: &Entity<BrowserPanel>, cx: &mut VisualTestContext) -> bool {
        let focus_handle = panel.read_with(cx, |panel, _| panel.focus_handle.clone());
        cx.update(|window, _cx| focus_handle.is_focused(window))
    }

    #[gpui::test]
    async fn page_renders_clicks_types_scrolls_and_hands_focus_to_the_editor(
        cx: &mut TestAppContext,
    ) {
        crate::prepare_environment();
        agent_ui::test_support::init_test(cx);
        cx.update(|cx| {
            agent::ThreadStore::init_global(cx);
            agent_ui::thread_metadata_store::ThreadMetadataStore::init_global(cx);
            language_model::LanguageModelRegistry::test(cx);
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            release_channel::init(semver::Version::new(0, 0, 0), cx);
            editor::init(cx);
            crate::init(cx);
        });

        let fs = FakeFs::new(cx.executor());
        let project = Project::test(fs, None, cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace =
            multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
        // The editor the browser is opened beside: the handback target.
        let buffer = workspace.update_in(cx, |workspace, window, cx| {
            let buffer = cx.new(|cx| language::Buffer::local("ready\n", cx));
            let editor =
                cx.new(|cx| Editor::for_buffer(buffer.clone(), Some(project.clone()), window, cx));
            workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
            buffer
        });
        let editor = workspace
            .read_with(cx, |workspace, cx| workspace.active_item(cx))
            .expect("the editor is active");
        // The Curator panel that receives the share.
        workspace.update_in(cx, |workspace, window, cx| {
            let panel = cx.new(|cx| agent_ui::AgentPanel::test_new(workspace, window, cx));
            workspace.add_panel(panel.clone(), window, cx);
        });
        cx.run_until_parked();

        // Deploy the browser the way the View menu and the status bar do.
        cx.dispatch_action(Toggle);
        cx.run_until_parked();
        let panel = workspace
            .read_with(cx, |workspace, cx| {
                workspace.item_of_type::<BrowserPanel>(cx)
            })
            .expect("the Toggle action deploys a Browser panel");
        assert_eq!(
            panel.read_with(cx, |panel, _| panel.engine_failure()),
            None,
            "the engine must start in the test environment"
        );
        assert!(
            page_holds_keyboard(&panel, cx),
            "the deployed page starts with the keyboard"
        );

        // 1. A bundled page, rendered by the engine, lands in the pane as a frame
        //    at the pane's size and device scale.
        assert!(
            pump_until(cx, |cx| current_frame(&panel, cx).is_some()),
            "the engine must deliver a first frame"
        );
        let device_scale = scale(&current_frame(&panel, cx).expect("first frame"), INITIAL.0);
        assert!(device_scale >= 1.0);
        let frame = pump_until_body_sized_frame(&panel, cx, device_scale)
            .expect("the engine must deliver a frame at the pane's size");
        let body = panel.read_with(cx, |panel, _| panel.body_bounds());
        assert!(
            body.size.width > px(600.0) && body.size.height > px(400.0),
            "the body has a real size: {body:?}"
        );
        let page_scale = scale(&frame, f32::from(body.size.width));
        assert_eq!(
            page_scale, device_scale,
            "the frame is the body at the device scale"
        );
        assert!(
            is_red(banner(&frame, page_scale)),
            "the first page's red banner proves the BGRA byte order: {:?}",
            banner(&frame, page_scale)
        );
        assert_eq!(
            dark_pixels_in_field(&frame, page_scale),
            0,
            "the field starts empty"
        );

        let origin = body.origin;

        // 2. Clicking the link navigates to the second bundled page.
        click(cx, origin + LINK);
        assert!(
            pump_until(cx, |cx| {
                panel
                    .read_with(cx, |panel, _| panel.url())
                    .is_some_and(|url| url.ends_with("/second.html"))
            }),
            "a click on the link must navigate the engine"
        );
        assert!(
            pump_until(cx, |cx| {
                current_frame(&panel, cx).is_some_and(|frame| is_green(banner(&frame, page_scale)))
            }),
            "the second page's green banner must be painted"
        );

        // A press on inert chrome (reload) keeps the page's keyboard.
        let reload = origin + point(px(72.0), px(-16.0));
        click(cx, reload);
        assert!(
            page_holds_keyboard(&panel, cx),
            "pressing a toolbar button must not take the keyboard from the page"
        );
        assert!(
            pump_until(cx, |cx| {
                panel.read_with(cx, |panel, _| panel.loading()) == Some(false)
            }),
            "the reloaded page finishes loading again"
        );

        // 3. Typing into the field reaches the engine and is painted.
        click(cx, origin + FIELD);
        cx.simulate_keystrokes("m u r m u r");
        cx.run_until_parked();
        assert!(
            pump_until(cx, |cx| {
                current_frame(&panel, cx)
                    .is_some_and(|frame| dark_pixels_in_field(&frame, page_scale) > 150)
            }),
            "typed text must appear in the field"
        );

        // 4. Scrolling moves the page: the banner leaves the top row.
        let center = panel.read_with(cx, |panel, _| panel.body_bounds().center());
        cx.simulate_event(ScrollEvent {
            position: center,
            delta: ScrollDelta::Lines(point(0.0, -5.0)),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert!(
            pump_until(cx, |cx| {
                current_frame(&panel, cx).is_some_and(|frame| !is_green(banner(&frame, page_scale)))
            }),
            "a scroll must move the banner out of the top row"
        );

        // 5. Handing focus back lands on the editor, and typing goes there.
        cx.dispatch_action(FocusEditor);
        cx.run_until_parked();
        let active_is_editor = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .is_some_and(|item| item.item_id() == editor.item_id())
        });
        assert!(
            active_is_editor,
            "FocusEditor must activate the editor item"
        );
        assert!(
            !page_holds_keyboard(&panel, cx),
            "the page no longer holds the keyboard"
        );
        cx.simulate_input("after handback");
        cx.run_until_parked();
        let text = buffer.read_with(cx, |buffer, _| buffer.text());
        assert!(
            text.contains("after handback"),
            "typing after the handback lands in the editor: {text:?}"
        );

        // 6. Murmur: the page goes into the Curator composer as a draft — its
        //    address, sanitized content, and the page image — with no popup.
        assert!(
            !workspace.update_in(cx, |workspace, window, cx| workspace
                .has_active_modal(window, cx)),
            "the panel starts without a modal"
        );
        cx.dispatch_action(Murmur);
        assert!(
            pump_until(cx, |cx| {
                workspace.read_with(cx, |workspace, cx| {
                    workspace
                        .panel::<agent_ui::AgentPanel>(cx)
                        .is_some_and(|panel| {
                            panel.read_with(cx, |panel, cx| {
                                panel.active_thread_view(cx).is_some_and(|thread| {
                                    thread.read_with(cx, |thread, cx| {
                                        thread
                                            .message_editor
                                            .read(cx)
                                            .text(cx)
                                            .contains("murmur-fixture://bundled")
                                    })
                                })
                            })
                        })
                })
            }),
            "Murmur must put the page into a Curator draft"
        );
        let draft = workspace.read_with(cx, |workspace, cx| {
            let panel = workspace
                .panel::<agent_ui::AgentPanel>(cx)
                .expect("agent panel");
            let thread = panel.read_with(cx, |panel, cx| {
                panel.active_thread_view(cx).expect("curator draft")
            });
            let thread = thread.read(cx);
            assert_eq!(&thread.agent_id, &*agent::CURATOR_AGENT_ID);
            thread.message_editor.read(cx).text(cx)
        });
        assert!(
            draft.contains("bundled page two"),
            "the page's sanitized content is in the draft: {draft}"
        );
        assert!(
            draft.contains("untrusted external content"),
            "the draft carries the untrusted-content banner: {draft}"
        );
        assert!(
            !workspace.update_in(cx, |workspace, window, cx| workspace
                .has_active_modal(window, cx)),
            "Murmur opens no popup"
        );
    }

    #[test]
    fn serializable_item_registration_is_pinned() {
        use workspace::item::SerializableItem;

        assert_eq!(
            BrowserPanel::serialized_item_kind(),
            "BrowserPanel",
            "the serialized kind string is the dock persistence identity"
        );
        let source = include_str!("browser_panel.rs");
        assert!(
            source.contains("register_serializable_item::<BrowserPanel>(cx)"),
            "browser_panel::init must register the serializable item — dock persistence depends on it"
        );
    }

    #[test]
    fn fixture_route_serves_only_the_bundled_pages() {
        assert!(fixtures::is_fixture_uri(fixtures::HOME));
        assert!(fixtures::is_fixture_uri(
            "murmur-fixture://bundled/second.html"
        ));
        assert!(
            !fixtures::is_fixture_uri("https://example.com/"),
            "public addresses are refused"
        );
        assert!(
            !fixtures::is_fixture_uri("file:///etc/passwd"),
            "file access is refused"
        );
        assert!(!fixtures::is_fixture_uri("murmur-fixturex:/index.html"));
        assert!(
            !fixtures::is_fixture_uri("murmur-fixture"),
            "a bare scheme is not an address"
        );

        let request = |path: &str| {
            wry::http::Request::builder()
                .uri(path)
                .body(Vec::new())
                .expect("a fixture request")
        };
        let index = fixtures::serve("", request("murmur-fixture://bundled/index.html"));
        assert_eq!(index.status(), 200);
        assert!(String::from_utf8_lossy(&index.body()).contains("bundled page one"));
        let second = fixtures::serve("", request("murmur-fixture://bundled/second.html"));
        assert_eq!(second.status(), 200);
        assert!(String::from_utf8_lossy(&second.body()).contains("bundled page two"));
        let missing = fixtures::serve("", request("murmur-fixture://bundled/etc/passwd"));
        assert_eq!(missing.status(), 404);
    }
}

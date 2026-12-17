//! The offscreen WebKitGTK page host behind the Browser panel (Linux only).
//!
//! The engine runs in-process, on the GPUI main thread, which is also the GTK
//! thread. It renders into a GTK `OffscreenWindow` — a toplevel with no
//! platform surface, so nothing is ever mapped on the session's compositor —
//! and delivers CPU frames through `webkit_web_view_get_snapshot`. Human
//! input is forwarded as synthesized GDK events dispatched the way GTK's own
//! loop dispatches them, so it travels the engine's real input pipeline.
//!
//! Composition reference: Ardia at `9bba5d7d` (Apache-2.0 source per its
//! NOTICE). The behaviors ported here are its page-slot ownership rules: one
//! live page per slot, a frame is dropped when the viewport changed under it,
//! input is rejected against stale geometry, and releasing the slot cancels
//! pending replies so a late callback cannot touch it. No Ardia source is
//! copied, and its engine-owned app model is deliberately not imported.
//!
//! Prototype scope: bundled fixture pages only, an ephemeral (non-persisting)
//! web context, no network. Security qualification, packaging and a separate
//! engine host are deferred, not implemented here.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gdk::EventType;
use gdk::prelude::*;
use gtk::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk::prelude::*;
use image::Frame;
use javascriptcore::ValueExt as _;
use webkit2gtk::WebViewExt;
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{PageLoadEvent, Rect, WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

use gpui::{Keystroke, Pixels, Point, ScrollDelta, Size, px, size};

use crate::fixtures;

/// How long a page keeps producing frames after its last change, so smooth
/// scrolling and CSS transitions land on screen without polling a settled page.
pub const SETTLE: Duration = Duration::from_millis(600);

/// Upper bound on GTK main-loop turns per pump, so one busy page cannot starve the editor.
const MAX_PUMP_TURNS: usize = 64;

/// One wheel "line" of scrolling in scroll pixels, for pixel-delta devices.
const PIXELS_PER_LINE: f32 = 40.0;

/// Upper bound on discrete scroll events synthesized from one GPUI scroll event.
const MAX_SCROLL_STEPS: i32 = 12;

/// The environment switch WebKitGTK reads for software compositing.
pub const COMPOSITING_MODE_ENV: &str = "WEBKIT_DISABLE_COMPOSITING_MODE";

/// `GDK_SHIFT_MASK`.
const GDK_SHIFT: u32 = 1;

/// The GDK key value of a named (non-printing) key, when the panel forwards it.
fn named_keyval(key: &str) -> Option<u32> {
    Some(match key {
        "backspace" => 0xff08,
        "tab" => 0xff09,
        "enter" => 0xff0d,
        "escape" => 0xff1b,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "page_up" => 0xff55,
        "pagedown" | "page_down" => 0xff56,
        "delete" => 0xffff,
        "insert" => 0xff63,
        _ => return None,
    })
}

/// The GDK key value of a printable character: its code point for Latin-1,
/// otherwise the "unicode" key value range GDK defines above it.
fn keyval_for_char(character: char) -> u32 {
    let code = character as u32;
    if code <= 0xff {
        code
    } else {
        code | 0x0100_0000
    }
}

/// A page lifecycle notice from the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    /// Navigation started toward `url`.
    LoadStarted(String),
    /// The page at `url` finished loading.
    LoadFinished(String),
}

#[derive(Debug)]
pub enum EngineError {
    /// GTK could not start on the calling thread (no display, or another thread owns GTK).
    GtkUnavailable(String),
    /// The web view could not be built, or refused the request.
    WebView(String),
    /// A frame could not be captured from the page.
    Frame(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GtkUnavailable(reason) => write!(f, "GTK is unavailable: {reason}"),
            Self::WebView(reason) => write!(f, "the web view could not start: {reason}"),
            Self::Frame(reason) => write!(f, "the page frame could not be captured: {reason}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// A pointer transition forwarded to the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Press,
    Release,
    Motion,
}

/// Where the GTK main loop is initialized. GTK must be started and used from
/// one thread for the life of the process; the panel only opens pages on the
/// GPUI main thread.
static GTK: OnceLock<Result<(), String>> = OnceLock::new();

/// The addresses the engine may navigate: web pages, and the panel's own
/// bundled start page. Everything else (files, custom schemes, data) is refused.
pub fn is_navigable(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://") || fixtures::is_fixture_uri(url)
}

fn ensure_gtk() -> Result<(), EngineError> {
    GTK.get_or_init(|| gtk::init().map_err(|error| error.to_string()))
        .as_ref()
        .copied()
        .map_err(|reason| EngineError::GtkUnavailable(reason.clone()))
}

fn monotonic_millis() -> u32 {
    (gtk::glib::monotonic_time() / 1000) as u32
}

/// Put WebKitGTK into software compositing for this process. The engine
/// renders into a GTK offscreen window, which has no GL surface; with
/// accelerated compositing WebKitGTK aborts its host when it tries to create
/// one. Call once before the first page opens — while the process is still
/// single-threaded — and leave an explicit operator setting alone.
pub fn prepare_environment() {
    if std::env::var_os(COMPOSITING_MODE_ENV).is_none() {
        // SAFETY: no other thread is reading the environment when the editor
        // calls this at startup, before any thread is spawned.
        unsafe { std::env::set_var(COMPOSITING_MODE_ENV, "1") };
    }
}

/// Callback results land here, on the GTK thread, while the page pumps; the
/// panel drains them. `released` marks a slot that is being torn down, so a
/// late snapshot callback drops its result instead of touching the slot.
#[derive(Default)]
struct Inbox {
    events: VecDeque<EngineEvent>,
    frame: Option<Result<Frame, EngineError>>,
    html: Option<Result<String, EngineError>>,
    snapshot_in_flight: bool,
    released: bool,
}

/// One live page: its GTK toplevel, its web view, and the inbox its callbacks
/// write into. Fields are dropped in declaration order, so the web view is
/// destroyed before the toplevel that hosts it.
pub struct Page {
    web: WebView,
    _fixed: gtk::Fixed,
    window: gtk::OffscreenWindow,
    inbox: Rc<RefCell<Inbox>>,
    viewport: Size<Pixels>,
    dirty: bool,
    settle_until: Option<Instant>,
    /// The display's keyboard and pointer devices, so a forwarded event carries
    /// the device a real one would.
    keyboard: Option<gdk::Device>,
    pointer: Option<gdk::Device>,
}

impl Page {
    /// Open `url` in a fresh page at `viewport` logical pixels.
    pub fn open(url: &str, viewport: Size<Pixels>) -> Result<Self, EngineError> {
        ensure_gtk()?;
        if !is_navigable(url) {
            return Err(EngineError::WebView(format!(
                "refusing a non-fixture address: {url}"
            )));
        }
        let (width, height) = (
            f32::from(viewport.width).ceil().max(1.0) as i32,
            f32::from(viewport.height).ceil().max(1.0) as i32,
        );

        let inbox = Rc::new(RefCell::new(Inbox::default()));
        let load_inbox = inbox.clone();
        let window = gtk::OffscreenWindow::new();
        let fixed = gtk::Fixed::new();
        fixed.set_size_request(width, height);
        window.add(&fixed);

        let web = WebViewBuilder::new()
            .with_incognito(true)
            .with_custom_protocol(fixtures::SCHEME.to_string(), fixtures::serve)
            .with_navigation_handler(|url| is_navigable(&url))
            .with_on_page_load_handler(move |event, url| {
                let event = match event {
                    PageLoadEvent::Started => EngineEvent::LoadStarted(url),
                    PageLoadEvent::Finished => EngineEvent::LoadFinished(url),
                };
                load_inbox.borrow_mut().events.push_back(event);
            })
            .with_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(width as f64, height as f64).into(),
            })
            .with_url(url)
            .build_gtk(&fixed)
            .map_err(|error| EngineError::WebView(error.to_string()))?;
        window.show_all();
        web.webview().grab_focus();

        let mut page = Self {
            web,
            _fixed: fixed,
            window,
            inbox,
            viewport: size(px(width as f32), px(height as f32)),
            dirty: true,
            settle_until: Some(Instant::now() + SETTLE),
            keyboard: None,
            pointer: None,
        };
        let seat = page.web.webview().display().default_seat();
        page.keyboard = seat.as_ref().and_then(|seat| seat.keyboard());
        page.pointer = seat.as_ref().and_then(|seat| seat.pointer());
        page.pump();
        Ok(page)
    }

    /// Run pending GTK work — layout, engine callbacks, page-load notices —
    /// without blocking. Call on the GTK thread.
    pub fn pump(&mut self) {
        for _ in 0..MAX_PUMP_TURNS {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
    }

    /// Take the lifecycle notices emitted since the last drain.
    pub fn take_events(&mut self) -> Vec<EngineEvent> {
        self.inbox.borrow_mut().events.drain(..).collect()
    }

    /// Take the frame completed since the last take, if any.
    pub fn take_frame(&mut self) -> Option<Result<Frame, EngineError>> {
        self.inbox.borrow_mut().frame.take()
    }

    /// The page's title, for the share.
    pub fn title(&self) -> Option<String> {
        self.web.webview().title().map(|title| title.to_string())
    }

    /// Read the page's markup from the engine — the one script the engine is
    /// asked to run, and only when the operator shares the page.
    pub fn request_html(&mut self) {
        let inbox = self.inbox.clone();
        self.web.webview().evaluate_javascript(
            "document.documentElement.outerHTML",
            None::<&str>,
            None::<&str>,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let html = match result {
                    Ok(value) => value
                        .to_string_as_bytes()
                        .map(|bytes| String::from_utf8_lossy(bytes.as_ref()).into_owned())
                        .ok_or_else(|| EngineError::Frame("the page returned no markup".into())),
                    Err(error) => Err(EngineError::WebView(format!(
                        "the page markup could not be read: {error}"
                    ))),
                };
                inbox.borrow_mut().html = Some(html);
            },
        );
    }

    /// Take the markup read since the last take, if any.
    pub fn take_html(&mut self) -> Option<Result<String, EngineError>> {
        self.inbox.borrow_mut().html.take()
    }

    /// Start a snapshot of the visible page. Returns false when a capture is
    /// already in flight — frames are coalesced to the latest one.
    pub fn request_frame(&mut self) -> bool {
        {
            let mut inbox = self.inbox.borrow_mut();
            if inbox.released || inbox.snapshot_in_flight {
                return false;
            }
            inbox.snapshot_in_flight = true;
        }
        let inbox = self.inbox.clone();
        self.web.webview().snapshot(
            webkit2gtk::SnapshotRegion::Visible,
            webkit2gtk::SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let mut inbox = inbox.borrow_mut();
                inbox.snapshot_in_flight = false;
                inbox.frame = Some(match result {
                    Ok(surface) => surface_to_frame(&surface),
                    Err(error) => Err(EngineError::Frame(error.to_string())),
                });
            },
        );
        true
    }

    /// Mark the page changed: it needs a frame now and keeps settling for a while.
    pub fn invalidate(&mut self) {
        self.dirty = true;
        self.settle_until = Some(Instant::now() + SETTLE);
    }

    /// Whether the page owes the screen a frame: a change not yet captured,
    /// or still inside its settle window.
    pub fn needs_frame(&self) -> bool {
        self.dirty
            || self
                .settle_until
                .is_some_and(|until| Instant::now() < until)
    }

    /// Record that the current change has been captured (the settle window continues).
    pub fn frame_captured(&mut self) {
        self.dirty = false;
    }

    /// Resize the page to `viewport` logical pixels; a no-op when unchanged.
    pub fn set_viewport(&mut self, viewport: Size<Pixels>) {
        let (width, height) = (
            f32::from(viewport.width).ceil().max(1.0) as i32,
            f32::from(viewport.height).ceil().max(1.0) as i32,
        );
        let (current_width, current_height) = (
            f32::from(self.viewport.width).ceil() as i32,
            f32::from(self.viewport.height).ceil() as i32,
        );
        if (width, height) == (current_width, current_height) {
            return;
        }
        self.window.resize(width, height);
        self._fixed.set_size_request(width, height);
        if let Err(error) = self.web.set_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(width as f64, height as f64).into(),
        }) {
            log::error!("browser page could not resize: {error}");
            return;
        }
        self.viewport = size(px(width as f32), px(height as f32));
        self.invalidate();
    }

    /// The address the engine is showing — the toolbar reads it from here, not
    /// from a remembered request.
    pub fn url(&self) -> Option<String> {
        self.web.webview().uri().map(|uri| uri.to_string())
    }

    pub fn can_go_back(&self) -> bool {
        self.web.webview().can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.web.webview().can_go_forward()
    }

    /// Navigate to `url` — the address the operator typed, or one the page
    /// linked to. Only navigable addresses are accepted.
    pub fn load(&mut self, url: &str) -> Result<(), EngineError> {
        if !is_navigable(url) {
            return Err(EngineError::WebView(format!(
                "refusing a non-web address: {url}"
            )));
        }
        self.web
            .load_url(url)
            .map_err(|error| EngineError::WebView(error.to_string()))?;
        self.invalidate();
        Ok(())
    }

    pub fn go_back(&mut self) {
        self.web.webview().go_back();
        self.invalidate();
    }

    pub fn go_forward(&mut self) {
        self.web.webview().go_forward();
        self.invalidate();
    }

    pub fn reload(&mut self) {
        self.web.webview().reload();
        self.invalidate();
    }

    /// The web view's own GDK window, which is how a synthesized event names
    /// the widget GTK routes it to.
    fn widget_window(&self) -> Option<*mut gdk_sys::GdkWindow> {
        self.web
            .webview()
            .window()
            .map(|window| window.to_glib_full())
    }

    /// Give a synthesized event the device a real one carries.
    fn attach_device(&self, event: &mut gdk::Event, keyboard: bool) {
        let device = if keyboard {
            self.keyboard.as_ref()
        } else {
            self.pointer.as_ref()
        };
        event.set_device(device);
        event.set_source_device(device);
    }

    /// Forward a pointer transition at `position` (page coordinates, logical
    /// pixels, relative to the page's top-left corner).
    pub fn pointer(&mut self, pointer: Pointer, button: u32, position: Point<Pixels>) {
        let event_type = match pointer {
            Pointer::Press => EventType::ButtonPress,
            Pointer::Release => EventType::ButtonRelease,
            Pointer::Motion => EventType::MotionNotify,
        };
        let Some(widget_window) = self.widget_window() else {
            return;
        };
        let mut event = gdk::Event::new(event_type);
        self.attach_device(&mut event, false);
        let (x, y) = (f64::from(position.x), f64::from(position.y));
        // SAFETY: `gdk_event_new` zero-initializes the union member for
        // `event_type`; each member is written only through its own struct type.
        unsafe {
            let raw: *mut gdk_sys::GdkEventAny = event.to_glib_none_mut().0;
            let any = &mut *raw;
            any.window = widget_window;
            any.send_event = 1;
            if event_type == EventType::MotionNotify {
                let motion = &mut *(raw as *mut gdk_sys::GdkEventMotion);
                motion.time = monotonic_millis();
                motion.x = x;
                motion.y = y;
                motion.axes = std::ptr::null_mut();
                motion.state = 0;
                motion.is_hint = 0;
                motion.device = std::ptr::null_mut();
                motion.x_root = x;
                motion.y_root = y;
            } else {
                let press = &mut *(raw as *mut gdk_sys::GdkEventButton);
                press.time = monotonic_millis();
                press.x = x;
                press.y = y;
                press.axes = std::ptr::null_mut();
                press.state = 0;
                press.button = button;
                press.device = std::ptr::null_mut();
                press.x_root = x;
                press.y_root = y;
            }
        }
        gtk::main_do_event(&mut event);
        self.invalidate();
    }

    /// Forward a scroll gesture at `position` (page coordinates). A delta is
    /// turned into a bounded run of discrete wheel steps.
    pub fn scroll(&mut self, position: Point<Pixels>, delta: ScrollDelta) {
        let lines = match delta {
            ScrollDelta::Lines(lines) => (lines.x, lines.y),
            ScrollDelta::Pixels(pixels) => (
                f32::from(pixels.x) / PIXELS_PER_LINE,
                f32::from(pixels.y) / PIXELS_PER_LINE,
            ),
        };
        let steps = |lines: f32| (lines.round().abs() as i32).min(MAX_SCROLL_STEPS);
        let (horizontal, vertical) = (steps(lines.0), steps(lines.1));
        // A positive delta scrolls up and left, matching the platform's wheel axis sign.
        let horizontal_direction = if lines.0 > 0.0 {
            gdk_sys::GDK_SCROLL_LEFT
        } else {
            gdk_sys::GDK_SCROLL_RIGHT
        };
        let vertical_direction = if lines.1 > 0.0 {
            gdk_sys::GDK_SCROLL_UP
        } else {
            gdk_sys::GDK_SCROLL_DOWN
        };
        for _ in 0..horizontal {
            self.scroll_step(position, horizontal_direction);
        }
        for _ in 0..vertical {
            self.scroll_step(position, vertical_direction);
        }
        self.invalidate();
    }

    fn scroll_step(&mut self, position: Point<Pixels>, direction: i32) {
        let Some(widget_window) = self.widget_window() else {
            return;
        };
        let mut event = gdk::Event::new(EventType::Scroll);
        self.attach_device(&mut event, false);
        // SAFETY: as for pointer events; the scroll member is written only as
        // its own struct type.
        unsafe {
            let raw: *mut gdk_sys::GdkEventAny = event.to_glib_none_mut().0;
            let scroll = &mut *(raw as *mut gdk_sys::GdkEventScroll);
            scroll.window = widget_window;
            scroll.send_event = 1;
            scroll.time = monotonic_millis();
            scroll.x = f64::from(position.x);
            scroll.y = f64::from(position.y);
            scroll.state = 0;
            scroll.direction = direction;
            scroll.device = std::ptr::null_mut();
            scroll.x_root = f64::from(position.x);
            scroll.y_root = f64::from(position.y);
            scroll.delta_x = 0.0;
            scroll.delta_y = 0.0;
            scroll.is_stop = 0;
        }
        gtk::main_do_event(&mut event);
    }

    /// Forward a key press. Returns false — and forwards nothing — for keys
    /// the editor keeps for itself (platform-modified shortcuts).
    pub fn key(&mut self, keystroke: &Keystroke) -> bool {
        if keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform {
            return false;
        }
        let (keyval, text) = match named_keyval(&keystroke.key) {
            Some(keyval) => (keyval, String::new()),
            None => match keystroke
                .key_char
                .as_deref()
                .and_then(|text| text.chars().next())
            {
                Some(character) => (keyval_for_char(character), character.to_string()),
                None => return false,
            },
        };
        let state = if keystroke.modifiers.shift {
            GDK_SHIFT
        } else {
            0
        };
        for event_type in [EventType::KeyPress, EventType::KeyRelease] {
            self.key_event(event_type, keyval, &text, state);
        }
        self.invalidate();
        true
    }

    fn key_event(&mut self, event_type: EventType, keyval: u32, text: &str, state: u32) {
        let Some(widget_window) = self.widget_window() else {
            return;
        };
        let mut event = gdk::Event::new(event_type);
        self.attach_device(&mut event, true);
        let Ok(string) = std::ffi::CString::new(text) else {
            return;
        };
        let string = string.into_raw();
        // SAFETY: `string` is a fresh NUL-terminated buffer; the key member is
        // written only as its own struct type and GDK frees `string` with the event.
        unsafe {
            let raw: *mut gdk_sys::GdkEventAny = event.to_glib_none_mut().0;
            let key = &mut *(raw as *mut gdk_sys::GdkEventKey);
            key.window = widget_window;
            key.send_event = 1;
            key.time = monotonic_millis();
            key.state = state;
            key.keyval = keyval;
            key.length = text.len() as i32;
            key.string = string;
            key.hardware_keycode = 0;
            key.group = 0;
            key.is_modifier = 0;
        }
        gtk::main_do_event(&mut event);
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // Release the slot before the views go away: a snapshot that is still
        // in flight drops its result instead of touching a retired slot.
        self.inbox.borrow_mut().released = true;
    }
}

/// Convert the page's snapshot surface into a GPUI frame. Cairo's native
/// ARGB32 image is already BGRA with premultiplied alpha on this platform —
/// the byte order `RenderImage` expects — so rows are copied as they are.
fn surface_to_frame(surface: &cairo::Surface) -> Result<Frame, EngineError> {
    surface.flush();
    let raw = surface.to_glib_none().0;
    let (width, height, bytes) = unsafe {
        if cairo_sys::cairo_surface_get_type(raw) != cairo_sys::SURFACE_TYPE_IMAGE {
            return Err(EngineError::Frame(
                "the snapshot is not an image surface".into(),
            ));
        }
        let status = cairo_sys::cairo_surface_status(raw);
        if status != cairo_sys::STATUS_SUCCESS {
            return Err(EngineError::Frame(format!("cairo status {status}")));
        }
        let format = cairo_sys::cairo_image_surface_get_format(raw);
        if format != cairo_sys::FORMAT_A_RGB32 && format != cairo_sys::FORMAT_RGB24 {
            return Err(EngineError::Frame(format!(
                "unsupported snapshot format {format}"
            )));
        }
        let width = cairo_sys::cairo_image_surface_get_width(raw);
        let height = cairo_sys::cairo_image_surface_get_height(raw);
        let stride = cairo_sys::cairo_image_surface_get_stride(raw);
        let data = cairo_sys::cairo_image_surface_get_data(raw);
        if width <= 0 || height <= 0 || data.is_null() {
            return Err(EngineError::Frame("the snapshot is empty".into()));
        }
        let row = width as usize * 4;
        let mut bytes = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            let start = data.add(y * stride as usize);
            // SAFETY: `data` is a live `height × stride` buffer owned by the
            // surface; each row read stays inside it.
            bytes.extend_from_slice(std::slice::from_raw_parts(start, row));
        }
        if format == cairo_sys::FORMAT_RGB24 {
            for pixel in bytes.chunks_exact_mut(4) {
                pixel[3] = u8::MAX;
            }
        }
        (width, height, bytes)
    };
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, bytes)
        .ok_or_else(|| EngineError::Frame("the frame size does not match its buffer".into()))?;
    Ok(Frame::new(buffer))
}

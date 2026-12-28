//! Bounded process-local registry of shared [`MediaWidget`] entities.
//!
//! Coordinates runtime player identity across every surface that renders the
//! same gallery Asset (D18 markdown blocks via `hkask-viz-core` and the
//! `media_panel` workspace/transcript views) without coupling `media_panel` to
//! `hkask-viz-core` or its sibling graph/kanban/scenarios widgets.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use gpui::{App, Entity, Window};

use crate::{MediaBlockBody, MediaWidget, create_media_widget};

/// Maximum number of strongly held [`MediaWidget`] entities in the shared registry.
pub const MAX_MEDIA_CACHE_SIZE: usize = 32;

thread_local! {
    /// Bounded strong media ownership bridges stateless markdown callbacks'
    /// ephemeral elements and shared panel players. Each lookup marks the
    /// Asset visible; the widget's heartbeat watchdog suspends loading and
    /// playback when lookups stop.
    static MEDIA_WIDGETS: RefCell<MediaCache> = RefCell::new(MediaCache::new());
}

struct MediaCache {
    widgets: HashMap<String, Entity<MediaWidget>>,
    order: VecDeque<String>,
}

impl MediaCache {
    fn new() -> Self {
        Self {
            widgets: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<Entity<MediaWidget>> {
        let entity = self.widgets.get(key)?.clone();
        self.order.retain(|existing| existing != key);
        self.order.push_back(key.to_string());
        Some(entity)
    }

    fn insert(&mut self, key: String, entity: Entity<MediaWidget>) -> Option<Entity<MediaWidget>> {
        self.order.retain(|existing| existing != &key);
        self.order.push_back(key.clone());
        self.widgets.insert(key, entity);
        if self.widgets.len() <= MAX_MEDIA_CACHE_SIZE {
            return None;
        }
        let oldest = self.order.pop_front()?;
        self.widgets.remove(&oldest)
    }

    fn clear(&mut self) {
        self.widgets.clear();
        self.order.clear();
    }
}

/// Derive the shared runtime identity key for a media block body: prefers
/// `gallery_asset_id` when present and nonblank, otherwise the exact body.
pub fn media_widget_key(body: &str) -> String {
    MediaBlockBody::parse(body)
        .ok()
        .and_then(|block| block.gallery_asset_id)
        .filter(|asset_id| !asset_id.trim().is_empty())
        .map(|asset_id| format!("asset:{asset_id}"))
        .unwrap_or_else(|| format!("body:{body}"))
}

/// The single media widget for a stable Asset identity — shared across every
/// surface that renders it. Evicted entries are suspended immediately.
pub fn shared_media_widget(
    body: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<MediaWidget>> {
    let key = media_widget_key(body);
    if let Some(existing) = MEDIA_WIDGETS.with(|cache| cache.borrow_mut().get(&key)) {
        existing.update(cx, |widget, cx| widget.mark_visible(cx));
        return Some(existing);
    }
    let entity = create_media_widget(body, window, cx)?;
    entity.update(cx, |widget, cx| widget.mark_visible(cx));
    let evicted = MEDIA_WIDGETS.with(|cache| cache.borrow_mut().insert(key, entity.clone()));
    if let Some(evicted) = evicted {
        evicted.update(cx, |widget, cx| widget.suspend(cx));
    }
    Some(entity)
}

/// Drop every cached [`MediaWidget`] entity so the next render constructs a fresh widget.
pub fn clear_media_widget_cache() {
    MEDIA_WIDGETS.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, IntoElement, Render, div};

    struct DummyView;
    impl Render for DummyView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[test]
    fn media_runtime_identity_prefers_stable_asset_id_then_exact_body() {
        let first = r#"{"kind":"video","src":"/tmp/a.mp4","gallery_asset_id":"asset-1","provenance":{"tool":"video_clip"}}"#;
        let second = r#"{"kind":"video","src":"/tmp/a.mp4","gallery_asset_id":"asset-1","provenance":{"tool":"gallery_list"}}"#;
        let other = r#"{"kind":"video","src":"/tmp/a.mp4","gallery_asset_id":"asset-2"}"#;
        assert_eq!(media_widget_key(first), media_widget_key(second));
        assert_ne!(media_widget_key(first), media_widget_key(other));

        let unindexed = r#"{"kind":"video","src":"/tmp/a.mp4"}"#;
        let different_body = r#"{"kind":"video", "src":"/tmp/a.mp4"}"#;
        assert_eq!(media_widget_key(unindexed), media_widget_key(unindexed));
        assert_ne!(
            media_widget_key(unindexed),
            media_widget_key(different_body)
        );
    }

    #[gpui::test]
    fn media_registry_is_bounded_and_suspends_eviction(cx: &mut gpui::TestAppContext) {
        let (_dummy, cx) = cx.add_window_view(|_window, _cx| DummyView);
        clear_media_widget_cache();
        let first_body =
            r#"{"kind":"video","src":"/tmp/media-0.mp4","gallery_asset_id":"bounded-0"}"#;
        let first = cx.update(|window, cx| {
            shared_media_widget(first_body, window, cx).expect("first media widget")
        });
        for index in 1..=MAX_MEDIA_CACHE_SIZE {
            let body = format!(
                r#"{{"kind":"video","src":"/tmp/media-{index}.mp4","gallery_asset_id":"bounded-{index}"}}"#
            );
            cx.update(|window, cx| {
                shared_media_widget(&body, window, cx).expect("bounded media widget")
            });
        }
        assert_eq!(
            MEDIA_WIDGETS.with(|cache| cache.borrow().widgets.len()),
            MAX_MEDIA_CACHE_SIZE
        );
        assert!(first.read_with(cx, |widget, _cx| widget.is_suspended()));
    }
}

//! The shared center-pane contract for Steer panels (kanban, scenarios,
//! media, nostr).
//!
//! Each center-pane panel renders a workspace-specific surface above a Steer
//! conversation and is, at the GPUI layer, structurally identical: one
//! `FocusHandle`, one `ThreadPicker`, one Steer surface, one vertical split,
//! and the same `Item`/`SerializableItem` boilerplate. This module carries
//! the shared half:
//!
//! - [`SteerPanel`] — the per-panel resume contract (`open_thread` is the
//!   one behaviour every panel hand-rolled, byte-identical).
//! - [`steering_thread_picker`] — the picker construction every panel
//!   re-implemented, wired to [`SteerPanel::open_thread`].
//! - `center_pane_panel_impls!` — the `Focusable` / `Item` /
//!   `SerializableItem` impls with the three per-panel bits (tab title, icon,
//!   telemetry copy, serialized kind) as arguments.
//!
//! Panels keep: their state, their `render`, their `ensure_steer` (the
//! prompt is panel-specific), and the `thread_picker`/`steer`/`split`
//! fields.

use agent_client_protocol::v2::schema::SessionId;
use gpui::{App, AppContext, Context, Entity, Window};

use crate::{SteerSurface, ThreadPicker};

/// The per-panel side of the Steer resume contract.
///
/// `open_thread` is the one behavior all four panels implemented
/// identically: stage the resume, drop any per-panel observation state,
/// re-ensure the conversation, re-render. Panels implement the three small
/// accessors; the default `open_thread` does the rest.
pub trait SteerPanel: Sized + 'static {
    /// The panel's Steer surface, for staging resumes.
    fn steer_surface_mut(&mut self) -> &mut SteerSurface;

    /// Lazily construct (or rebuild) the panel's Steer conversation. The
    /// system prompt is panel-specific; this is also where each panel's
    /// telemetry and store state are read.
    fn ensure_steer(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// Drop any per-panel thread-observation state (media and nostr track a
    /// background observation task; kanban and scenarios do not). Default:
    /// no observation state to drop.
    fn clear_thread_observation(&mut self) {}

    /// Stage `session_id` and rebuild the conversation around it. This is
    /// the resume path the `ThreadPicker` invokes.
    fn open_thread(&mut self, session_id: SessionId, window: &mut Window, cx: &mut Context<Self>) {
        self.steer_surface_mut().stage_resume(session_id);
        self.clear_thread_observation();
        self.ensure_steer(window, cx);
        cx.notify();
    }
}

/// Build the standard "Open Thread" picker wired to [`SteerPanel::open_thread`].
/// Replaces the per-panel `ThreadPicker::new(closure)` block, byte-identical
/// across the four panels except for the panel type.
pub fn steering_thread_picker<P: SteerPanel>(
    panel: &gpui::WeakEntity<P>,
    cx: &mut App,
) -> Entity<ThreadPicker> {
    let panel = panel.clone();
    cx.new(|cx| {
        ThreadPicker::new(
            std::rc::Rc::new(move |session_id, window, cx: &mut App| {
                if let Err(error) =
                    panel.update(cx, |panel, cx| panel.open_thread(session_id, window, cx))
                {
                    log::error!("steer thread resume failed: {error:#}");
                }
            }),
            cx,
        )
    })
}

/// `Focusable` / `Item` / `SerializableItem` impls shared by the four
/// center-pane Steer panels. The per-panel arguments:
///
/// - `panel`: the panel type (also its constructor is referenced as
///   `<panel>::new(workspace, window, cx)` by `deserialize`);
/// - `serialized_kind`: the dock-persistence identity string;
/// - `tab_title`: closure `|&$panel| -> SharedString` for the tab label;
/// - `tab_icon`: an `Icon` expression for the tab;
/// - `telemetry`: `Some("… Panel Opened")` or `None`.
#[macro_export]
macro_rules! center_pane_panel_impls {
    (
        panel = $panel:path,
        serialized_kind = $kind:literal,
        tab_title = $tab_title:expr,
        tab_icon = $tab_icon:expr,
        telemetry = $telemetry:expr $(,)?
    ) => {
        impl gpui::Focusable for $panel {
            fn focus_handle(&self, _cx: &gpui::App) -> gpui::FocusHandle {
                // Stable handle created in the constructor — not delegated to a child
                // entity, so the `.rules` deploy-and-focus trap does not apply. The
                // `Toggle` handler focuses explicitly anyway.
                self.focus_handle.clone()
            }
        }

        impl workspace::item::Item for $panel {
            type Event = workspace::item::ItemEvent;

            fn tab_content_text(&self, _detail: usize, _cx: &gpui::App) -> gpui::SharedString {
                ($tab_title)(self)
            }

            fn telemetry_event_text(&self) -> Option<&'static str> {
                $telemetry
            }

            fn tab_icon(&self, _window: &gpui::Window, _cx: &gpui::App) -> Option<ui::Icon> {
                Some($tab_icon)
            }

            fn show_toolbar(&self) -> bool {
                false
            }

            fn to_item_events(
                event: &Self::Event,
                function: &mut dyn FnMut(workspace::item::ItemEvent),
            ) {
                function(*event)
            }
        }

        impl workspace::item::SerializableItem for $panel {
            fn serialized_item_kind() -> &'static str {
                $kind
            }

            fn cleanup(
                _workspace_id: workspace::WorkspaceId,
                _alive_items: Vec<workspace::ItemId>,
                _window: &mut gpui::Window,
                _cx: &mut gpui::App,
            ) -> gpui::Task<anyhow::Result<()>> {
                gpui::Task::ready(Ok(()))
            }

            fn deserialize(
                _project: gpui::Entity<project::Project>,
                workspace: gpui::WeakEntity<workspace::Workspace>,
                _workspace_id: workspace::WorkspaceId,
                _item_id: workspace::ItemId,
                _window: &mut gpui::Window,
                cx: &mut gpui::App,
            ) -> gpui::Task<anyhow::Result<gpui::Entity<Self>>> {
                cx.spawn(async move |cx| {
                    workspace.update_in(cx, |workspace, window, cx| {
                        <$panel>::new(workspace, window, cx)
                    })
                })
            }

            fn serialize(
                &mut self,
                _workspace: &mut workspace::Workspace,
                _item_id: workspace::ItemId,
                _closing: bool,
                _cx: &mut gpui::Context<Self>,
            ) -> Option<gpui::Task<anyhow::Result<()>>> {
                None
            }

            fn should_serialize(&self, _event: &Self::Event) -> bool {
                false
            }
        }
    };
}

#![forbid(unsafe_code)]
//! zed-kask: shared UI chrome and workspace-action registration for the kask
//! GPUI panels (`kanban_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`):
//! - `PanelToggleButton` — status-bar button configured per-panel.
//! - `register_center_panel_actions` — shared `Toggle` / `ToggleFocus`
//!   workspace action registration for center-pane panel items.
//!
//! The former marketplace-catalog chrome (card container, bordered search
//! bar, empty-state row) was deleted at the 2026-11-02 RA-01 remediation:
//! its only consumer was the retired swarm panel (D33, 2026-10-28), and the
//! symbol census found zero remaining callers — the shared half that
//! survives is the panel toggle button and center-pane action wiring.

mod panel_button;
mod request_generation;

pub use panel_button::PanelToggleButton;
pub use request_generation::{RequestGeneration, response_is_current};

use gpui::{Action, App, Context, Entity, Focusable, Window};
use workspace::{Workspace, item::Item};

/// Register `Toggle` (activate an existing center-pane item, or deploy and
/// focus a new one) and `ToggleFocus` (activate an existing center-pane item;
/// no-op when absent) on every new `Workspace`.
///
/// Callers keep their own `register_serializable_item::<P>(cx)` call in `init`
/// so panel-level serialization pins remain explicit. The builder may capture
/// panel-specific state and runs only when no existing item is found.
pub fn register_center_panel_actions<P, Toggle, ToggleFocus>(
    cx: &mut App,
    build: impl Fn(&Workspace, &mut Window, &mut Context<Workspace>) -> Entity<P> + Clone + 'static,
) where
    P: Item + Focusable,
    Toggle: Action,
    ToggleFocus: Action,
{
    cx.observe_new(move |workspace: &mut Workspace, window, _cx| {
        let Some(_window) = window else {
            return;
        };
        let build = build.clone();
        // View menu entries use `Toggle` (deploys a new item if none exists),
        // not `ToggleFocus` (silent no-op when absent).
        workspace
            .register_action(move |workspace, _: &Toggle, window, cx| {
                let existing = workspace.item_of_type::<P>(cx);

                if let Some(existing) = existing {
                    workspace.activate_item(&existing, true, true, window, cx);
                } else {
                    let panel = build(workspace, window, cx);
                    workspace.add_item_to_active_pane(
                        Box::new(panel.clone()),
                        None,
                        true,
                        window,
                        cx,
                    );
                    panel.focus_handle(cx).focus(window, cx);
                }
            })
            .register_action(move |workspace, _: &ToggleFocus, window, cx| {
                let existing = workspace.item_of_type::<P>(cx);
                if let Some(existing) = existing {
                    workspace.activate_item(&existing, true, true, window, cx);
                }
            });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    //! Wiring pin for `register_center_panel_actions`. A full GPUI test of
    //! the action dispatch needs a Workspace harness (window, project,
    //! settings); until one exists in this crate, pin the wiring shape by
    //! source inspection — the same pattern the panels use for their
    //! registration pins (media/nostr `serializable_item_registration_is_pinned`).

    const SOURCE: &str = include_str!("hkask_panel_ui.rs");

    /// The production portion only: the test module's own assertion strings
    /// must not satisfy the wiring pin.
    fn production_source() -> &'static str {
        SOURCE.split("#[cfg(test)]").next().unwrap_or(SOURCE)
    }

    #[test]
    fn register_wires_toggle_and_toggle_focus_actions() {
        let source = production_source();
        assert!(
            source.contains("register_action(move |workspace, _: &Toggle, window, cx|"),
            "register_center_panel_actions must register a Toggle handler"
        );
        assert!(
            source.contains("register_action(move |workspace, _: &ToggleFocus, window, cx|"),
            "register_center_panel_actions must register a ToggleFocus handler"
        );
        assert!(
            source.contains("focus_handle(cx).focus(window, cx)"),
            "the Toggle path must focus the newly created panel"
        );
        assert!(
            source.contains("workspace.item_of_type::<P>(cx)"),
            "both actions must find a panel in any split, not only the active pane"
        );
        assert!(
            source.contains("build: impl Fn") && source.contains("+ Clone + 'static"),
            "the builder must support captured state and cloning across workspaces"
        );
        assert!(
            source.contains("let build = build.clone();"),
            "each workspace action must receive its own builder clone"
        );
        assert!(
            !source.contains("active_pane()"),
            "the active-pane-only lookup must be gone"
        );
    }
}

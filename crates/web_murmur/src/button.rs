use gpui::{App, Context, Entity, WeakEntity, Window};
use ui::prelude::*;
use ui::{Clickable, IconButton, IconName, IconSize, Tooltip};
use workspace::{HideStatusItem, ItemHandle, StatusItemView, Workspace};

use crate::capture;

pub struct MurmurButton {
    workspace: WeakEntity<Workspace>,
}

impl MurmurButton {
    pub fn new(workspace: &Entity<Workspace>) -> Self {
        Self {
            workspace: workspace.downgrade(),
        }
    }
}

impl StatusItemView for MurmurButton {
    fn set_active_pane_item(
        &mut self,
        _active_pane_item: Option<&dyn ItemHandle>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn hide_setting(&self, _cx: &App) -> Option<HideStatusItem> {
        None
    }
}

impl Render for MurmurButton {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.clone();
        IconButton::new("murmur-button", IconName::SignalMedium)
            .icon_size(IconSize::Small)
            .tooltip(Tooltip::text("Murmur clipboard to Curator"))
            .on_click(move |_, window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    capture::murmur_clipboard(workspace, window, cx);
                }
            })
    }
}

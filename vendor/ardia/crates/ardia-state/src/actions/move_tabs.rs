use super::{ActionError, HashSet, TabId, Tx, WindowId};

impl Tx<'_> {
    pub(super) fn move_tabs(
        &mut self,
        ids: &[TabId],
        window: &WindowId,
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        self.require_window(window)?;
        let mut moving = Vec::with_capacity(ids.len());
        let mut seen = (ids.len() > 8).then(|| HashSet::with_capacity(ids.len()));
        for id in ids {
            let duplicate = match &mut seen {
                Some(set) => !set.insert(id),
                None => moving.contains(id),
            };
            if duplicate {
                continue;
            }
            if self.require_listed_tab(id)?.window_id != *window {
                return Err(ActionError::Invalid(
                    "tabs only move together inside their own window",
                ));
            }
            moving.push(id.clone());
        }
        if let Some(w) = self.window_mut(window) {
            if let Some(seen) = seen {
                w.tab_ids.retain(|t| !seen.contains(t));
            } else {
                w.tab_ids.retain(|t| !moving.contains(t));
            }
            let at = before
                .and_then(|b| w.tab_ids.iter().position(|t| t == b))
                .unwrap_or(w.tab_ids.len());
            w.tab_ids.splice(at..at, moving.iter().cloned());
        }
        self.sidebar_moves.extend(moving);
        self.reorder_window(window);
        Ok(())
    }
}

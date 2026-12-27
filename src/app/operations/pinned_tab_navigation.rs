use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use crate::tabs::TabManager;

pub(crate) struct PendingNavigation {
    workspace: usize,
    inner_tab: Option<usize>,
    source_path: String,
    panel: ActivePanel,
    destination: String,
}

impl ImageViewerApp {
    pub(crate) fn active_path_is_pinned(&self) -> bool {
        let panel = if self.in_inactive_panel_context {
            self.dual_panel_active.other()
        } else {
            self.dual_panel_active
        };
        self.panel_path_is_pinned(panel)
    }

    pub(super) fn panel_path_is_pinned(&self, panel: ActivePanel) -> bool {
        if self.dual_panel_enabled {
            self.tab_manager
                .active()
                .dual_panel_tabs
                .as_ref()
                .and_then(|tabs| tabs.panel(panel).active())
                .is_some_and(|tab| tab.pinned)
        } else {
            self.tab_manager.active().pinned
        }
    }

    /// Returns true even at the tab limit: the locked source must stay untouched.
    pub(crate) fn redirect_pinned_navigation(&mut self, path: &str) -> bool {
        if path == self.navigation_state.current_path || !self.active_path_is_pinned() {
            return false;
        }
        self.navigation_state.path_input = self.navigation_state.current_path.clone();
        if self.in_inactive_panel_context
            || crate::ui::new_tab_request::is_rendering_panel(&self.ui_ctx)
        {
            // Applying a tab while rendering could corrupt either pane's live
            // state. Consume this only after both panes finish rendering.
            let panel = if self.in_inactive_panel_context {
                self.dual_panel_active.other()
            } else {
                self.dual_panel_active
            };
            let workspace = self.tab_manager.active();
            self.pending_pinned_navigation = Some(PendingNavigation {
                workspace: workspace.id,
                inner_tab: workspace
                    .dual_panel_tabs
                    .as_ref()
                    .and_then(|tabs| tabs.panel(panel).active())
                    .map(|tab| tab.id),
                source_path: self.navigation_state.current_path.clone(),
                panel,
                destination: path.to_string(),
            });
        } else {
            self.open_pinned_destination(self.dual_panel_active, path);
        }
        true
    }

    pub(crate) fn process_pending_pinned_navigation(&mut self) {
        if self.in_inactive_panel_context || self.tab_navigation_blocked() {
            return;
        }
        if let Some(request) = self.pending_pinned_navigation.take() {
            let workspace = self.tab_manager.active();
            let inner = workspace
                .dual_panel_tabs
                .as_ref()
                .and_then(|tabs| tabs.panel(request.panel).active())
                .map(|tab| tab.id);
            let path = if self.dual_panel_enabled && request.panel != self.dual_panel_active {
                self.dual_panel_inactive_path()
            } else {
                Some(self.navigation_state.current_path.as_str())
            };
            if workspace.id == request.workspace
                && inner == request.inner_tab
                && path == Some(request.source_path.as_str())
            {
                self.open_pinned_destination(request.panel, &request.destination);
            }
        }
    }

    pub(super) fn open_pinned_destination(&mut self, panel: ActivePanel, path: &str) {
        // Activating an existing workspace can change the panel mode. Keep
        // both the count and the insertion point tied to the original strip.
        let strip = self.dual_panel_enabled.then_some(panel);
        let source = if let Some(panel) = strip {
            self.tab_manager
                .active()
                .dual_panel_tabs
                .as_ref()
                .map(|tabs| {
                    let set = tabs.panel(panel);
                    (set.active_tab, set.tabs.len())
                })
        } else {
            Some((self.tab_manager.active_tab, self.tab_manager.tabs.len()))
        };
        let Some((source, count)) = source else {
            return;
        };
        if self.tab_navigation_blocked() {
            return;
        }
        // Navigation redirected by a pinned tab must still reach its destination.
        if !self.open_locations_in_new_tabs(
            panel,
            &[path.to_owned()],
            !self.tab_preferences.activate_new_tabs,
        ) {
            return;
        }
        if position_new_destination(&mut self.tab_manager, strip, source, count) {
            self.save_preferences();
        } else if let Some(target) = self.pending_select_path.clone() {
            // A reused listing may already be complete, with no rebuild left
            // to reveal the requested file or the folder we just left.
            if self.select_item_by_path(&target) {
                self.pending_select_path = None;
            }
        }
    }
}

fn position_new_destination(
    manager: &mut TabManager,
    strip: Option<ActivePanel>,
    source: usize,
    count: usize,
) -> bool {
    if let Some(panel) = strip {
        let Some(tabs) = manager.active_mut().dual_panel_tabs.as_mut() else {
            return false;
        };
        let set = tabs.panel_mut(panel);
        if set.tabs.len() <= count {
            return false;
        }
        let boundary = set.tabs.iter().take_while(|tab| tab.pinned).count();
        set.move_tab_to_gap(set.active_tab, (source + 1).max(boundary));
    } else {
        if manager.tabs.len() <= count {
            return false;
        }
        let boundary = manager.tabs.iter().take_while(|tab| tab.pinned).count();
        manager.move_tab_to_gap(manager.active_tab, (source + 1).max(boundary));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};

    #[test]
    fn reusing_a_split_workspace_from_a_pinned_tab_preserves_its_inner_order() {
        let mut manager = TabManager::new_at_path("C:\\");
        manager.active_mut().pinned = true;
        manager.new_tab_at("D:\\");
        let mut tabs = DualPanelTabs::new(snapshot("F:\\"), snapshot("E:\\"));
        tabs.add_background_tab(ActivePanel::Left, snapshot("G:\\"));
        tabs.add_tab(ActivePanel::Left, snapshot("D:\\"));
        manager.active_mut().dual_panel_tabs = Some(tabs);
        manager.active_mut().dual_panel_enabled = true;
        manager.switch_to(0);
        let count = manager.tabs.len();
        manager.switch_to(manager.matching_tab(None, "D:\\").unwrap());
        assert!(!position_new_destination(&mut manager, None, 0, count));
        let left = &manager.active().dual_panel_tabs.as_ref().unwrap().left;
        assert_eq!(left.active_tab, 2);
        assert_eq!(left.tabs[0].snapshot.path, "F:\\");
        assert_eq!(left.tabs[1].snapshot.path, "G:\\");
        assert_eq!(left.tabs[2].snapshot.path, "D:\\");
    }

    #[test]
    fn only_an_appended_tab_moves_next_to_the_pinned_source() {
        let mut manager = TabManager::new_at_path("C:\\");
        manager.active_mut().pinned = true;
        manager.new_background_tab_at("D:\\");
        manager.new_tab_at("E:\\");
        assert!(position_new_destination(&mut manager, None, 0, 2));
        assert_eq!(manager.active_tab, 1);
        assert_eq!(manager.active().path, "E:\\");
        let mut tabs = DualPanelTabs::new(snapshot("C:\\"), snapshot("D:\\"));
        tabs.right.tabs[0].pinned = true;
        tabs.add_background_tab(ActivePanel::Right, snapshot("E:\\"));
        tabs.add_tab(ActivePanel::Right, snapshot("F:\\"));
        manager.active_mut().dual_panel_tabs = Some(tabs);
        let strip = Some(ActivePanel::Right);
        assert!(!position_new_destination(&mut manager, strip, 0, 3));
        assert!(position_new_destination(&mut manager, strip, 0, 2));
        let right = &manager.active().dual_panel_tabs.as_ref().unwrap().right;
        assert_eq!(right.active_tab, 1);
        assert_eq!(right.tabs[1].snapshot.path, "F:\\");
    }
}

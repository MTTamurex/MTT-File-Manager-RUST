use super::TabManager;
use crate::app::dual_panel::ActivePanel;
use crate::domain::tab_appearance::TabAppearance;
use crate::domain::{file_tag::normalize_tag_path_key, special_paths::is_virtual_path};
use std::path::Path;

/// Stable IDs, so a reorder or a closed tab cannot redirect a pending edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabTarget {
    pub workspace: usize,
    pub panel: Option<(ActivePanel, usize)>,
}

impl TabTarget {
    pub fn set_appearance(self, manager: &mut TabManager, mut appearance: TabAppearance) -> bool {
        let Some((workspace, panel)) = self.resolve(manager) else {
            return false;
        };
        let tab = &mut manager.tabs[workspace];
        let current = if let Some((side, index)) = panel {
            let Some(tabs) = &mut tab.dual_panel_tabs else {
                return false;
            };
            &mut tabs.panel_mut(side).tabs[index].appearance
        } else {
            &mut tab.appearance
        };
        appearance.name = TabAppearance::normalized_name(&appearance.name);
        if *current == appearance {
            return false;
        }
        *current = appearance;
        true
    }

    pub fn resolve(self, manager: &TabManager) -> Option<(usize, Option<(ActivePanel, usize)>)> {
        let index = manager
            .tabs
            .iter()
            .position(|tab| tab.id == self.workspace)?;
        let tab = &manager.tabs[index];
        let panel = if let Some((side, id)) = self.panel {
            if !tab.dual_panel_enabled {
                return None;
            }
            let set = tab.dual_panel_tabs.as_ref()?.panel(side);
            Some((side, set.tabs.iter().position(|entry| entry.id == id)?))
        } else {
            None
        };
        Some((index, panel))
    }
}

impl TabManager {
    /// Call after syncing the live locations. Only the requested strip owns
    /// the new tab; a matching folder on the other side is independent.
    pub(crate) fn matching_tab(&self, panel: Option<ActivePanel>, path: &str) -> Option<usize> {
        let matches = |candidate: &str| same_location(candidate, path);
        if let Some(panel) = panel {
            let set = self.active().dual_panel_tabs.as_ref()?.panel(panel);
            if set.active().is_some_and(|tab| matches(&tab.snapshot.path)) {
                return Some(set.active_tab);
            }
            set.tabs.iter().position(|tab| matches(&tab.snapshot.path))
        } else if matches(&self.active().path) {
            Some(self.active_tab)
        } else {
            self.tabs.iter().position(|tab| matches(&tab.path))
        }
    }
}

fn same_location(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if is_virtual_path(a) || is_virtual_path(b) {
        return false;
    }
    // Windows path comparison without probing the filesystem or following links.
    let left = normalize_tag_path_key(Path::new(a));
    let right = normalize_tag_path_key(Path::new(b));
    Path::new(&left) == Path::new(&right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::special_paths::tag_view_path;
    use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};

    #[test]
    fn editing_a_reordered_background_tab_preserves_the_active_tab_and_path() {
        let mut manager = TabManager::new_at_path("C:\\");
        let mut panels = DualPanelTabs::new(snapshot("C:\\"), snapshot("D:\\"));
        panels.add_background_tab(ActivePanel::Right, snapshot("E:\\"));
        let target = TabTarget {
            workspace: manager.active().id,
            panel: Some((ActivePanel::Right, panels.right.tabs[1].id)),
        };
        panels.right.move_tab_to_gap(1, 0);
        manager.active_mut().dual_panel_enabled = true;
        manager.active_mut().dual_panel_tabs = Some(panels);
        manager.new_tab_at("F:\\");
        assert!(target.set_appearance(
            &mut manager,
            TabAppearance {
                name: "   Project  ".into(),
                color: Some([1, 2, 3]),
            }
        ));
        let right = &manager.tabs[0].dual_panel_tabs.as_ref().unwrap().right;
        assert_eq!(right.active_tab, 1);
        assert_eq!(right.tabs[0].appearance.name, "Project");
        assert_eq!(right.tabs[0].snapshot.path, "E:\\");
        assert!(right.tabs[1].appearance.is_default());
        assert_eq!(manager.active_tab, 1);
        assert!(manager.active().appearance.is_default());
        assert!(target.set_appearance(&mut manager, TabAppearance::default()));
        assert!(!target.set_appearance(&mut manager, TabAppearance::default()));
    }

    #[test]
    fn targets_follow_ids_and_reject_closed_or_dormant_tabs() {
        let mut manager = TabManager::new_at_path("C:\\");
        manager.new_tab_at("D:\\");
        let workspace = manager.active().id;
        manager.active_mut().dual_panel_enabled = true;
        manager.active_mut().dual_panel_tabs =
            Some(DualPanelTabs::new(snapshot("C:\\"), snapshot("D:\\")));
        let target = TabTarget {
            workspace,
            panel: Some((ActivePanel::Right, 1)),
        };
        assert_eq!(
            target.resolve(&manager),
            Some((1, Some((ActivePanel::Right, 0))))
        );
        manager.move_tab_left();
        assert_eq!(
            target.resolve(&manager),
            Some((0, Some((ActivePanel::Right, 0))))
        );
        manager.active_mut().dual_panel_enabled = false;
        assert!(target.resolve(&manager).is_none());
        manager.close_active_tab();
        assert!(TabTarget {
            workspace,
            panel: None
        }
        .resolve(&manager)
        .is_none());
    }

    #[test]
    fn matches_windows_spelling_but_keeps_distinct_folders_and_virtual_views() {
        assert!(same_location(r"\\?\C:\Folder\Á", "c:/folder/á/"));
        assert!(same_location(r"\\server\share\", r"\\SERVER\share"));
        assert!(!same_location(r"C:\Folder", r"D:\Folder"));
        assert!(!same_location(r"C:\Folder", r"C:\Folder 2"));
        assert!(!same_location(&tag_view_path(1), &tag_view_path(2)));
        assert!(same_location(&tag_view_path(1), &tag_view_path(1)));
    }

    #[test]
    fn prefers_current_duplicate_and_works_at_capacity_without_changing_tabs() {
        let mut manager = TabManager::new_at_path("C:\\");
        manager.new_tab_at("C:\\");
        while manager.can_add_tab() {
            manager.new_background_tab_at("D:\\");
        }
        assert_eq!(manager.matching_tab(None, "c:/"), Some(1));
        assert_eq!(manager.matching_tab(None, "D:\\"), Some(2));
        assert_eq!(manager.active_tab, 1);
    }

    #[test]
    fn each_strip_looks_up_its_own_tabs() {
        use ActivePanel::{Left, Right};
        let mut manager = TabManager::new_at_path("C:\\");
        let mut panels = DualPanelTabs::new(snapshot("C:\\"), snapshot("D:\\"));
        panels.add_background_tab(Left, snapshot("E:\\"));
        manager.active_mut().dual_panel_tabs = Some(panels);
        assert_eq!(manager.matching_tab(Some(Left), "E:\\"), Some(1));
        assert_eq!(manager.matching_tab(Some(Right), "E:\\"), None);
        assert_eq!(manager.matching_tab(None, "E:\\"), None);
        assert_eq!(manager.matching_tab(Some(Right), "D:\\"), Some(0));
    }
}

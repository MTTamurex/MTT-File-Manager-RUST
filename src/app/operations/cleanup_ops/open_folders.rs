//! Protect open panels and tabs at confirmation. Build the set once per
//! review, even when the selection contains thousands of cache entries.

use crate::app::dual_panel::ActivePanel;
use crate::app::operations::clipboard_ops::normalize_path_for_hierarchy;
use crate::app::state::ImageViewerApp;
use crate::domain::cleanup::CleanupCandidate;
use crate::tabs::TabManager;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub(super) fn open_paths(app: &ImageViewerApp) -> Vec<PathBuf> {
    // The active workspace's stored path only updates on tab switches. Use
    // its live panels plus the stored paths of the background workspaces.
    let active = Path::new(&app.navigation_state.current_path);
    let other = app
        .dual_panel_inactive_state
        .as_ref()
        .map(|panel| Path::new(&panel.path));
    let stored = stored_paths(
        &app.tab_manager,
        app.dual_panel_enabled,
        app.dual_panel_active,
    );
    std::iter::once(active)
        .chain(other)
        .chain(stored)
        .filter(|path| path.is_absolute())
        .map(Path::to_owned)
        .collect()
}

pub(super) fn includes_open_folder(open: &[PathBuf], selected: &[CleanupCandidate]) -> bool {
    let protected = protected_paths(open.iter().map(PathBuf::as_path));
    selected
        .iter()
        .any(|item| protected.contains(Path::new(&normalize_path_for_hierarchy(&item.path))))
}

/// An archive open in a hidden tab protects the archive file and its parents,
/// even though the virtual folder has no directory listing cache of its own.
fn stored_paths(tabs: &TabManager, dual: bool, focused: ActivePanel) -> Vec<&Path> {
    let mut paths = Vec::new();
    for (index, workspace) in tabs.tabs.iter().enumerate() {
        let active = index == tabs.active_tab;
        if !active {
            paths.push(Path::new(&workspace.path));
        }
        if !active || !dual {
            if let Some(other) = &workspace.dual_panel_inactive_state {
                paths.push(Path::new(&other.path));
            }
        }
        let Some(panels) = &workspace.dual_panel_tabs else {
            continue;
        };
        for side in [ActivePanel::Left, ActivePanel::Right] {
            let panel = panels.panel(side);
            for (index, tab) in panel.tabs.iter().enumerate() {
                // In single-panel mode the pinned tab resumes its own folder
                // when dual panels return, independently of live navigation.
                let live = active
                    && index == panel.active_tab
                    && (dual || (side == focused && !tab.pinned));
                if !live {
                    paths.push(Path::new(&tab.snapshot.path));
                }
            }
        }
    }
    paths
}

fn protected_paths<'a>(open: impl Iterator<Item = &'a Path>) -> HashSet<PathBuf> {
    let mut protected = HashSet::new();
    for path in open {
        let normalized = normalize_path_for_hierarchy(path);
        let path = Path::new(&normalized);
        if !path.is_absolute() {
            continue;
        }
        // On Windows absolute() resolves ".." without opening anything,
        // including when a network tab is offline or points into an archive.
        let absolute = std::path::absolute(path).ok();
        for ancestor in absolute.as_deref().unwrap_or(path).ancestors() {
            if !protected.insert(ancestor.to_owned()) {
                // Its parents were inserted with the first copy.
                break;
            }
        }
    }
    protected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};

    #[test]
    fn cleanup_protects_hidden_archives_and_dormant_pins_but_ignores_stale_live_paths() {
        let mut tabs = TabManager::new_at_path(r"C:\Temp\Background");
        tabs.active_mut().dual_panel_inactive_state = Some(snapshot(r"C:\Temp\Other"));
        tabs.new_tab_at(r"C:\Temp\Stale");
        let mut panels =
            DualPanelTabs::new(snapshot(r"C:\Temp\Pinned"), snapshot(r"C:\Temp\Right"));
        panels.left.tabs[0].pinned = true;
        panels
            .add_background_tab(ActivePanel::Left, snapshot(r"C:\Temp\Archive.zip\Folder"))
            .unwrap();
        tabs.active_mut().dual_panel_tabs = Some(panels);

        for dual in [false, true] {
            let paths = stored_paths(&tabs, dual, ActivePanel::Left);
            let protected = protected_paths(paths.into_iter());
            for name in ["background", "other", "archive.zip"] {
                assert!(protected.contains(&Path::new(r"c:\temp").join(name)));
            }
            assert!(!protected.contains(Path::new(r"c:\temp\stale")));
            assert_eq!(protected.contains(Path::new(r"c:\temp\pinned")), !dual);
            assert_eq!(protected.contains(Path::new(r"c:\temp\right")), !dual);
        }
    }

    #[test]
    fn cleanup_protects_open_folders_and_ancestors_across_windows_path_spellings() {
        let protected = protected_paths(
            [
                Path::new(r"\\?\C:\Temp\Cache\Folder\"),
                Path::new(r"c:/temp//another/./child"),
                Path::new(r"C:\Other\..\Temp\Relative\Child"),
                Path::new(r"\\?\UNC\Server\Share\Temp\Archive.zip\Folder"),
            ]
            .into_iter(),
        );
        for path in [
            r"C:\Temp\Cache",
            r"C:\TEMP\cache\folder",
            r"C:\Temp\Another",
            r"C:\Temp\Relative",
            r"\\server\share\Temp\archive.zip",
        ] {
            assert!(protected.contains(Path::new(&normalize_path_for_hierarchy(Path::new(path)))));
        }
        assert!(!protected.contains(Path::new(r"c:\temp\cache2")));
        assert!(!protected.contains(Path::new(r"c:\other")));
        assert!(!protected.contains(Path::new(r"c:\temp\cache\file.tmp")));
    }
}

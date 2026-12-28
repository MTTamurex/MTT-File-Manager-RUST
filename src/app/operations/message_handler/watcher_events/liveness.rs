use super::super::dual_panel_events::probed_folder_key;
use super::{listing_probe_path, same_reload_folder, ImageViewerApp, NavigationState};
use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::{LivenessReload, PendingLivenessProbes};
use crate::application::navigation::NavigationHistory;
use crate::domain::special_paths::is_virtual_path;
use crate::tabs::TabManager;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

pub(super) fn sync_visible<'a>(
    pending: &mut PendingLivenessProbes,
    current: &'a str,
    dual_panel_enabled: bool,
    inactive: Option<&'a PanelSnapshot>,
) -> [Option<Cow<'a, Path>>; 2] {
    let current = listing_probe_path(current);
    let inactive = inactive
        .filter(|panel| dual_panel_enabled && !panel.is_computer_view && !panel.is_recycle_bin_view)
        .and_then(|panel| listing_probe_path(&panel.path));
    let visible = [current.as_deref(), inactive.as_deref()];
    for slot in pending {
        let Some((path, _)) = slot else { continue };
        if !visible.contains(&Some(path.as_path()))
            && !visible
                .into_iter()
                .flatten()
                .any(|view| same_reload_folder(view, path))
        {
            *slot = None;
        }
    }
    [current, inactive]
}

// A focus switch can promote an inactive probe to a reload. Keep the original
// worker spelling for take_reload even if the view now uses a device alias.
pub(super) fn begin_probe(
    pending: &mut PendingLivenessProbes,
    path: Cow<'_, Path>,
    reload: bool,
    send: impl FnOnce(PathBuf) -> bool,
) -> bool {
    let reload = if reload {
        LivenessReload::OnReply
    } else {
        LivenessReload::None
    };
    if let Some((_, reload_if_alive)) = pending
        .iter_mut()
        .flatten()
        .find(|(sent, _)| same_reload_folder(sent, &path))
    {
        if *reload_if_alive == LivenessReload::None {
            *reload_if_alive = reload;
        }
        return false;
    }
    let Some(slot) = pending.iter_mut().find(|slot| slot.is_none()) else {
        return false;
    };
    if !send(path.to_path_buf()) {
        return false;
    }
    *slot = Some((path.into_owned(), reload));
    true
}

pub(super) fn take_reload(pending: &mut PendingLivenessProbes, result: &Path) -> bool {
    // Taking a queued probe releases the panel requests in watcher_reload.
    // Only an unqueued request needs dispatch by path here.
    pending
        .iter_mut()
        .find(|slot| slot.as_ref().is_some_and(|(sent, _)| sent == result))
        .and_then(Option::take)
        .is_some_and(|(_, reload)| reload == LivenessReload::OnReply)
}

#[derive(Debug, PartialEq, Eq)]
enum PanelRecovery {
    Keep,
    Redirect,
    ReloadParent,
}

// Saved tabs fall back to their remaining history. Decide both live actions
// before navigation makes a redirected panel look like a view of the parent.
fn prune_probe_histories(
    vanished: &Path,
    current: &mut NavigationState,
    inactive: Option<&mut PanelSnapshot>,
    tabs: &mut TabManager,
) -> (PanelRecovery, PanelRecovery) {
    use PanelRecovery::*;

    let root = probed_folder_key(vanished);
    let under_root = |view: &str| probed_folder_key(Path::new(view)).starts_with(&root);
    let prune = |history: &mut NavigationHistory| {
        history.remove_matching_paths(|view| !is_virtual_path(view) && under_root(view))
    };
    prune(&mut current.navigation);
    tabs.prune_histories(prune);

    let parent = vanished.parent().filter(|p| !p.as_os_str().is_empty());
    let action = |view: &str, special: bool| {
        if special || is_virtual_path(view) {
            Keep
        } else if under_root(view) {
            Redirect
        } else if parent.is_some_and(|p| same_reload_folder(p, Path::new(view))) {
            ReloadParent
        } else {
            Keep
        }
    };
    let active = action(
        &current.current_path,
        current.is_computer_view || current.is_recycle_bin_view,
    );
    let inactive = inactive.map_or(Keep, |panel| {
        prune(&mut panel.navigation);
        action(
            &panel.path,
            panel.is_computer_view || panel.is_recycle_bin_view,
        )
    });
    (active, inactive)
}

impl ImageViewerApp {
    pub(super) fn recover_vanished_probe(&mut self, path: PathBuf) {
        use PanelRecovery::*;

        self.invalidate_probed_subtree(&path);
        let (current, inactive) = prune_probe_histories(
            &path,
            &mut self.navigation_state,
            self.dual_panel_inactive_state
                .as_mut()
                .filter(|_| self.dual_panel_enabled),
            &mut self.tab_manager,
        );
        // The parent was already invalidated for both readers. The watcher
        // queue coalesces active reloads and waits for any in-flight load.
        match current {
            Redirect => self.drain_pending_notify_events_after_folder_vanished(),
            ReloadParent => self.request_watcher_auto_reload(),
            Keep => {}
        }
        match inactive {
            Redirect => {
                self.navigate_inactive_panel_to_parent_of_deleted_path(&path);
            }
            ReloadParent => {
                self.with_inactive_panel(Self::reload_folder_for_inactive);
            }
            Keep => {}
        }
        self.sync_thumbnail_generation_gate();
        if current == Redirect {
            self.navigate_to_parent_after_removal(&path);
        }
    }
}

#[cfg(test)]
mod recovery_tests;

#[cfg(test)]
mod tests {
    use super::super::current_panel_matches_probe;
    use super::*;
    use crate::tabs::test_panel_snapshot as snapshot;

    fn assert_merged(pending: &mut PendingLivenessProbes, path: Cow<'_, Path>, reload: bool) {
        assert!(!begin_probe(pending, path, reload, |_| panic!(
            "duplicate liveness probe"
        )));
    }

    #[test]
    fn another_remove_and_focus_restore_do_not_turn_queued_work_into_a_direct_reload() {
        let sent = Path::new(r"\\?\UNC\server\share\Folder");
        let alias = Path::new(r"\\server\share\Folder");
        let mut pending = [Some((sent.to_owned(), LivenessReload::Queued)), None];
        assert_merged(&mut pending, alias.into(), true);
        assert_merged(&mut pending, sent.into(), false);
        assert!(!take_reload(&mut pending, alias));
        assert!(matches!(pending[0], Some((_, LivenessReload::Queued))));
        assert!(!take_reload(&mut pending, sent));
        assert!(pending.iter().all(Option::is_none));
    }

    #[test]
    fn case_siblings_send_both_requests_and_keep_the_original_reload_after_focus_changes() {
        let mut pending = [None, None];
        let upper = r"\\?\C:\Folder\A";
        let lower = snapshot(r"C:\Folder\a");
        let [current, inactive] = sync_visible(&mut pending, upper, true, Some(&lower));
        for (view, expected, reload) in [
            (current, upper, true),
            (inactive, lower.path.as_str(), false),
        ] {
            assert!(begin_probe(
                &mut pending,
                view.unwrap(),
                reload,
                |path| path.as_os_str() == Path::new(expected).as_os_str()
            ));
        }

        let other = snapshot(r"\??\C:\Folder\A");
        let [active, inactive] = sync_visible(&mut pending, &lower.path, true, Some(&other));
        assert_merged(&mut pending, active.unwrap(), false);
        assert_merged(&mut pending, inactive.unwrap(), false);
        assert!(!take_reload(&mut pending, Path::new(&other.path)));
        assert!(!take_reload(&mut pending, Path::new(&lower.path)));
        assert!(take_reload(&mut pending, Path::new(upper)));
    }

    #[test]
    fn a_retired_probe_cannot_target_the_remaining_case_sibling() {
        let mut pending = [None, None];
        let sent = Path::new(r"C:\Folder\A");
        assert!(begin_probe(&mut pending, sent.into(), true, |_| true));
        let nav = NavigationState::new(r"D:\Other".into(), false);
        let sibling = snapshot(r"C:\Folder\a");
        let [_, inactive] = sync_visible(&mut pending, &nav.current_path, true, Some(&sibling));
        assert!(!take_reload(&mut pending, sent));
        assert!(!current_panel_matches_probe(&nav, sent));
        assert!(!same_reload_folder(inactive.as_deref().unwrap(), sent));
    }

    #[test]
    fn listing_drift_suppression_and_routing_keep_component_case() {
        for (current, alias, distinct) in [
            (r"C:\Folder\A", r"\\?\c:\Folder\A\", r"C:\Folder\a"),
            (r"C:\Folder\A", "c:/Folder/./A/", r"C:\folder\A"),
            (
                r"\\server\share\A",
                r"\\?\UNC\server\share\A",
                r"\\server\share\a",
            ),
            ("D:", r"D:\", "D:folder"),
        ] {
            let nav = NavigationState::new(current.into(), false);
            assert!(current_panel_matches_probe(&nav, Path::new(alias)));
            assert!(!current_panel_matches_probe(&nav, Path::new(distinct)));
        }
    }

    #[test]
    fn drive_root_probe_and_pending_reload_follow_the_same_listing() {
        let mut pending = [None, None];
        let root = Path::new(r"D:\");
        let request = listing_probe_path("D:").unwrap();
        assert!(begin_probe(&mut pending, request, false, |path| path == root));
        assert_merged(&mut pending, root.into(), true);
        assert!(!take_reload(&mut pending, Path::new("D:")));
        assert!(take_reload(&mut pending, root));
        assert!(pending.iter().all(Option::is_none));

        assert_eq!(
            listing_probe_path("D:folder").as_deref(),
            Some(Path::new("D:folder"))
        );
        assert!(listing_probe_path(r"\\server").is_none());
    }

    #[test]
    fn only_the_matching_probe_can_take_a_reload_after_a_focus_switch() {
        let left = snapshot(r"C:\Data\Left");
        let right = Path::new(r"D:\Right");
        for reload_right in [false, true] {
            for right_first in [false, true] {
                let mut pending = [None, None];
                let first = listing_probe_path(&left.path).unwrap();
                assert!(begin_probe(&mut pending, first, true, |_| true));

                // Focus moves to the right and starts a new probe before the left replies.
                let [active, inactive] = sync_visible(&mut pending, r"D:\Right", true, Some(&left));
                assert!(begin_probe(
                    &mut pending,
                    active.unwrap(),
                    reload_right,
                    |path| path == right
                ));
                assert_merged(&mut pending, inactive.unwrap(), false);
                assert!(!take_reload(&mut pending, Path::new(r"D:\Other")));

                let mut replies = [(Path::new("c:/Data/./Left/"), true), (right, reload_right)];
                if right_first {
                    replies.reverse();
                }
                for (path, expected) in replies {
                    assert_eq!(take_reload(&mut pending, path), expected);
                    assert!(!take_reload(&mut pending, path));
                }
                assert!(pending.iter().all(Option::is_none));
            }
        }
    }

    #[test]
    fn a_pending_inactive_probe_accepts_a_reload_when_it_gains_focus() {
        let mut pending = [None, None];
        let left = snapshot("D:");
        let right = snapshot(r"\\?\UNC\server\share\Folder\");
        let [active, inactive] = sync_visible(&mut pending, &left.path, true, Some(&right));
        assert!(begin_probe(&mut pending, active.unwrap(), true, |_| true));
        assert!(begin_probe(
            &mut pending,
            inactive.unwrap(),
            false,
            |path| path.as_os_str() == Path::new(&right.path).as_os_str()
        ));

        let [active, inactive] = sync_visible(&mut pending, &right.path, true, Some(&left));
        assert_merged(&mut pending, active.unwrap(), true);
        assert_merged(&mut pending, inactive.unwrap(), false);
        assert!(take_reload(&mut pending, Path::new(&right.path)));
        assert!(take_reload(&mut pending, Path::new(r"D:\")));
    }

    #[test]
    fn a_failed_send_can_retry_without_disturbing_the_other_folder() {
        let mut pending = [None, None];
        let left = Path::new(r"C:\Left");
        let right = Path::new(r"D:\Right");
        assert!(begin_probe(&mut pending, left.into(), true, |_| true));
        assert!(!begin_probe(&mut pending, right.into(), true, |_| false));
        assert!(begin_probe(&mut pending, right.into(), false, |_| true));
        assert!(!take_reload(&mut pending, right));
        assert!(take_reload(&mut pending, left));
    }

    #[test]
    fn navigation_and_closing_the_second_panel_retire_only_invisible_probes() {
        let mut pending = [None, None];
        let relative = snapshot("D:folder");
        let [active, inactive] = sync_visible(&mut pending, "D:", true, Some(&relative));
        assert!(begin_probe(&mut pending, active.unwrap(), true, |_| true));
        assert!(begin_probe(&mut pending, inactive.unwrap(), true, |_| true));

        let [active, _] = sync_visible(&mut pending, r"D:\folder", true, Some(&relative));
        assert!(begin_probe(&mut pending, active.unwrap(), true, |_| true));
        assert!(!take_reload(&mut pending, Path::new(r"D:\")));
        assert_merged(&mut pending, Path::new("D:folder").into(), false);

        let _ = sync_visible(&mut pending, r"D:\folder", false, Some(&relative));
        assert!(!take_reload(&mut pending, Path::new("D:folder")));
        assert!(take_reload(&mut pending, Path::new(r"D:\folder")));
    }
}

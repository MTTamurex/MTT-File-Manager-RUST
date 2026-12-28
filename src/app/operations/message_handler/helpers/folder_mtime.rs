use super::super::probe_paths::listing_probe_path;
use crate::app::state::ImageViewerApp;
use crate::domain::file_tag::normalize_tag_path_key;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MTIME_SORT_COOLDOWN: Duration = Duration::from_secs(3);

// Queue normalized child keys once. Only the navigation side expands a bare
// drive to its root, and the loader still receives the panel's own spelling.
pub(super) fn path_key(path: &Path) -> PathBuf {
    PathBuf::from(normalize_tag_path_key(path))
}

// Views and results follow focus (current, inactive). Even when reloads are
// blocked, discard children whose parent has left both visible listings.
fn take_due(
    pending: &mut Vec<(PathBuf, Instant)>,
    due_by: Option<Instant>,
    views: [Option<&str>; 2],
    [current_loading, inactive_loading]: [bool; 2],
) -> [Option<PathBuf>; 2] {
    let [current_path, inactive_path] = views.map(|view| view.and_then(listing_probe_path));
    let current_key = current_path.as_deref().map(path_key);
    let inactive_key = inactive_path.as_deref().map(path_key);
    let mut reload_current = false;
    let mut reload_inactive = false;

    pending.retain(|(child_key, at)| {
        let Some(parent) = child_key.parent() else {
            return false;
        };
        let current = current_key.as_deref() == Some(parent);
        let inactive = inactive_key.as_deref() == Some(parent);
        if !current && !inactive {
            return false;
        }
        // Invalidating a shared parent would also retire the other pane's read.
        if due_by.is_none_or(|now| now < *at)
            || (current && current_loading)
            || (inactive && inactive_loading)
        {
            return true;
        }
        reload_current |= current;
        reload_inactive |= inactive;
        false
    });

    [
        current_path.filter(|_| reload_current).map(Cow::into_owned),
        inactive_path
            .filter(|_| reload_inactive)
            .map(Cow::into_owned),
    ]
}

impl ImageViewerApp {
    pub(in crate::app::operations) fn reset_mtime_rechecks_on_navigation(
        pending: &mut Vec<(PathBuf, Instant)>,
        dual_panel_enabled: bool,
    ) {
        // The other pane may still show the parent. Let take_due prune the
        // queue after both panel paths are available again.
        if !dual_panel_enabled {
            pending.clear();
        }
    }

    pub(in crate::app::operations::message_handler) fn process_pending_folder_mtime_rechecks(
        &mut self,
    ) {
        if self.pending_folder_mtime_recheck.is_empty() {
            return;
        }

        let now = Instant::now();
        let allowed = now >= self.last_folder_mtime_sort + MTIME_SORT_COOLDOWN
            && self.file_operation_state.file_ops_in_progress == 0;
        let nav = &self.navigation_state;
        let current = (!nav.is_computer_view && !nav.is_recycle_bin_view)
            .then_some(nav.current_path.as_str());
        let inactive = self.dual_panel_inactive_state.as_ref().filter(|panel| {
            self.dual_panel_enabled && !panel.is_computer_view && !panel.is_recycle_bin_view
        });
        let [current, inactive] = take_due(
            &mut self.pending_folder_mtime_recheck,
            allowed.then_some(now),
            [current, inactive.map(|panel| panel.path.as_str())],
            [
                self.is_loading_folder,
                inactive.is_some_and(|panel| panel.is_loading_folder),
            ],
        );

        // Mark every listing spelling before either worker observes its version.
        if let Some(path) = &current {
            self.invalidate_listing_and_snapshots(path);
        }
        if let Some(path) = &inactive {
            if current.as_ref() != Some(path) {
                self.invalidate_listing_and_snapshots(path);
            }
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }
        if current.is_some() {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
        if current.is_some() || inactive.is_some() {
            self.last_folder_mtime_sort = now;
            self.ui_ctx.request_repaint();
            log::info!(
                "[MTIME-CHECK] Deferred reload (current={}, inactive={})",
                current.is_some(),
                inactive.is_some()
            );
        }

        let cooldown_until = self.last_folder_mtime_sort + MTIME_SORT_COOLDOWN;
        let next = self.pending_folder_mtime_recheck.iter().map(|(_, at)| {
            let deadline = (*at).max(cooldown_until);
            if deadline > now {
                deadline - now + Duration::from_millis(50)
            } else {
                // A due entry is waiting for a file operation or a matching read.
                Duration::from_millis(500)
            }
        });
        if let Some(wait) = next.min() {
            self.ui_ctx.request_repaint_after(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = r"C:\Folder\A";
    const B: &str = r"C:\Folder\B";

    fn recheck(child: impl AsRef<Path>, at: Instant) -> (PathBuf, Instant) {
        (path_key(child.as_ref()), at)
    }

    #[test]
    fn focus_switch_follows_the_parent_even_while_the_new_focus_loads() {
        let now = Instant::now();
        let due = now + Duration::from_secs(2);
        let mut pending = vec![recheck(r"\\?\C:\Folder\A\Child", due)];
        assert_eq!(
            take_due(&mut pending, Some(now), [Some(A), Some(B)], [false; 2]),
            [None, None]
        );
        assert_eq!(
            take_due(&mut pending, Some(due), [Some(A), Some(B)], [true, false]),
            [None, None]
        );
        assert_eq!(
            take_due(&mut pending, Some(due), [Some(B), Some(A)], [true, false]),
            [None, Some(PathBuf::from(A))]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn navigation_after_focus_switch_keeps_the_other_visible_parent_and_deadline() {
        let now = Instant::now();
        let due = now + Duration::from_secs(2);
        let mut pending = vec![recheck(r"\\?\C:\Folder\A\Child", due)];
        for views in [[Some(A), Some(B)], [Some(B), Some(A)]] {
            assert_eq!(
                take_due(&mut pending, Some(now), views, [false; 2]),
                [None, None]
            );
        }

        pending.push(recheck(Path::new(B).join("Child"), due));
        ImageViewerApp::reset_mtime_rechecks_on_navigation(&mut pending, true);
        let views = [Some(r"C:\Folder\C"), Some(A)];
        assert_eq!(
            take_due(&mut pending, Some(now), views, [true, false]),
            [None, None]
        );
        assert_eq!(pending, [recheck("c:/folder/a/child", due)]);
        assert_eq!(
            take_due(&mut pending, Some(due), views, [true, false]),
            [None, Some(PathBuf::from(A))]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn single_panel_navigation_still_discards_the_old_listing_immediately() {
        let mut pending = vec![recheck(Path::new(A).join("Child"), Instant::now())];
        ImageViewerApp::reset_mtime_rechecks_on_navigation(&mut pending, false);
        assert!(pending.is_empty());
    }

    #[test]
    fn tab_switch_discards_hidden_parents_even_during_cooldown() {
        let now = Instant::now();
        let mut pending = vec![
            recheck(Path::new(A).join("Child"), now),
            recheck(Path::new(A).join("Other"), now + Duration::from_secs(2)),
            recheck(Path::new(B).join("Child").join("Nested"), now),
            recheck(Path::new(B).join("Child"), now),
        ];
        assert_eq!(
            take_due(&mut pending, None, [Some(B), None], [false; 2]),
            [None, None]
        );
        assert_eq!(pending, [recheck(Path::new(B).join("Child"), now)]);
        assert_eq!(
            take_due(&mut pending, Some(now), [Some(A), None], [false; 2]),
            [None, None]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn only_a_navigation_drive_expands_to_the_root() {
        let now = Instant::now();
        let views = [Some("D:"), Some("D:Folder")];
        for (child, expected) in [
            (r"D:Child", [None, None]),
            (r"D:\Child", [Some(PathBuf::from(r"D:\")), None]),
            (r"D:Folder\Child", [None, Some(PathBuf::from("D:Folder"))]),
        ] {
            let mut pending = vec![recheck(child, now)];
            assert_eq!(
                take_due(&mut pending, Some(now), views, [false; 2]),
                expected
            );
            assert!(pending.is_empty());
        }
    }

    #[test]
    fn shared_parent_waits_for_either_read_then_uses_both_navigation_spellings() {
        let now = Instant::now();
        let alias = "c:/folder/./A/";
        let views = [Some(A), Some(alias)];
        let mut pending = vec![
            recheck(Path::new(A).join("Child"), now),
            recheck(Path::new(A).join("Other"), now),
        ];
        for loading in [[true, false], [false, true]] {
            assert_eq!(
                take_due(&mut pending, Some(now), views, loading),
                [None, None]
            );
            assert_eq!(pending.len(), 2);
        }
        let [current, inactive] = take_due(&mut pending, Some(now), views, [false; 2]);
        assert_eq!(current.unwrap().as_os_str(), A);
        assert_eq!(inactive.unwrap().as_os_str(), alias);
        assert!(pending.is_empty());
    }

    #[test]
    fn a_busy_parent_keeps_only_its_own_due_recheck() {
        let now = Instant::now();
        let views = [Some(A), Some(B)];
        let busy = recheck(Path::new(B).join("Child"), now);
        let mut pending = vec![recheck(Path::new(A).join("Child"), now), busy.clone()];
        assert_eq!(
            take_due(&mut pending, Some(now), views, [false, true]),
            [Some(PathBuf::from(A)), None]
        );
        assert_eq!(pending, [busy]);
        assert_eq!(
            take_due(&mut pending, Some(now), views, [false; 2]),
            [None, Some(PathBuf::from(B))]
        );
        assert!(pending.is_empty());
    }
}

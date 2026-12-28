use super::*;
use std::collections::HashSet;
use std::path::PathBuf;

struct SharedRemove {
    invalidate: bool,
    reload_inactive: bool,
}

impl SharedRemove {
    fn queue(
        &self,
        pending: &mut PendingWatcherReloads,
        focused: ActivePanel,
        tab_id: usize,
        (view, generation): (&str, usize),
        inactive: Option<(&str, usize)>,
        now: Instant,
    ) -> bool {
        let mut added = queue_reload(pending, focused, tab_id, generation, view, now);
        if let Some((view, generation)) = inactive.filter(|_| self.reload_inactive) {
            added |= queue_reload(pending, focused.other(), tab_id, generation, view, now);
        }
        added
    }
}

fn reserve(
    probes: &mut PendingLivenessProbes,
    view: &Path,
    shared: bool,
    redirected: bool,
    invalidated: &HashSet<PathBuf>,
) -> Option<SharedRemove> {
    let (_, reload) = probes
        .iter_mut()
        .flatten()
        .find(|(sent, _)| same_reload_folder(sent, view))?;
    if shared && *reload == LivenessReload::OnReply {
        *reload = LivenessReload::Queued;
    }
    // Keep the physical slots even if one panel closed between removes.
    if *reload != LivenessReload::Queued {
        return None;
    }
    // A redirect invalidated the parent and started its read. Only a later
    // change can require a second read, even if the probe is still pending.
    Some(SharedRemove {
        invalidate: !(shared && redirected)
            && !invalidated.iter().any(|p| same_reload_folder(p, view)),
        reload_inactive: shared && !redirected,
    })
}

impl ImageViewerApp {
    pub(in crate::app::operations::message_handler) fn queue_shared_remove_reload(
        &mut self,
        redirected: bool,
        invalidated: &HashSet<PathBuf>,
    ) -> bool {
        let nav = &self.navigation_state;
        if nav.is_computer_view || nav.is_recycle_bin_view {
            return false;
        }
        let view = Path::new(&nav.current_path);
        let shared = self.inactive_panel_path_matches(view);
        let Some(plan) = reserve(
            &mut self.pending_liveness_probes,
            view,
            shared,
            redirected,
            invalidated,
        ) else {
            return false;
        };
        // A deeper removal may have invalidated only its immediate parent.
        if plan.invalidate {
            let path = folder_path_for_load(&nav.current_path);
            self.invalidate_listing_and_snapshots(&path);
        }
        let now = Instant::now();
        let inactive = self
            .dual_panel_inactive_state
            .as_ref()
            .map(|p| (p.path.as_str(), p.generation));
        if plan.queue(
            &mut self.pending_auto_reload,
            self.dual_panel_active,
            self.tab_manager.active().id,
            (&self.navigation_state.current_path, self.generation),
            inactive,
            now,
        ) {
            self.last_auto_reload = now;
        }
        plan.reload_inactive
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::dual_panel::ActivePanel::{Left, Right};
    use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;

    #[test]
    fn shared_remove_waits_across_focus_changes_and_keeps_both_deadlines() {
        let start = Instant::now();
        let due = start + DEBOUNCE + Duration::from_millis(1);
        for (left, right) in [
            ("D:", r"d:\"),
            (r"\\?\D:\Folder", r"\??\D:\Folder"),
            (r"\\?\UNC\server\share\Folder", r"\\server\share\Folder"),
        ] {
            let parents = HashSet::from([folder_path_for_load(right)]);
            let mut probes = [
                Some((folder_path_for_load(left), LivenessReload::OnReply)),
                None,
            ];
            let mut pending = [None, None];
            let plan = reserve(&mut probes, Path::new(left), true, false, &parents).unwrap();
            assert!(plan.reload_inactive && !plan.invalidate);
            let a = (left, 10);
            let b = (right, 20);
            assert!(plan.queue(&mut pending, Left, 1, a, Some(b), start));

            retain_visible(&mut pending, Right, 1, Some(b), Some(a));
            let blocked = [right, left].map(|view| waiting_for_liveness(&probes, view));
            assert_eq!(take_due(&mut pending, Right, blocked, due).0, [false; 2]);
            assert!(!plan.queue(&mut pending, Right, 1, b, Some(a), due));
            probes[0] = None;
            assert!(!waiting_for_liveness(&probes, left));
            assert_eq!(
                take_due(&mut pending, Right, [false, true], due).0,
                [true, false]
            );
            // Focus changes back while the original reader finishes loading.
            retain_visible(&mut pending, Left, 1, Some(a), Some((right, 21)));
            assert_eq!(
                take_due(&mut pending, Left, [false; 2], due).0,
                [true, false]
            );
            assert!(pending.iter().all(Option::is_none));
        }
    }

    #[test]
    fn redirect_covers_the_first_remove_but_not_a_second_one_during_the_probe() {
        let parent = Path::new(r"D:\Folder");
        let alias = Path::new(r"\\?\D:\Folder");
        let mut probes = [Some((alias.to_owned(), LivenessReload::OnReply)), None];
        let dirty = DirectoryDirtyRegistry::new();
        let parents = HashSet::from([parent.to_owned()]);
        dirty.mark_dirty(parent);
        let redirected = dirty.observe(parent);
        let first = reserve(&mut probes, alias, true, true, &parents).unwrap();
        assert!(!first.invalidate && !first.reload_inactive);
        let mut pending = [None, None];
        let start = Instant::now();
        let a = (alias.to_str().unwrap(), 10);
        let b = (parent.to_str().unwrap(), 20);
        assert!(first.queue(&mut pending, Left, 1, a, Some(b), start));
        retain_visible(&mut pending, Right, 1, Some(b), Some(a));
        assert!(pending[Right as usize].is_none());
        assert!(pending[Left as usize].is_some());
        assert!(dirty.clear_dirty_if_version(alias, redirected.version()));
        assert!(!redirected.changed());

        // The redirected panel now has focus. Its previous read is stale.
        let version = dirty.mark_dirty(parent);
        assert!(redirected.changed());
        let next = reserve(&mut probes, parent, true, false, &parents).unwrap();
        assert!(!next.invalidate && next.reload_inactive);
        assert!(next.queue(&mut pending, Right, 1, b, Some(a), start + DEBOUNCE));
        assert_eq!(pending[Left as usize].as_ref().unwrap().requested_at, start);
        assert!(pending[Right as usize].is_some());
        let reads = [parent, alias].map(|path| dirty.observe(path));
        assert!(dirty.clear_dirty_if_version(parent, Some(version)));
        assert!(reads.iter().all(|read| !read.changed()));
    }

    #[test]
    fn only_an_armed_shared_probe_holds_work_and_a_closed_panel_stays_closed() {
        let view = Path::new(r"D:\Folder");
        let mut probes = [None, None];
        let parents = HashSet::from([view.join("Child")]);
        assert!(reserve(&mut probes, view, true, false, &parents).is_none());
        probes[0] = Some((view.to_owned(), LivenessReload::None));
        assert!(reserve(&mut probes, view, true, false, &parents).is_none());
        probes[0] = Some((view.to_owned(), LivenessReload::OnReply));
        assert!(reserve(&mut probes, view, false, false, &parents).is_none());
        assert!(!waiting_for_liveness(&probes, r"D:\Folder"));
        let shared = reserve(&mut probes, view, true, false, &parents).unwrap();
        assert!(shared.invalidate && shared.reload_inactive);
        assert!(!waiting_for_liveness(&probes, r"D:\folder"));
        assert!(!waiting_for_liveness(&probes, "D:Folder"));
        let single = reserve(&mut probes, view, false, false, &parents).unwrap();
        assert!(!single.reload_inactive);
    }

    #[test]
    fn overflow_during_cooldown_absorbs_only_surviving_shared_requests() {
        let start = Instant::now();
        let until = start + Duration::from_secs(2);
        let root = Path::new(r"D:\");
        let parents = HashSet::from([root.to_owned()]);
        let tag = crate::domain::special_paths::tag_view_path(1);
        for other in [Some("D:"), Some(tag.as_str()), None] {
            let mut cooldown = Some(until);
            let mut probes = [Some((root.to_owned(), LivenessReload::OnReply)), None];
            let plan = reserve(&mut probes, root, true, false, &parents).unwrap();
            let mut pending = [None, None];
            let right = (r"\\?\D:\", 20);
            assert!(plan.queue(&mut pending, Left, 1, ("D:", 10), Some(right), start));
            assert!(!reload_allowed(&mut cooldown, start, 0, false));
            retain_visible(&mut pending, Right, 1, Some(right), other.map(|p| (p, 10)));
            assert_eq!(pending[Left as usize].is_some(), other == Some("D:"));
            probes[0] = None;
            assert!(!waiting_for_liveness(&probes, right.0));
            assert!(reload_allowed(&mut cooldown, until, 0, false));
            let (current, inactive) =
                overflow_targets([Some(root), None], Path::new(right.0), other.map(Path::new));
            absorb_overflow_reloads(&mut pending, Right, current, inactive.is_some());
            assert!(pending.iter().all(Option::is_none));
        }
    }
}

use super::{
    included, matches_folder, same_parent, tab_listing_path, FileEntry, FxHashSet, ImageViewerApp,
    Rename,
};
use crate::app::dual_panel::ActivePanel;
use crate::tabs::TabState;
use eframe::egui;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

// A duplicated workspace can share a generation. Restoring an inner tab
// allocates a new one. Use the tab identities that survive both operations.
type ViewId = (usize, ActivePanel, Option<usize>);

fn view_id(tab: &TabState, active: ActivePanel, inactive: bool) -> ViewId {
    let panel = if inactive { active.other() } else { active };
    let inner = tab
        .dual_panel_tabs
        .as_ref()
        .and_then(|tabs| tabs.panel(panel).active())
        .map(|inner| inner.id);
    (tab.id, panel, inner)
}

#[derive(Clone)]
struct Reveal {
    view: ViewId,
    target: PathBuf,
    selection: Selection,
}

#[derive(Clone)]
struct Sent {
    source: PathBuf,
    name: String,
    reveal: Option<Reveal>,
    sent_alone: bool,
    completed: bool,
}

#[derive(Clone, Default)]
struct Requests {
    sent: Vec<Sent>,
    ready: Vec<Reveal>,
}

// A Ctrl-click can remove the focused file from the selection without
// changing focus. Both must still match when the sorted rows arrive.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Selection {
    focused: bool,
    selected: bool,
}

fn single_selection(
    matches: impl Fn(&Path) -> bool,
    focus: Option<&FileEntry>,
    selection: &FxHashSet<PathBuf>,
) -> Option<Selection> {
    if focus.is_some_and(|item| !matches(&item.path))
        || selection.len() > 1
        || selection.iter().any(|path| !matches(path))
    {
        return None;
    }
    Some(Selection {
        focused: focus.is_some(),
        selected: !selection.is_empty(),
    })
}

fn with_requests<T>(ctx: &egui::Context, f: impl FnOnce(&mut Requests) -> T) -> T {
    ctx.data_mut(|data| {
        f(data.get_temp_mut_or_default::<Requests>(egui::Id::new("single_rename_reveal")))
    })
}

fn capture(
    view: ViewId,
    folder: &str,
    rename: &Rename<'_>,
    focus: Option<&FileEntry>,
    multi: &FxHashSet<PathBuf>,
) -> Option<Reveal> {
    if !included(rename.name)
        || !matches_folder(
            &ImageViewerApp::normalized_listing_path(folder),
            rename.old.parent()?,
        )
    {
        return None;
    }
    Some(Reveal {
        view,
        target: tab_listing_path(folder).join(rename.name),
        selection: single_selection(|path| rename.matches(path), focus, multi)?,
    })
}

impl Reveal {
    fn in_source_folder(&self, source: &Path) -> bool {
        self.target
            .parent()
            .is_some_and(|folder| same_parent(source, folder))
    }

    fn workspace<'a>(&self, tabs: &'a [TabState]) -> Option<&'a TabState> {
        let (workspace, panel, inner) = self.view;
        let tab = tabs.iter().find(|tab| tab.id == workspace)?;
        if let Some(id) = inner {
            let strip = tab.dual_panel_tabs.as_ref()?.panel(panel);
            strip.tabs.iter().find(|tab| tab.id == id)?;
        }
        Some(tab)
    }

    fn unchanged(
        &self,
        folder: &str,
        focus: Option<&FileEntry>,
        multi: &FxHashSet<PathBuf>,
        matches: impl Fn(&Path) -> bool,
    ) -> bool {
        self.target.parent() == Some(tab_listing_path(folder).as_ref())
            && single_selection(matches, focus, multi) == Some(self.selection)
    }

    fn saved_origin(&mut self, tabs: &[TabState], rename: &Rename<'_>) -> bool {
        let Some(tab) = self.workspace(tabs) else {
            return false;
        };
        if self.view != view_id(tab, tab.dual_panel_active, false) {
            // This workspace's selected_file belongs to a different inner tab.
            return true;
        }
        if !self.unchanged(
            &tab.path,
            tab.selected_file.as_ref(),
            &tab.multi_selection,
            |p| rename.matches(p),
        ) {
            return false;
        }
        // discard_outer_listing leaves the selection available for the check
        // above. restore_active_listing clears it when both caches are empty.
        if tab.items.is_empty() && tab.all_items.is_empty() {
            self.selection = Selection::default();
        }
        true
    }
}

impl Requests {
    fn find(&self, rename: &Rename<'_>) -> Option<usize> {
        self.sent
            .iter()
            .position(|s| s.name == rename.name && rename.matches(&s.source))
    }

    fn submit(
        &mut self,
        view: ViewId,
        source: PathBuf,
        name: String,
        reveal: Option<Reveal>,
        sent_alone: bool,
    ) {
        self.ready.retain(|r| r.view != view);
        for sent in &mut self.sent {
            sent.reveal.take_if(|r| r.view == view);
        }
        // Parallel workers have no request ID. An overlapping identical pair
        // cannot safely be attributed to either view, even if one later fails.
        if let Some(i) = self.find(&Rename::new(&source, &name)) {
            self.sent[i].reveal = None;
            return;
        }
        self.sent.push(Sent {
            source,
            name,
            reveal,
            sent_alone,
            completed: false,
        });
    }

    fn confirm(&mut self, from: &Path, to: &Path) -> Option<ViewId> {
        let name = to.file_name()?.to_str()?;
        let i = self.find(&Rename::new(from, name))?;
        if from.parent() != to.parent() || !self.sent[i].completed {
            return None;
        }
        let view = self.sent[i].reveal.as_ref()?.view;
        self.ready.extend(self.sent.swap_remove(i).reveal);
        Some(view)
    }
}

fn worker_completed(
    ctx: &egui::Context,
    rename: &Rename<'_>,
    single: bool,
    unchanged: impl FnOnce(&mut Reveal) -> bool,
) -> Option<ViewId> {
    with_requests(ctx, |requests| {
        let i = requests.find(rename)?;
        let sent = &mut requests.sent[i];
        sent.completed = true;
        // A sidebar or global search rename can be sent from a sibling.
        // Require an isolated request at both ends: an overlapping failure
        // can leave a stale request while the first undo step is arriving.
        let allow_alias = single && sent.sent_alone;
        let source = &sent.source;
        sent.reveal.take_if(|r| {
            let local =
                r.in_source_folder(rename.old) || (allow_alias && r.in_source_folder(source));
            !local || !unchanged(r)
        });
        sent.reveal.as_ref().map(|r| r.view)
    })
}

fn queue_organizer(ctx: &egui::Context, reveal: Option<Reveal>) -> bool {
    let Some(local) = reveal else {
        return false;
    };
    with_requests(ctx, |requests| {
        let conflicts = |r: &Reveal| r.view == local.view || r.target == local.target;
        if requests.ready.iter().any(conflicts)
            || requests
                .sent
                .iter()
                .any(|s| s.reveal.as_ref().is_none_or(conflicts))
        {
            return false;
        }
        requests.ready.push(local);
        true
    })
}

pub(super) fn finish_operations(ctx: &egui::Context, tabs: &[TabState]) {
    // Cancellation and failure can produce only a generic Finished.
    with_requests(ctx, |requests| {
        requests.sent.clear();
        requests.ready.retain(|r| r.workspace(tabs).is_some());
    });
}

fn take_request(
    ctx: &egui::Context,
    view: ViewId,
    folder: &str,
    focus: Option<&FileEntry>,
    multi: &FxHashSet<PathBuf>,
) -> Option<Reveal> {
    let request = with_requests(ctx, |requests| {
        let i = requests.ready.iter().position(|r| r.view == view)?;
        Some(requests.ready.swap_remove(i))
    })?;
    request
        .unchanged(folder, focus, multi, |path| path == request.target)
        .then_some(request)
}

impl ImageViewerApp {
    fn rename_view(&self) -> ViewId {
        view_id(
            self.tab_manager.active(),
            self.dual_panel_active,
            self.in_inactive_panel_context,
        )
    }

    fn rename_reveal(&self, rename: &Rename<'_>) -> Option<Reveal> {
        if self.pending_select_path.is_some()
            || self.file_operation_state.batch_rename_progress.is_some()
        {
            return None;
        }
        capture(
            self.rename_view(),
            &self.navigation_state.current_path,
            rename,
            self.selected_file.as_ref(),
            &self.multi_selection,
        )
    }

    pub(in crate::app::operations) fn remember_single_rename(&self, source: PathBuf, name: String) {
        let reveal = self.rename_reveal(&Rename::new(&source, &name));
        let sent_alone = self.file_operation_state.file_ops_in_progress == 1;
        with_requests(&self.ui_ctx, |requests| {
            requests.submit(self.rename_view(), source, name, reveal, sent_alone);
        });
    }

    // Check the dispatching view before either panel's selection is remapped.
    pub(in crate::app::operations::message_handler::file_op_events) fn check_worker_rename_origin(
        &self,
        rename: &Rename<'_>,
        active: bool,
        inactive: bool,
    ) -> (bool, bool) {
        let current = self.rename_view();
        let other = view_id(self.tab_manager.active(), self.dual_panel_active, true);
        let single = self.file_operation_state.file_ops_in_progress == 1
            && self.file_operation_state.batch_rename_progress.is_none();
        let sender = worker_completed(&self.ui_ctx, rename, single, |r| {
            let source = |path: &Path| rename.matches(path);
            if r.view == current {
                return active
                    && self.pending_select_path.is_none()
                    && r.unchanged(
                        &self.navigation_state.current_path,
                        self.selected_file.as_ref(),
                        &self.multi_selection,
                        source,
                    );
            }
            if self.dual_panel_enabled && r.view == other {
                return inactive
                    && self.dual_panel_inactive_state.as_ref().is_some_and(|p| {
                        r.unchanged(
                            &p.path,
                            p.selected_file.as_ref(),
                            &p.multi_selection,
                            source,
                        )
                    });
            }
            r.saved_origin(&self.tab_manager.tabs, rename)
        });
        (sender == Some(current), sender == Some(other))
    }

    pub(in crate::app::operations::message_handler::file_op_events) fn confirm_worker_rename(
        &mut self,
        from: &Path,
        to: &Path,
    ) {
        if self.file_operation_state.batch_rename_progress.is_some() {
            return;
        }
        let confirmed = with_requests(&self.ui_ctx, |requests| requests.confirm(from, to));
        if confirmed == Some(self.rename_view()) {
            self.finish_single_rename_reveal();
        }
    }

    pub(in crate::app::operations::message_handler::file_op_events) fn select_organizer_rename(
        &mut self,
        path: &Path,
    ) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        if same_parent(path, Path::new(&self.navigation_state.current_path))
            && queue_organizer(&self.ui_ctx, self.rename_reveal(&Rename::new(path, name)))
        {
            self.finish_single_rename_reveal();
        }
    }

    pub(in crate::app::operations::message_handler) fn finish_single_rename_reveal(&mut self) {
        if !self.is_loading_folder && !self.pending_items_rebuild && !self.items_rebuild_in_flight {
            self.apply_rebuilt_rename_selection();
        }
    }

    /// A hit owns the focus. A miss owns it only while more batches can arrive.
    pub(in crate::app::operations::message_handler) fn apply_rebuilt_rename_selection(
        &mut self,
    ) -> bool {
        let Some(request) = take_request(
            &self.ui_ctx,
            self.rename_view(),
            &self.navigation_state.current_path,
            self.selected_file.as_ref(),
            &self.multi_selection,
        ) else {
            return false;
        };
        if self.pending_select_path.is_some() {
            return false;
        }
        if self.select_item_by_path(&request.target) {
            return true;
        }
        if self.is_loading_folder {
            with_requests(&self.ui_ctx, |requests| requests.ready.push(request));
        }
        self.is_loading_folder
    }
}

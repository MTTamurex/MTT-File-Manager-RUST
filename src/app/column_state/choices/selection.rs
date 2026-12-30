//! Keep restored tabs and both panes consistent with the columns offered in their menus.
use super::{is_extra, scope};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{GroupMode, SortMode};
use crate::domain::list_columns::{ColumnId, ColumnPreferences, ColumnScope};

fn resolve(
    columns: &ColumnPreferences,
    scope: ColumnScope,
    pending_buttons: &[SortMode],
    locked: bool,
    sort: SortMode,
    group: GroupMode,
) -> (SortMode, GroupMode) {
    if locked {
        return (sort, group);
    }
    let layout = columns.layout(scope);
    let removed = |id| {
        is_extra(id)
            && !layout.is_visible(id)
            // Windows buttons are linked only after the asynchronous catalog arrives.
            && !(matches!(id, ColumnId::Property(_))
                && pending_buttons.contains(&SortMode::Column(id)))
    };
    let sort = match sort {
        SortMode::Column(id) if removed(id) => SortMode::Name,
        _ => sort,
    };
    let group = match group {
        GroupMode::Column(id) if scope != ColumnScope::Computer && removed(id) => GroupMode::None,
        _ => group,
    };
    (sort, group)
}

impl ImageViewerApp {
    pub(crate) fn reconcile_column_criteria(&mut self) {
        if (!matches!(self.sort_mode, SortMode::Column(_))
            && !matches!(self.group_mode, GroupMode::Column(_)))
            || self.is_loading_folder
            || self.column_interaction_active()
        {
            return;
        }
        let scope = scope(self);
        let pending = if self.columns.catalog_loaded && !self.columns.catalog_failed {
            &[][..]
        } else {
            self.quick_sort.buttons.as_slice()
        };
        let (sort, group) = resolve(
            &self.columns.preferences,
            scope,
            pending,
            self.current_folder_locked,
            self.sort_mode,
            self.group_mode,
        );
        let sort_changed = sort != self.sort_mode;
        let group_changed = group != self.group_mode;
        if !sort_changed && !group_changed {
            return;
        }

        // Normal preferences are shared. A different pane or a special view
        // must not replace an unrelated or still visible file preference.
        let files = &self.columns.preferences.files;
        let local_view = self.editable_folder_view().is_some();
        if sort_changed {
            if scope == ColumnScope::Computer {
                if self.sort_mode_computer == self.sort_mode {
                    self.sort_mode_computer = sort;
                }
            } else if !local_view
                && self.sort_mode_normal == self.sort_mode
                && matches!(self.sort_mode, SortMode::Column(id) if !files.is_visible(id))
            {
                self.sort_mode_normal = sort;
                self.sort_descending_normal = false;
            }
            self.sort_mode = sort;
            self.sort_descending = false;
        }
        if group_changed {
            if !local_view
                && self.group_mode_normal == self.group_mode
                && matches!(self.group_mode, GroupMode::Column(id) if !files.is_visible(id))
            {
                self.group_mode_normal = group;
            }
            self.group_mode = group;
        }
        if sort_changed {
            self.sort_items();
        } else {
            self.rebuild_group_projection();
        }
        self.save_preferences();
        self.ui_ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::column_state::choices::quick_sort::{remove_criterion, sync_details};
    use crate::domain::list_columns::{MediaColumn, PropertyId};
    use crate::infrastructure::windows::column_properties::PropertyColumn;

    #[test]
    fn removing_the_last_link_resets_only_the_affected_control_in_unlocked_panes() {
        let width = ColumnId::Media(MediaColumn::Width);
        let height = ColumnId::Media(MediaColumn::Height);
        let sort = SortMode::Column(width);
        let group = GroupMode::Column(height);
        let mut prefs = ColumnPreferences::default();
        prefs.files.set_visible(width, true);
        prefs.search_results.set_visible(height, true);
        let modes = |prefs: &ColumnPreferences, scope, locked| {
            resolve(prefs, scope, &[], locked, sort, group)
        };
        sync_details(&mut prefs, &[], &[sort, SortMode::Column(height)]);
        assert_eq!(modes(&prefs, ColumnScope::Files, false), (sort, group));
        sync_details(&mut prefs, &[], &[]);
        assert_eq!(
            modes(&prefs, ColumnScope::Files, false),
            (sort, GroupMode::None)
        );
        assert_eq!(
            modes(&prefs, ColumnScope::SearchResults, false),
            (SortMode::Name, group)
        );
        prefs.files.set_visible(width, false);
        assert_eq!(
            modes(&prefs, ColumnScope::Files, false),
            (SortMode::Name, GroupMode::None)
        );
        assert_eq!(modes(&prefs, ColumnScope::Files, true), (sort, group));
    }

    #[test]
    fn a_saved_windows_button_is_not_removed_while_its_catalog_is_pending() {
        let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
        let sort = SortMode::Column(id);
        let group = GroupMode::Column(id);
        let prefs = ColumnPreferences::default();
        let modes =
            |buttons: &[SortMode]| resolve(&prefs, ColumnScope::Files, buttons, false, sort, group);
        assert_eq!(modes(&[sort]), (sort, group));
        assert_eq!(modes(&[]), (SortMode::Name, GroupMode::None));
    }

    #[test]
    fn removing_a_pending_property_clears_both_active_modes_and_survives_catalog_loading() {
        let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
        let sort = SortMode::Column(id);
        let group = GroupMode::Column(id);
        let mut columns = ColumnPreferences::default();
        columns.files.set_visible(id, true);
        let mut buttons = vec![SortMode::Name, sort, SortMode::Date];
        let scope = ColumnScope::Files;
        let buttons_changed = remove_criterion(sort, scope, &mut columns, &[], &mut buttons);
        assert!(buttons_changed);
        assert_eq!(buttons, [SortMode::Name, SortMode::Date]);
        assert_eq!(
            resolve(&columns, scope, &buttons, false, sort, group),
            (SortMode::Name, GroupMode::None)
        );
        let catalog = [PropertyColumn {
            id,
            canonical_name: "System.Media.Duration".into(),
            label: "Length".into(),
        }];
        sync_details(&mut columns, &catalog, &buttons);
        assert!(!columns.files.is_visible(id));
    }
}

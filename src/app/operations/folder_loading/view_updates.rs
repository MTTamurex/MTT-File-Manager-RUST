use crate::app::state::ImageViewerApp;
use crate::application::sorting;
use std::sync::Arc;

impl ImageViewerApp {
    /// Filters and sorts items based on the current search query.
    ///
    /// PERFORMANCE: Uses filter_items_opt() which avoids cloning when query is empty.
    /// This eliminates unnecessary allocations in 99% of use cases.
    pub fn filter_items(&mut self) {
        self.prepare_folder_size_sort(true);
        let active_tag_filter = if self.navigation_state.is_computer_view
            || self.navigation_state.is_recycle_bin_view
            || crate::domain::special_paths::is_tag_view_path(&self.navigation_state.current_path)
        {
            None
        } else {
            self.active_tag_filter_ids()
        };
        // PERFORMANCE: filter_items_opt returns None when query is empty,
        // signaling we should use all_items directly without cloning.
        match sorting::filter_items_opt_with_tags(
            &self.all_items,
            &self.search_query,
            active_tag_filter.as_deref(),
            self.tag_assignments_normalized.as_ref(),
        ) {
            Some(mut filtered) => {
                sorting::sort_items_with_folder_sizes(
                    &mut filtered,
                    self.sort_mode,
                    self.sort_descending,
                    self.folders_position,
                    &self.folder_size_state.size_sorting.sizes,
                );
                self.items = Arc::new(filtered);
            }
            None => {
                self.sort_all_items();
            }
        }
        self.total_items = self.items.len();
        self.reconcile_visible_selection_index();
        self.rebuild_computer_view_indices();
        self.rebuild_group_projection();
        self.remember_folder_size_sort();
    }

    /// Sorts items based on the current mode and folder position preference.
    ///
    /// OPTIMIZED:
    /// - Uses par_sort_by for lists >5000 items (rayon)
    /// - Uses case-insensitive comparisons without allocation (natord::compare_ignore_case)
    pub fn sort_items(&mut self) {
        let anchor_path = self
            .selection_anchor
            .and_then(|index| self.items.get(index))
            .map(|item| item.path.clone());
        self.prepare_folder_size_sort(true);
        let active_tag_filter = if self.navigation_state.is_computer_view
            || self.navigation_state.is_recycle_bin_view
            || crate::domain::special_paths::is_tag_view_path(&self.navigation_state.current_path)
        {
            None
        } else {
            self.active_tag_filter
        };
        if self.search_query.is_empty() && active_tag_filter.is_none() {
            self.sort_all_items();
        } else {
            // PERFORMANCE: If we have unique ownership of the Arc, we can modify in-place
            // using Arc::make_mut(). Otherwise, we need to clone.
            let items = Arc::make_mut(&mut self.items);
            sorting::sort_items_with_folder_sizes(
                items,
                self.sort_mode,
                self.sort_descending,
                self.folders_position,
                &self.folder_size_state.size_sorting.sizes,
            );
        }
        self.reconcile_visible_selection_index();
        if self.multi_selection.len() > 1 {
            self.selection_anchor =
                anchor_path.and_then(|path| self.items.iter().position(|item| item.path == path));
        }
        self.rebuild_computer_view_indices();
        self.rebuild_group_projection();
        self.remember_folder_size_sort();
    }

    fn sort_all_items(&mut self) {
        self.items_revision = self.items_revision.wrapping_add(1);
        sorting::sort_items_with_folder_sizes(
            Arc::make_mut(&mut self.all_items).as_mut_slice(),
            self.sort_mode,
            self.sort_descending,
            self.folders_position,
            &self.folder_size_state.size_sorting.sizes,
        );
        self.share_visible_items_from_all_items();
    }

    pub fn rebuild_group_projection(&mut self) {
        let mut column_context = None;
        let projection = if self.navigation_state.is_computer_view {
            crate::application::grouping::build_computer_projection(&self.items)
        } else if let crate::domain::file_entry::GroupMode::Column(column) = self.group_mode {
            let signature = self.column_group_signature(column);
            let pane = usize::from(
                matches!(
                    self.dual_panel_active,
                    crate::app::dual_panel::ActivePanel::Right
                ) ^ self.in_inactive_panel_context,
            );
            column_context = Some((signature, pane));
            self.columns.column_group_projection(
                signature,
                pane,
                &self.items,
                column,
                self.group_descending,
            )
        } else {
            crate::application::grouping::build_group_projection(
                &self.items,
                self.group_mode,
                self.group_descending,
            )
        };
        self.group_projection = Arc::new(projection);
        if let Some((signature, pane)) = column_context {
            self.columns
                .remember_column_group_projection(signature, pane, &self.group_projection);
        }
    }

    pub fn grouping_context_key(&self) -> String {
        self.grouping_context_key_for_path(&self.navigation_state.current_path)
    }

    pub(crate) fn grouping_context_key_for_path(&self, path: &str) -> String {
        let mode = if self.navigation_state.is_computer_view {
            "computer".to_owned()
        } else {
            self.group_mode.preference_value()
        };
        format!("{}\u{1f}{}", path, mode)
    }

    pub fn is_group_collapsed(&self, key: &crate::application::grouping::GroupKey) -> bool {
        self.collapsed_groups_by_context
            .get(&self.grouping_context_key())
            .is_some_and(|groups| groups.contains(key))
    }

    pub fn toggle_group_collapsed(&mut self, key: crate::application::grouping::GroupKey) {
        let context = self.grouping_context_key();
        let groups = self.collapsed_groups_by_context.entry(context).or_default();
        if !groups.remove(&key) {
            groups.insert(key);
        }
        self.scroll_offset_y = self.scroll_offset_y.max(0.0);
        self.scroll_offset_x = self.scroll_offset_x.max(0.0);
    }

    /// Collapses or expands every group in `keys` of one grouping context.
    pub(crate) fn set_groups_collapsed(
        &mut self,
        context: String,
        keys: impl IntoIterator<Item = crate::application::grouping::GroupKey>,
        collapse: bool,
    ) {
        let groups = self.collapsed_groups_by_context.entry(context).or_default();
        for key in keys {
            if collapse {
                groups.insert(key);
            } else {
                groups.remove(&key);
            }
        }
        self.scroll_offset_y = self.scroll_offset_y.max(0.0);
        self.scroll_offset_x = self.scroll_offset_x.max(0.0);
    }

    /// Applies "collapse/expand all groups" chosen on a group header of the
    /// list, grid or column-list view (Miller columns handle their own).
    pub(crate) fn apply_group_header_bulk_request(&mut self, ctx: &eframe::egui::Context) {
        let Some(collapse) = crate::ui::views::group_header::take_bulk_collapse_request(ctx) else {
            return;
        };
        let context = self.grouping_context_key();
        let keys: Vec<_> = self
            .group_projection
            .sections
            .iter()
            .map(|section| section.key.clone())
            .collect();
        self.set_groups_collapsed(context, keys, collapse);
        ctx.request_repaint();
    }

    pub fn visible_group_item_indices(&self) -> Vec<usize> {
        let collapsed = self
            .collapsed_groups_by_context
            .get(&self.grouping_context_key());
        crate::application::grouping::visible_item_indices(
            &self.group_projection,
            collapsed,
            self.items.len(),
        )
    }

    pub fn visible_group_range(&self, anchor: usize, target: usize) -> Vec<usize> {
        let visible = self.visible_group_item_indices();
        let Some(anchor_position) = visible.iter().position(|index| *index == anchor) else {
            return vec![target];
        };
        let Some(target_position) = visible.iter().position(|index| *index == target) else {
            return vec![target];
        };
        let (start, end) = if anchor_position <= target_position {
            (anchor_position, target_position)
        } else {
            (target_position, anchor_position)
        };
        visible[start..=end].to_vec()
    }

    pub(crate) fn rebuild_computer_view_indices(&mut self) {
        if !self.navigation_state.is_computer_view {
            return;
        }
        self.navigation_state.computer_view_local_indices.clear();
        self.navigation_state.computer_view_network_indices.clear();
        for (i, item) in self.items.iter().enumerate() {
            let is_remote = item.drive_info.as_ref().is_some_and(|di| {
                di.drive_type == crate::infrastructure::windows::DriveType::Remote
            }) || item.drive_info.is_none();
            if is_remote {
                self.navigation_state.computer_view_network_indices.push(i);
            } else {
                self.navigation_state.computer_view_local_indices.push(i);
            }
        }
    }
}

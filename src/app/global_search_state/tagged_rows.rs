//! Tagged matches follow the indexed rows. Loading another page can move
//! them, including into the index itself, without changing the selected file.
use super::{GlobalSearchInteractionTarget, GlobalSearchState};
use crate::workers::tagged_results_worker::normalize_search_path_key;
use mtt_search_protocol::SearchResultItem;
use std::collections::HashMap;

impl GlobalSearchState {
    pub fn truncate_tagged_results(&mut self) -> bool {
        if self.service_results_prefix_len >= self.results.len() {
            return false;
        }
        self.update_result_tail(|_, _| {});
        true
    }

    /// Rebuild just the part after the stable service prefix. Track selected
    /// files by path across the edit, since the same index can be reused.
    pub(crate) fn update_result_tail(
        &mut self,
        update: impl FnOnce(&mut Self, Vec<SearchResultItem>),
    ) {
        let start = self.service_results_prefix_len.min(self.results.len());
        let tagged = self.results.split_off(start);
        if tagged.is_empty() {
            update(self, tagged);
            return;
        }

        let mut tracked = HashMap::new();
        let rename_index = self.rename_state.as_ref().map(|rename| rename.source_index);
        for (offset, row) in tagged.iter().enumerate() {
            let index = start + offset;
            if self.selected_indices.contains(&index)
                || self.selected_index == Some(index)
                || self.selection_anchor == Some(index)
                || rename_index == Some(index)
            {
                tracked.insert(normalize_search_path_key(&row.full_path), index);
            }
        }
        self.sort_modified_cache.truncate(start);
        self.created_ts_cache.truncate(start);
        update(self, tagged);
        if tracked.is_empty() {
            return;
        }

        let mut moved = HashMap::new();
        for (offset, row) in self.results[start..].iter().enumerate() {
            if let Some(old) = tracked.remove(&normalize_search_path_key(&row.full_path)) {
                moved.insert(old, start + offset);
                if tracked.is_empty() {
                    break;
                }
            }
        }
        let remap = |index| {
            if index < start {
                Some(index)
            } else {
                moved.get(&index).copied()
            }
        };
        self.selected_indices = self
            .selected_indices
            .iter()
            .copied()
            .filter_map(remap)
            .collect();
        self.selected_index = self
            .selected_index
            .and_then(remap)
            .or_else(|| self.selected_indices.iter().copied().next());
        self.selection_anchor = self
            .selection_anchor
            .and_then(remap)
            .or(self.selected_index);
        if let Some(rename) = &mut self.rename_state {
            if let Some(index) = remap(rename.source_index) {
                rename.source_index = index;
            } else {
                self.rename_state = None;
                self.interaction_target = GlobalSearchInteractionTarget::Results;
            }
        }
    }
}

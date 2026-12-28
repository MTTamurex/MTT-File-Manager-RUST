//! The advanced filters (drive, tags, size, creation date) as a list of
//! active restrictions, so the UI can show, count and remove each one.
//! Categories are not advanced filters: they have their own bar.

use super::{GlobalSearchFilters, GlobalSearchState, GlobalSearchTagFilter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActiveFilter {
    Drive(char),
    /// Only results with at least one tag.
    AnyTag,
    Tag(i64),
    MinSizeMb(u64),
    MaxSizeMb(u64),
    CreatedAfter,
    CreatedBefore,
}

impl GlobalSearchState {
    pub(super) fn filters_with_tags(
        &self,
        tag_filter: &GlobalSearchTagFilter,
    ) -> GlobalSearchFilters {
        GlobalSearchFilters {
            category: self.category,
            drive_filter: self.drive_filter,
            min_size_mb: self.min_size_mb,
            max_size_mb: self.max_size_mb,
            created_after: self.created_after,
            created_before: self.created_before,
            tag_filter: tag_filter.clone(),
        }
    }

    /// Filters that currently restrict the results, in display order. A date
    /// whose text does not parse is not applied, so it is not listed.
    pub(crate) fn active_filters(&self) -> Vec<ActiveFilter> {
        let mut active = Vec::new();
        for drive in self.drive_filter.letters() {
            active.push(ActiveFilter::Drive(drive));
        }
        match &self.tag_filter {
            GlobalSearchTagFilter::All => {}
            GlobalSearchTagFilter::Any => active.push(ActiveFilter::AnyTag),
            GlobalSearchTagFilter::Selected(ids) => {
                active.extend(ids.iter().copied().map(ActiveFilter::Tag));
            }
        }
        active.extend(self.min_size_mb.map(ActiveFilter::MinSizeMb));
        active.extend(self.max_size_mb.map(ActiveFilter::MaxSizeMb));
        if self.created_after.is_some() {
            active.push(ActiveFilter::CreatedAfter);
        }
        if self.created_before.is_some() {
            active.push(ActiveFilter::CreatedBefore);
        }
        active
    }

    pub(crate) fn remove_filter(&mut self, filter: ActiveFilter) {
        match filter {
            ActiveFilter::Drive(drive) => self.drive_filter.set(drive, false),
            ActiveFilter::AnyTag => self.tag_filter = GlobalSearchTagFilter::All,
            ActiveFilter::Tag(id) => {
                if let GlobalSearchTagFilter::Selected(ids) = &mut self.tag_filter {
                    ids.retain(|selected| *selected != id);
                    if ids.is_empty() {
                        self.tag_filter = GlobalSearchTagFilter::All;
                    }
                }
            }
            ActiveFilter::MinSizeMb(_) => self.min_size_mb = None,
            ActiveFilter::MaxSizeMb(_) => self.max_size_mb = None,
            ActiveFilter::CreatedAfter => {
                self.created_after = None;
                self.created_after_text.clear();
            }
            ActiveFilter::CreatedBefore => {
                self.created_before = None;
                self.created_before_text.clear();
            }
        }
    }

    /// Restores every advanced filter to its default. The query, engine and
    /// category are not advanced filters and stay as they are.
    pub(crate) fn reset_advanced_filters(&mut self) {
        self.drive_filter = Default::default();
        self.tag_filter = GlobalSearchTagFilter::All;
        self.min_size_mb = None;
        self.max_size_mb = None;
        self.created_after = None;
        self.created_before = None;
        self.created_after_text.clear();
        self.created_before_text.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::GlobalSearchCategory;

    fn state() -> GlobalSearchState {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        GlobalSearchState::new(sender, receiver)
    }

    #[test]
    fn drive_choices_survive_single_drive_pages_and_empty_results() {
        let mut search = state();
        search.active = true;
        search.query = "file".into();
        let page = |search: &mut GlobalSearchState, drives: &[char]| {
            search.results = drives
                .iter()
                .map(|drive| mtt_search_protocol::SearchResultItem {
                    name: "file.txt".into(),
                    full_path: format!(r"{drive}:\file.txt"),
                    is_dir: false,
                    size: 1,
                })
                .collect();
            search.results_generation += 1;
            search.ensure_filter_cache(&Default::default(), 0, &GlobalSearchTagFilter::All);
        };

        page(&mut search, &['D', 'C']);
        assert_eq!(search.cached_available_drives, ['C', 'D']);

        search.drive_filter = 'C'.into();
        page(&mut search, &['C']);
        assert_eq!(search.cached_available_drives, ['C', 'D']);

        search.drive_filter = 'D'.into();
        assert_eq!(search.service_filter().drives.letters(), ['D']);
        search.clear_transient_results();
        page(&mut search, &[]);
        assert_eq!(search.cached_available_drives, ['C', 'D']);
        // Supplemental tagged rows can introduce another drive.
        page(&mut search, &['E', 'D']);
        assert_eq!(search.cached_filtered_indices, [1]);
        assert_eq!(search.cached_available_drives, ['C', 'D', 'E']);

        search.remove_filter(ActiveFilter::Drive('D'));
        page(&mut search, &['E']);
        assert_eq!(search.cached_available_drives, ['E']);
    }

    #[test]
    fn selected_drives_match_as_alternatives_and_can_be_removed_individually() {
        let mut search = state();
        search.results = ['C', 'D', 'E']
            .into_iter()
            .map(|drive| mtt_search_protocol::SearchResultItem {
                name: "file.ts".into(),
                full_path: format!(r"{drive}:\file.ts"),
                is_dir: false,
                size: 1,
            })
            .collect();
        search.drive_filter.set('E', true);
        search.drive_filter.set('D', true);
        assert_eq!(
            search.active_filters(),
            [ActiveFilter::Drive('D'), ActiveFilter::Drive('E')]
        );
        let visible = |search: &mut GlobalSearchState| {
            search
                .ensure_filter_cache(&Default::default(), 0, &GlobalSearchTagFilter::All)
                .to_vec()
        };
        assert_eq!(visible(&mut search), [1, 2]);
        search.remove_filter(ActiveFilter::Drive('D'));
        assert_eq!(visible(&mut search), [2]);
        search.remove_filter(ActiveFilter::Drive('E'));
        assert_eq!(visible(&mut search), [0, 1, 2]);
    }

    #[test]
    fn defaults_and_unparsed_dates_are_not_active() {
        let mut search = state();
        assert!(search.active_filters().is_empty());
        search.created_after_text = "12/3".into();
        assert!(search.active_filters().is_empty());
    }

    #[test]
    fn each_restriction_is_listed_and_removed_on_its_own() {
        let mut search = state();
        search.drive_filter = 'D'.into();
        search.tag_filter = GlobalSearchTagFilter::Selected(vec![4, 9]);
        search.min_size_mb = Some(100);
        search.created_before = Some(1_700_000_000);
        search.created_before_text = "11/14/2023".into();
        assert_eq!(
            search.active_filters(),
            [
                ActiveFilter::Drive('D'),
                ActiveFilter::Tag(4),
                ActiveFilter::Tag(9),
                ActiveFilter::MinSizeMb(100),
                ActiveFilter::CreatedBefore,
            ]
        );

        search.remove_filter(ActiveFilter::Tag(4));
        assert_eq!(search.tag_filter, GlobalSearchTagFilter::Selected(vec![9]));
        search.remove_filter(ActiveFilter::Tag(9));
        assert_eq!(search.tag_filter, GlobalSearchTagFilter::All);
        search.remove_filter(ActiveFilter::CreatedBefore);
        assert!(search.created_before.is_none() && search.created_before_text.is_empty());
        assert_eq!(
            search.active_filters(),
            [ActiveFilter::Drive('D'), ActiveFilter::MinSizeMb(100)]
        );
    }

    #[test]
    fn reset_keeps_the_query_and_category() {
        let mut search = state();
        search.query = "report".into();
        search.category = GlobalSearchCategory::Documents;
        search.drive_filter = 'C'.into();
        search.tag_filter = GlobalSearchTagFilter::Any;
        search.max_size_mb = Some(5);
        search.created_after = Some(1);
        search.created_after_text = "01/01/1970".into();
        search.reset_advanced_filters();
        assert!(search.active_filters().is_empty());
        assert!(search.created_after_text.is_empty());
        assert_eq!(search.query, "report");
        assert_eq!(search.category, GlobalSearchCategory::Documents);
    }
}

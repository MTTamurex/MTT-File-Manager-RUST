use super::{CreatedMetadataState, GlobalSearchState, TooltipRequest};

#[derive(Clone, Copy)]
pub(crate) struct TooltipTimestamps {
    pub(crate) modified: u64,
    pub(crate) created: Option<u64>,
}

impl GlobalSearchState {
    pub(crate) fn tooltip_timestamps(&mut self, index: usize, path: &str) -> TooltipTimestamps {
        let cached = self.metadata_cache.get(path).copied();
        let (modified, created, creation_missing) = if self.everything_view.is_active() {
            self.everything_view
                .row(index)
                .map_or((None, None, true), |row| {
                    (row.modified, row.created, row.created.is_none())
                })
        } else {
            (
                cached
                    .map(|dates| dates.modified)
                    .or_else(|| self.sort_modified_ts_for_index(index)),
                self.created_ts_for_index(index),
                matches!(
                    self.created_ts_cache.get(index),
                    None | Some(CreatedMetadataState::Pending)
                ),
            )
        };

        if cached.is_none()
            && (modified.is_none() || creation_missing)
            && !self.tooltip_metadata_inflight.contains(path)
            && (self.sort_metadata_inflight.contains(path)
                || self.created_metadata_inflight.contains(path)
                || self
                    .tooltip_sender
                    .send(TooltipRequest::Metadata(path.to_owned()))
                    .is_ok())
        {
            self.tooltip_metadata_inflight.insert(path.to_owned());
        }

        TooltipTimestamps {
            modified: modified.or(cached.map(|dates| dates.modified)).unwrap_or(0),
            created: created.or(cached.and_then(|dates| dates.created)),
        }
    }

    pub(crate) fn apply_tooltip_metadata(
        &mut self,
        path: String,
        size: Option<u64>,
        modified: u64,
        created: Option<u64>,
    ) {
        let was_tooltip_request = self.tooltip_metadata_inflight.remove(&path);
        self.apply_sort_metadata(&path, modified);
        self.apply_created_metadata(&path, created);
        if was_tooltip_request {
            if let Some(size) = size {
                self.size_cache.put(path.clone(), Some(size));
            }
            self.metadata_cache
                .put(path, TooltipTimestamps { modified, created });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::everything_view::test_view;

    #[test]
    fn a_virtual_tooltip_loads_the_missing_creation_date_once() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let (tooltip_sender, requests) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.tooltip_sender = tooltip_sender;
        search.everything_view = test_view(1, 0..1);
        let path = search.result(0).unwrap().full_path.clone();

        assert_eq!(search.tooltip_timestamps(0, &path).created, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(TooltipRequest::Metadata(requested)) if requested == path
        ));
        assert_eq!(search.tooltip_timestamps(0, &path).created, None);
        assert!(requests.try_recv().is_err());

        search.apply_tooltip_metadata(path.clone(), Some(42), 20, Some(10));
        let dates = search.tooltip_timestamps(0, &path);
        assert_eq!(dates.modified, 20);
        assert_eq!(dates.created, Some(10));
        assert_eq!(search.size_cache.peek(&path), Some(&Some(42)));
        assert!(requests.try_recv().is_err());

        search.metadata_cache.pop(&path);
        assert_eq!(search.tooltip_timestamps(0, &path).created, None);
        assert!(requests.try_recv().is_ok());
        search.apply_tooltip_metadata(path.clone(), None, 0, None);
        assert_eq!(search.tooltip_timestamps(0, &path).created, None);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn a_loaded_result_does_not_retry_a_known_missing_creation_date() {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let (tooltip_sender, requests) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.tooltip_sender = tooltip_sender;
        search.sort_mode = super::super::GlobalSearchSortMode::ModifiedDate;
        let view = test_view(1, 0..1);
        let item = view.row(0).unwrap().item.clone();
        let path = item.full_path.clone();
        search.results.push(item);
        search.apply_tooltip_metadata(path.clone(), None, 20, None);

        let dates = search.tooltip_timestamps(0, &path);
        assert_eq!(dates.modified, 20);
        assert_eq!(dates.created, None);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn the_tooltip_worker_reads_creation_time_without_replacing_the_indexed_modified_time() {
        use std::sync::Arc;
        use std::time::{Duration, UNIX_EPOCH};

        use crate::app::global_search_state::everything_view::EverythingView;
        use crate::app::global_search_state::TooltipResponse;
        use crate::infrastructure::disk_cache::ThumbnailDiskCache;
        use crate::infrastructure::everything_search::window::{Window, WindowRow};
        use crate::workers::everything_window_worker::{WindowClient, WindowResponse};

        let file = tempfile::NamedTempFile::new().unwrap();
        let metadata = file.as_file().metadata().unwrap();
        let created = metadata
            .created()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let indexed_modified = metadata
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 1;
        let path = file.path().to_str().unwrap();
        let ctx = eframe::egui::Context::default();
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        let disk_cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
        search.spawn_tooltip_worker(disk_cache, &ctx);

        let (client, requests, responses) = WindowClient::test_channels();
        search.everything_view = EverythingView::with_test_client(client);
        let fixture = test_view(1, 0..1);
        let query = fixture.query().unwrap().clone();
        let mut item = fixture.row(0).unwrap().item.clone();
        item.full_path = path.to_owned();
        assert!(search.everything_view.start(query, &ctx, None));
        let request = requests.try_recv().unwrap();
        responses
            .send(WindowResponse {
                generation: request.generation,
                page: request.page,
                result: Ok(Window {
                    total: 1,
                    rows: vec![WindowRow {
                        item,
                        created: None,
                        modified: Some(indexed_modified),
                    }],
                }),
                trace: None,
            })
            .unwrap();
        search.everything_view.poll();

        let pending = search.tooltip_timestamps(0, path);
        assert_eq!(pending.modified, indexed_modified);
        assert_eq!(pending.created, None);
        let TooltipResponse::Metadata {
            path: response_path,
            size,
            modified_ts,
            created_ts,
        } = search
            .tooltip_receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
        else {
            panic!("expected a metadata response");
        };
        search.apply_tooltip_metadata(response_path, size, modified_ts, created_ts);

        let dates = search.tooltip_timestamps(0, path);
        assert_eq!(dates.created, Some(created));
        assert_eq!(dates.modified, indexed_modified);
    }
}

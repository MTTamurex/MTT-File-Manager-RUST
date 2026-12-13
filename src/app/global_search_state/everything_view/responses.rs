use std::sync::{mpsc::TryRecvError, Arc};

use super::{EverythingView, Interrupted, ViewEvent, ViewRow};

impl EverythingView {
    /// Applies buffered pages before considering whether the worker stopped.
    pub(crate) fn poll(&mut self) -> Vec<ViewEvent> {
        let Some(client) = &self.client else {
            return Vec::new();
        };
        let mut events = Vec::new();
        let channel_state = loop {
            let response = match client.receiver.try_recv() {
                Ok(response) => response,
                Err(state) => break state,
            };
            if response.generation != self.generation || self.query.is_none() {
                continue;
            }
            match response.result {
                Ok(window) => {
                    if self.shown_generation != self.generation {
                        self.shown_generation = self.generation;
                        self.pages.clear();
                        self.pinned.clear();
                    }
                    self.total = Some(window.total);
                    // Once evicted, the page may be requested again.
                    self.requested.remove(&response.page);
                    self.failed_pages.remove(&response.page);
                    let rows: Arc<[ViewRow]> = window.rows.into_iter().map(ViewRow::from).collect();
                    self.pages.put(response.page, rows);
                    events.push(ViewEvent::Answered {
                        total: window.total,
                        trace: response.trace,
                    });
                }
                Err(error) => {
                    if self.shown_generation != self.generation {
                        self.requested.remove(&response.page);
                        events.push(ViewEvent::Failed(error));
                    } else if matches!(error, Interrupted::Unavailable(_))
                        && self.failed_pages.insert(response.page)
                    {
                        // Allow one retry on demand without retrying every frame.
                        self.requested.remove(&response.page);
                    }
                }
            }
        };
        if channel_state == TryRecvError::Disconnected {
            self.client = None;
            // A replacement worker must be able to accept the missing pages.
            self.requested.clear();
            self.failed_pages.clear();
            if self.waiting() && events.is_empty() {
                self.stop();
                events.push(ViewEvent::WorkerStopped);
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;
    use crate::app::global_search_state::everything_view::test_view;
    use crate::app::global_search_state::GlobalSearchState;
    use crate::infrastructure::everything_search::window::Window;
    use crate::workers::everything_window_worker::{WindowClient, WindowResponse, PAGE_ROWS};

    #[test]
    fn a_worker_that_stops_after_accepting_a_search_signals_recovery_once() {
        let mut view = test_view(1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        view.client = Some(client);
        let query = view.query().unwrap().clone();
        assert!(view.start(query, &egui::Context::default(), None));
        requests.try_recv().unwrap();
        assert!(view.poll().is_empty());
        assert!(view.waiting());

        drop(responses);

        assert!(matches!(view.poll().as_slice(), [ViewEvent::WorkerStopped]));
        assert!(!view.is_active() && !view.waiting());
        assert!(view.poll().is_empty());
    }

    #[test]
    fn a_buffered_first_page_is_applied_even_after_the_worker_stops() {
        let mut view = test_view(1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        view.client = Some(client);
        let query = view.query().unwrap().clone();
        assert!(view.start(query, &egui::Context::default(), None));
        let request = requests.try_recv().unwrap();
        responses
            .send(WindowResponse {
                generation: request.generation,
                page: request.page,
                result: Ok(Window {
                    rows: Vec::new(),
                    total: 0,
                }),
                trace: None,
            })
            .unwrap();
        drop(responses);

        assert!(matches!(
            view.poll().as_slice(),
            [ViewEvent::Answered { total: 0, .. }]
        ));
        assert!(!view.waiting());
        assert!(view.client.is_none());
    }

    #[test]
    fn a_page_lost_with_the_worker_can_be_requested_again_without_clearing_cached_rows() {
        let ctx = egui::Context::default();
        let next_row = PAGE_ROWS as usize;
        let mut view = test_view(PAGE_ROWS + 1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        view.client = Some(client);
        view.request_rows(next_row..next_row + 1, &ctx);
        let old_request = requests.try_recv().unwrap();
        drop(responses);
        assert!(view.poll().is_empty());
        assert!(view.row(0).is_some());
        assert_eq!(view.total(), Some(PAGE_ROWS + 1));
        assert!(view.client.is_none());

        view.request_rows(0..1, &ctx);
        assert!(view.client.is_none(), "cached pages need no worker");

        let (client, requests, _responses) = WindowClient::test_channels();
        view.client = Some(client);
        view.request_rows(next_row..next_row + 1, &ctx);
        let retried = requests.try_recv().unwrap();
        assert_eq!(retried.page, old_request.page);
        assert_eq!(retried.generation, old_request.generation);
    }

    #[test]
    fn a_later_page_can_be_retried_once_on_demand() {
        use crate::infrastructure::everything_search::Unavailable;

        let ctx = egui::Context::default();
        let next_row = PAGE_ROWS as usize;
        let mut view = test_view(PAGE_ROWS + 1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        view.client = Some(client);
        let fail_next_page = || {
            let request = requests.try_recv().unwrap();
            assert_eq!(request.page, 1);
            responses
                .send(WindowResponse {
                    generation: request.generation,
                    page: request.page,
                    result: Err(Unavailable::Unresponsive.into()),
                    trace: None,
                })
                .unwrap();
        };

        view.request_rows(next_row..next_row + 1, &ctx);
        fail_next_page();
        assert!(view.poll().is_empty());
        assert!(view.row(0).is_some());
        assert_eq!(requests.try_recv().err(), Some(TryRecvError::Empty));

        view.request_rows(next_row..next_row + 1, &ctx);
        view.request_rows(next_row..next_row + 1, &ctx);
        fail_next_page();
        assert!(view.poll().is_empty());
        view.request_rows(next_row..next_row + 1, &ctx);
        assert_eq!(requests.try_recv().err(), Some(TryRecvError::Empty));
    }

    #[test]
    fn the_search_watchdog_rejects_a_late_first_page() {
        use std::time::{Duration, Instant};

        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        let mut view = test_view(1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        view.client = Some(client);
        let query = view.query().unwrap().clone();
        assert!(view.start(query, &egui::Context::default(), None));
        let request = requests.try_recv().unwrap();
        search.everything_view = view;
        search.loading = true;
        search.in_flight_started_at = Some(Instant::now() - Duration::from_secs(20));

        assert!(search.expire_search_if_due(Duration::from_secs(12)));
        responses
            .send(WindowResponse {
                generation: request.generation,
                page: request.page,
                result: Ok(Window {
                    rows: Vec::new(),
                    total: 0,
                }),
                trace: None,
            })
            .unwrap();

        assert!(!search.loading);
        assert!(!search.everything_view.is_active());
        assert!(search.everything_view.poll().is_empty());
    }

    #[test]
    fn previous_virtual_rows_stay_visible_but_inactive_until_the_new_search_answers() {
        use crate::infrastructure::everything_search::window::WindowRow;

        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.everything_view = test_view(1, 0..1);
        let (client, requests, responses) = WindowClient::test_channels();
        let view = &mut search.everything_view;
        view.client = Some(client);
        let mut query = view.query().unwrap().clone();
        query.text = "report".into();
        assert!(view.start(query, &egui::Context::default(), None));
        let request = requests.try_recv().unwrap();

        assert_eq!(search.result_count(), 1);
        assert!(!search.can_act_on_search_results());

        let mut item = search.result(0).unwrap().clone();
        item.name = "report.txt".into();
        item.full_path = r"C:\Data\report.txt".into();
        responses
            .send(WindowResponse {
                generation: request.generation,
                page: request.page,
                result: Ok(Window {
                    total: 1,
                    rows: vec![WindowRow {
                        item,
                        created: None,
                        modified: None,
                    }],
                }),
                trace: None,
            })
            .unwrap();

        assert!(matches!(
            search.everything_view.poll().as_slice(),
            [ViewEvent::Answered { total: 1, .. }]
        ));
        assert!(search.can_act_on_search_results());
        assert_eq!(search.result(0).unwrap().name, "report.txt");
    }
}

use std::sync::mpsc::{self, Receiver, Sender};

use super::{
    everything_page, start_mtt_search_worker, GlobalSearchRequest, GlobalSearchResponse, SearchJob,
    SearchSource,
};

/// Give Everything its own request queue so MTT status and service RPCs
/// cannot delay an Everything search.
pub fn start_global_search_worker(
    receiver: Receiver<GlobalSearchRequest>,
    sender: Sender<GlobalSearchResponse>,
    ctx: eframe::egui::Context,
) {
    let (mtt, mtt_requests) = mpsc::channel();
    start_mtt_search_worker(mtt_requests, sender.clone(), ctx.clone());
    let (everything, everything_requests) = mpsc::channel();
    let fallback = mtt.clone();
    std::thread::spawn(move || run_everything(everything_requests, fallback, sender, ctx));
    std::thread::spawn(move || route_requests(receiver, mtt, everything));
}

fn route_requests(
    receiver: Receiver<GlobalSearchRequest>,
    mtt: Sender<GlobalSearchRequest>,
    everything: Sender<SearchJob>,
) {
    while let Ok(request) = receiver.recv() {
        if matches!(
            request,
            GlobalSearchRequest::Search {
                source: SearchSource::Everything,
                ..
            }
        ) {
            if let Some(job) = request.into_search_job() {
                if !job.cancellation.is_cancelled() {
                    let _ = everything.send(job);
                }
            }
        } else {
            let _ = mtt.send(request);
        }
    }
}

fn run_everything(
    receiver: Receiver<SearchJob>,
    fallback: Sender<GlobalSearchRequest>,
    sender: Sender<GlobalSearchResponse>,
    ctx: eframe::egui::Context,
) {
    let mut worker = None;
    while let Ok(first) = receiver.recv() {
        let latest = std::iter::once(first)
            .chain(receiver.try_iter())
            .filter(|job| !job.cancellation.is_cancelled())
            .last();
        if let Some(mut job) = latest.filter(|job| !job.cancellation.is_cancelled()) {
            if !everything_page::dispatch(&mut worker, &mut job, &sender, &ctx) {
                let _ = fallback.send(job.into_request());
            }
        }
    }
}

impl GlobalSearchRequest {
    pub(super) fn into_search_job(self) -> Option<SearchJob> {
        let Self::Search {
            query,
            mode,
            source,
            offset,
            page,
            limit,
            filter,
            everything_tags,
            trace,
            cancellation,
        } = self
        else {
            return None;
        };
        Some(SearchJob {
            query,
            mode,
            source,
            offset,
            page,
            limit,
            filter,
            everything_tags,
            trace,
            cancellation,
        })
    }
}

impl SearchJob {
    fn into_request(self) -> GlobalSearchRequest {
        let Self {
            query,
            mode,
            source,
            offset,
            page,
            limit,
            filter,
            everything_tags,
            trace,
            cancellation,
        } = self;
        GlobalSearchRequest::Search {
            query,
            mode,
            source,
            offset,
            page,
            limit,
            filter,
            everything_tags,
            trace,
            cancellation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn everything_search_is_delivered_while_mtt_status_is_still_pending() {
        let (submit, requests) = mpsc::channel();
        let (mtt, mtt_requests) = mpsc::channel();
        let (everything, everything_requests) = mpsc::channel();
        let router = std::thread::spawn(move || route_requests(requests, mtt, everything));
        submit.send(GlobalSearchRequest::CheckStatus).unwrap();
        submit
            .send(
                SearchJob {
                    query: "report final".into(),
                    mode: Default::default(),
                    source: SearchSource::Everything,
                    offset: 0,
                    page: None,
                    limit: 100,
                    filter: Default::default(),
                    everything_tags: None,
                    trace: None,
                    cancellation: Default::default(),
                }
                .into_request(),
            )
            .unwrap();

        let external = everything_requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(external.query, "report final");
        assert!(matches!(
            mtt_requests.try_recv(),
            Ok(GlobalSearchRequest::CheckStatus)
        ));
        drop(submit);
        router.join().unwrap();
    }
}

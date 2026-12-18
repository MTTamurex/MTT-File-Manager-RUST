//! Drain only siblings already queued by the UI. Publish confirmed rows before
//! returning unresolved jobs to the queue for an individual lookup.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui;
use mtt_search_protocol::{fits_folder_size_batch, FolderMeasurement, MAX_FOLDER_SIZE_BATCH};

use crate::app::folder_size_state::{BatchSizeRequest, BatchSizeResult, FolderContentSummary};
use crate::infrastructure::{
    delete_engine::activity::DeleteActivity, global_search::FolderSizeClient, indexing_drives,
};

use super::folder_size_service::{self, ErrorKind};

#[cfg(test)]
mod tests;

type Measurements = Result<Vec<Option<FolderMeasurement>>, String>;

/// One unusual name (a trailing dot or space, or an overlong path) would
/// otherwise make the service refuse every sibling sent with it.
fn fits_batch(path: &Path) -> bool {
    let parent = path.parent().and_then(Path::to_str);
    let name = path.file_name().and_then(|name| name.to_str());
    parent
        .zip(name)
        .is_some_and(|(parent, name)| fits_folder_size_batch(parent, name))
}

/// A deletion or panel timeout can cancel a single row during a retry delay.
/// Remember the positions sent on this attempt: more cancellations may arrive
/// while the pipe is open and must not shift a reply onto its neighbour.
fn query_remaining(
    rows: &[BatchSizeRequest],
    query: impl FnOnce(Vec<String>) -> Measurements,
) -> Measurements {
    let mut positions = Vec::with_capacity(rows.len());
    let mut names = Vec::with_capacity(rows.len());
    for (i, (path, _, _, job)) in rows.iter().enumerate() {
        if !job.cancel.load(Ordering::Acquire) {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Invalid folder size batch")?;
            names.push(name.to_owned());
            positions.push(i);
        }
    }
    if names.is_empty() {
        return Err("cancelled".into());
    }
    let reply = query(names)?;
    if reply.len() != positions.len() {
        return Err("Unexpected folder size batch response".into());
    }
    if positions.len() == rows.len() {
        return Ok(reply);
    }
    let mut slots = vec![None; rows.len()];
    for (i, value) in positions.into_iter().zip(reply) {
        slots[i] = value;
    }
    Ok(slots)
}

pub(super) struct Queue<'a> {
    input: mpsc::Receiver<BatchSizeRequest>,
    output: &'a mpsc::Sender<BatchSizeResult>,
    generation: &'a AtomicU64,
    deletions: &'a Arc<DeleteActivity>,
    ctx: &'a egui::Context,
    client: &'a FolderSizeClient,
    // Keep a different parent/generation unclaimed so the panel can take it.
    pending: Option<BatchSizeRequest>,
    singles: VecDeque<BatchSizeRequest>,
    legacy_until: Option<Instant>,
}

impl<'a> Queue<'a> {
    pub(super) fn new(
        input: mpsc::Receiver<BatchSizeRequest>,
        output: &'a mpsc::Sender<BatchSizeResult>,
        generation: &'a AtomicU64,
        deletions: &'a Arc<DeleteActivity>,
        ctx: &'a egui::Context,
        client: &'a FolderSizeClient,
    ) -> Self {
        Self {
            input,
            output,
            generation,
            deletions,
            ctx,
            client,
            pending: None,
            singles: VecDeque::new(),
            legacy_until: None,
        }
    }

    fn group(
        &mut self,
        indexed: impl FnOnce(&Path) -> bool,
    ) -> Option<(Vec<BatchSizeRequest>, bool)> {
        let first = loop {
            let request = self
                .pending
                .take()
                .or_else(|| folder_size_service::next_job(self.client, &self.input))?;
            let (path, generation, _, job) = &request;
            if *generation == self.generation.load(Ordering::Acquire)
                && !path.as_os_str().is_empty()
                && job.try_claim()
            {
                break request;
            }
        };
        // GetVolumeInformationW can be slow on mapped drives. Keep its answer
        // for the single worker and never claim a queue of local scans.
        let use_index = indexed(&first.0);
        if !use_index
            || self
                .legacy_until
                .is_some_and(|until| Instant::now() < until)
            || indexing_drives::is_reindexing_for_path(&first.0)
        {
            return Some((vec![first], use_index));
        }
        let generation = first.1;
        let parent = match first.0.parent() {
            Some(parent) if fits_batch(&first.0) => parent.to_path_buf(),
            _ => return Some((vec![first], use_index)),
        };
        let mut group = vec![first];
        while group.len() < MAX_FOLDER_SIZE_BATCH {
            let Ok(next) = self.input.try_recv() else {
                break;
            };
            // A row the service would refuse ends the group unclaimed. It is
            // then looked up on its own, and the siblings after it regroup.
            if next.1 != generation || next.0.parent() != Some(&parent) || !fits_batch(&next.0) {
                self.pending = Some(next);
                break;
            }
            if next.3.try_claim() {
                group.push(next);
            }
        }
        Some((group, use_index))
    }

    fn finish(
        &self,
        request: BatchSizeRequest,
        summary: Option<FolderContentSummary>,
        cancelled: bool,
    ) {
        let (folder_path, request_generation, request_epoch, _) = request;
        let _ = self.output.send(BatchSizeResult {
            folder_path,
            request_generation,
            request_epoch,
            complete: true,
            cancelled,
            service_failure: !cancelled && summary.is_none(),
            summary,
        });
    }

    fn resolve(
        &mut self,
        group: Vec<BatchSizeRequest>,
        query: impl Fn(&str, Vec<String>, &dyn Fn() -> bool) -> Measurements,
    ) {
        let mut guards = Vec::with_capacity(group.len());
        let mut active = Vec::with_capacity(group.len());
        for request in group {
            let (path, _, _, job) = &request;
            // Same policy as an individual job: the drive's sizes may have
            // been turned off while these rows were queued.
            if !crate::infrastructure::folder_size_policy::sizes_available(path) {
                job.cancel.store(true, Ordering::Release);
            }
            let guard = self.deletions.scan(path, &job.cancel);
            if let Some(guard) = guard.filter(|_| !job.cancel.load(Ordering::Acquire)) {
                guards.push(guard);
                active.push(request);
            } else {
                self.finish(request, None, true);
            }
        }
        if active.is_empty() {
            self.ctx.request_repaint();
            return;
        }
        let (path, generation, ..) = &active[0];
        let parent = path.parent().expect("grouped siblings have a parent");
        let cancelled = || {
            self.generation.load(Ordering::Acquire) != *generation
                || active
                    .iter()
                    .all(|(_, _, _, job)| job.cancel.load(Ordering::Acquire))
        };
        let budget = folder_size_service::volume_pauses().budget(path, Instant::now());
        let result = match (parent.to_str(), budget) {
            (_, None) => Err(folder_size_service::VOLUME_PAUSED.to_string()),
            (Some(parent_str), Some(budget)) => {
                let outcome =
                    folder_size_service::with_retries(parent, 0, budget, cancelled, || {
                        query_remaining(&active, |names| query(parent_str, names, &cancelled))
                    });
                if !cancelled() {
                    folder_size_service::volume_pauses().record(path, &outcome, Instant::now());
                }
                outcome
            }
            _ => Err("Invalid folder size batch".into()),
        };
        if self.generation.load(Ordering::Acquire) != *generation {
            return;
        }
        let mut service_failure = false;
        let slots = match result {
            Ok(slots) => slots,
            Err(error) => {
                super::folder_size_indexing::note_disabled(path, &error);
                if error == "Invalid request" {
                    // Older services reject unknown bincode discriminants. A
                    // service upgrade can take effect without restarting the UI.
                    self.legacy_until = Some(Instant::now() + Duration::from_secs(60));
                }
                service_failure = ErrorKind::of(&error).is_service_state();
                vec![None; active.len()]
            }
        };
        for (request, slot) in active.into_iter().zip(slots) {
            if request.3.cancel.load(Ordering::Acquire) {
                self.finish(request, None, true);
            } else if let Some(size) = slot {
                let summary = FolderContentSummary::complete(size.bytes, size.files, size.folders);
                self.finish(request, Some(summary), false);
            } else if service_failure {
                self.finish(request, None, false);
            } else {
                request.3.release_for_retry();
                self.singles.push_back(request);
            }
        }
        self.ctx.request_repaint();
    }
}

impl Iterator for Queue<'_> {
    type Item = (BatchSizeRequest, bool);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(request) = self.singles.pop_front() {
                if request.1 != self.generation.load(Ordering::Acquire) || !request.3.try_claim() {
                    continue;
                }
                let indexed = !indexing_drives::is_disabled_for_path(&request.0);
                return Some((request, indexed));
            }
            let (mut group, use_index) =
                self.group(super::filesystem_workers::is_indexed_ntfs_volume)?;
            if group.len() == 1 {
                return group.pop().map(|request| (request, use_index));
            }
            let client = self.client;
            self.resolve(group, |parent, names, cancelled| {
                client.folder_size_batch(parent, names, cancelled)
            });
        }
    }
}

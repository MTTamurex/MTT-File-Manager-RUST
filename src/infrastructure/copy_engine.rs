//! Optional filesystem transfers/deletion, retained until results are dismissed.
pub(crate) mod diagnostics;
mod text;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub use text::OperationText;

/// Snapshot the display folder once, using only the submitted paths.
pub(crate) fn selection_parent(paths: &[PathBuf]) -> Option<PathBuf> {
    let (first, rest) = paths.split_first()?;
    let parent = first.parent()?;
    (!parent.as_os_str().is_empty() && rest.iter().all(|path| path.parent() == Some(parent)))
        .then(|| parent.to_path_buf())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub kind: OutcomeKind,
    /// Additional diagnostics only. The dashboard derives cancellation,
    /// deletion errors and retained sources from the outcome and counters.
    pub message: Option<OperationText>,
}

impl Outcome {
    /// Cancelling an operation doesn't erase failures that already occurred.
    pub(crate) fn has_error(&self, job: &CopyOperation) -> bool {
        self.kind == OutcomeKind::Failed
            || job
                .deletion
                .as_ref()
                .is_some_and(|d| d.failures.load(Ordering::Relaxed) > 0)
            || matches!(
                self.message,
                Some(OperationText::TransferFailures(_) | OperationText::TransferError(_))
            )
    }
}

pub struct CopyOperation {
    pub moving: bool,
    pub deletion: Option<crate::infrastructure::delete_engine::DeleteProgress>,
    pub source_label: Option<OperationText>,
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
    pub progress: mtt_copy_engine::Progress,
    closed: AtomicBool,
    outcome: Mutex<Option<(Outcome, Duration)>>,
}

impl CopyOperation {
    pub(crate) fn is_cleanup(&self) -> bool {
        self.deletion.as_ref().is_some_and(|d| d.cleanup.is_some())
    }

    /// Closing is not minimization: exclude the job from the dashboard and its
    /// restore indicator, while its worker safely completes cancellation.
    pub fn close(&self) {
        if self.outcome().is_none() {
            self.progress.cancel();
        }
        self.closed.store(true, Ordering::Release);
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(outcome, _)| outcome.clone())
    }

    /// Includes preparation and I/O waits, but excludes user-requested pauses.
    /// Terminal durations are retained independently of panel visibility.
    pub fn elapsed(&self) -> Duration {
        let outcome = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
        outcome
            .as_ref()
            .map(|(_, elapsed)| *elapsed)
            .unwrap_or_else(|| self.progress.active_elapsed())
    }
}

#[derive(Default)]
pub struct CopyRuntime {
    pub enabled: AtomicBool,
    /// Recycle-Bin deletions run without a prompt; permanent ones still ask.
    pub skip_recycle_confirmation: AtomicBool,
    /// Same-volume items are recycled by writing the bin entry directly.
    pub direct_recycle: AtomicBool,
    /// Copies and cross-volume moves compare each file with its source.
    pub verify_copies: AtomicBool,
    pub(crate) empty_recycle_bin_running: AtomicBool,
    pub delete_activity: Arc<crate::infrastructure::delete_engine::activity::DeleteActivity>,
    next_id: AtomicU64,
    jobs: Mutex<BTreeMap<u64, Arc<CopyOperation>>>,
}

impl CopyRuntime {
    pub fn start(&self, sources: Vec<PathBuf>, destination: PathBuf) -> CopyJob {
        self.start_operation(sources, destination, None, false, None)
    }

    pub fn start_move(&self, sources: Vec<PathBuf>, destination: PathBuf) -> CopyJob {
        self.start_operation(sources, destination, None, true, None)
    }

    pub fn start_delete(&self, sources: Vec<PathBuf>, permanently: bool) -> CopyJob {
        self.start_delete_with_label(sources, permanently, None)
    }

    pub(crate) fn start_cleanup(
        &self,
        label: OperationText,
        permanently: bool,
        total: usize,
    ) -> CopyJob {
        let mut deletion = crate::infrastructure::delete_engine::DeleteProgress::new(permanently);
        deletion.cleanup = Some(Default::default());
        // Publish the known total together with the job, before worker preparation.
        deletion.total.store(total as u64, Ordering::Relaxed);
        self.start_operation(
            Vec::new(),
            PathBuf::new(),
            Some(deletion),
            false,
            Some(label),
        )
    }

    pub fn start_delete_with_label(
        &self,
        sources: Vec<PathBuf>,
        permanently: bool,
        source_label: Option<OperationText>,
    ) -> CopyJob {
        self.start_operation(
            sources,
            PathBuf::new(),
            Some(crate::infrastructure::delete_engine::DeleteProgress::new(
                permanently,
            )),
            false,
            source_label,
        )
    }

    fn start_operation(
        &self,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        deletion: Option<crate::infrastructure::delete_engine::DeleteProgress>,
        moving: bool,
        source_label: Option<OperationText>,
    ) -> CopyJob {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let progress = mtt_copy_engine::Progress::default();
        progress.verify.store(
            self.verify_copies.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        let operation = Arc::new(CopyOperation {
            moving,
            deletion,
            source_label,
            sources,
            destination,
            progress,
            closed: AtomicBool::new(false),
            outcome: Mutex::new(None),
        });
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, operation.clone());
        CopyJob { operation }
    }

    pub fn jobs(&self) -> Vec<(u64, Arc<CopyOperation>)> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        // Closed jobs stay owned until cancellation completes, but cannot
        // reappear as minimized entries or retained results afterward.
        jobs.retain(|_, operation| {
            !operation.closed.load(Ordering::Acquire) || operation.outcome().is_none()
        });
        jobs.iter()
            .filter(|(_, operation)| !operation.closed.load(Ordering::Acquire))
            .map(|(&id, operation)| (id, operation.clone()))
            .collect()
    }

    /// Only terminal results can be dismissed. Use close() for cancel-and-close;
    /// minimizing keeps active jobs visible through the restore indicator.
    pub fn dismiss(&self, id: u64) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.get(&id).is_some_and(|job| job.outcome().is_some()) {
            jobs.remove(&id);
        }
    }
}

pub struct CopyJob {
    pub operation: Arc<CopyOperation>,
}

impl CopyJob {
    pub fn finish(&self, outcome: Outcome) {
        *self
            .operation
            .outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            Some((outcome, self.operation.progress.active_elapsed()));
    }
}

impl Drop for CopyJob {
    fn drop(&mut self) {
        let mut outcome = self
            .operation
            .outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if outcome.is_none() {
            *outcome = Some((
                Outcome {
                    kind: OutcomeKind::Failed,
                    message: Some(OperationText::Key(if self.operation.deletion.is_some() {
                        "delete_engine.interrupted"
                    } else if self.operation.moving {
                        "move_engine.interrupted"
                    } else {
                        "copy_engine.interrupted"
                    })),
                },
                self.operation.progress.active_elapsed(),
            ));
        }
    }
}

#[cfg(test)]
mod tests;

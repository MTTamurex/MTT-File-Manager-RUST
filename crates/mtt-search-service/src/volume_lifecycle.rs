use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::drive_selection::DriveSelection;
use crate::indexing_progress::IndexingProgress;
use crate::usn_journal::DiscoveredVolume;
use crate::volume_indices::{self, SharedVolumeIndices};

mod identity;
mod publication;
mod runtime;
mod search_access;
mod usage;
mod worker;

#[cfg(test)]
use identity::normalize_volume_id;
use identity::volume_ids_match;
pub(crate) use search_access::VolumeSearchAccess;
use usage::VolumeUsage;
pub(crate) use usage::VolumeUseGuard;
pub(crate) use worker::VolumeStopSignal;
use worker::WorkerCompletion;

const REMOVE_WAIT_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct VolumeLifecycle {
    global_shutdown: Arc<AtomicBool>,
    indices: SharedVolumeIndices,
    indexing_progress: Arc<IndexingProgress>,
    discovery_wake: Sender<()>,
    next_generation: AtomicU64,
    runtimes: Mutex<HashMap<char, Arc<VolumeRuntime>>>,
    drive_selection: DriveSelection,
}

struct VolumeRuntime {
    drive_letter: char,
    volume_id: String,
    volume_serial: u32,
    usage: Arc<VolumeUsage>,
    worker: Mutex<Option<WorkerState>>,
}

#[derive(Clone)]
struct WorkerState {
    generation: u64,
    stop: VolumeStopSignal,
    completion: Arc<WorkerCompletion>,
}

pub(crate) struct VolumeWorkerTicket {
    runtime: Arc<VolumeRuntime>,
    generation: u64,
    completion: Arc<WorkerCompletion>,
    stop: VolumeStopSignal,
    indexing_progress: Arc<IndexingProgress>,
    discovery_wake: Sender<()>,
}

impl VolumeLifecycle {
    pub(crate) fn new(
        global_shutdown: Arc<AtomicBool>,
        indices: SharedVolumeIndices,
        indexing_progress: Arc<IndexingProgress>,
        discovery_wake: Sender<()>,
    ) -> Arc<Self> {
        Arc::new(Self {
            global_shutdown,
            indices,
            indexing_progress,
            discovery_wake,
            next_generation: AtomicU64::new(1),
            runtimes: Mutex::new(HashMap::new()),
            drive_selection: DriveSelection::default(),
        })
    }

    pub(crate) fn reconcile_discovered_volumes(&self, discovered: &[DiscoveredVolume]) {
        self.retire_idle_replacements();
        let mut present = HashSet::new();
        for volume in discovered {
            if volume.volume_id.is_empty() {
                eprintln!(
                    "[SERVICE] Skipping indexing for {}:\\ because its volume identity is unavailable",
                    volume.drive_letter
                );
                continue;
            }
            present.insert(volume.drive_letter);
            let _ = self.ensure_runtime(volume);
        }

        let stale: Vec<(char, String, u32)> = self
            .runtimes
            .lock()
            .iter()
            .filter(|(letter, runtime)| !present.contains(letter) && !runtime.usage.is_removing())
            .map(|(&letter, runtime)| (letter, runtime.volume_id.clone(), runtime.volume_serial))
            .collect();

        for (letter, volume_id, volume_serial) in stale {
            self.disconnect_volume(letter, &volume_id, volume_serial);
        }
    }

    pub(crate) fn claim_worker(
        self: &Arc<Self>,
        volume: &DiscoveredVolume,
    ) -> Option<VolumeWorkerTicket> {
        let runtime = self.ensure_runtime(volume)?;
        let mut worker = runtime.worker.lock();
        if runtime.usage.is_removing() || self.global_shutdown.load(Ordering::Acquire) {
            return None;
        }

        if worker.is_some() {
            return None;
        }

        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let completion = Arc::new(WorkerCompletion::new());
        let stop = VolumeStopSignal::new(self.global_shutdown.clone()).with_publisher(
            publication::VolumeIndexPublisher::new(self, &runtime, generation),
        );
        *worker = Some(WorkerState {
            generation,
            stop: stop.clone(),
            completion: completion.clone(),
        });

        Some(VolumeWorkerTicket {
            runtime: runtime.clone(),
            generation,
            completion,
            stop,
            indexing_progress: self.indexing_progress.clone(),
            discovery_wake: self.discovery_wake.clone(),
        })
    }

    pub(crate) fn prepare_remove_identity(&self, volume_id: &str, volume_serial: u32) -> bool {
        self.prepare_operation(volume_id, volume_serial, true)
    }

    /// Maintenance notifications cannot veto the operation. Keep the volume
    /// suspended even if draining existing work exceeds the callback budget.
    pub(crate) fn prepare_maintenance_identity(&self, volume_id: &str, volume_serial: u32) -> bool {
        self.prepare_operation(volume_id, volume_serial, false)
    }

    fn prepare_operation(
        &self,
        volume_id: &str,
        volume_serial: u32,
        restore_on_timeout: bool,
    ) -> bool {
        let Some(runtime) = self.runtime_for_identity(volume_id, volume_serial) else {
            return true;
        };

        let worker = {
            let worker = runtime.worker.lock();
            runtime.usage.begin_removal();
            worker.clone()
        };
        if let Some(worker) = &worker {
            worker.stop.request_stop();
        }

        let deadline = Instant::now() + REMOVE_WAIT_TIMEOUT;
        let usage_idle = runtime.usage.wait_until_idle(deadline);
        let worker_finished = worker
            .as_ref()
            .is_none_or(|worker| worker.completion.wait_until(deadline));

        if usage_idle && worker_finished {
            return true;
        }

        eprintln!(
            "[PNP] Service handles remain active for {}:\\ (io_idle={}, indexer_stopped={})",
            runtime.drive_letter, usage_idle, worker_finished
        );
        self.remove_index_if_owned(&runtime);
        self.indexing_progress.clear(runtime.drive_letter);
        if restore_on_timeout {
            runtime.usage.cancel_removal();
            let _ = self.discovery_wake.send(());
        }
        false
    }

    pub(crate) fn removal_failed_identity(&self, volume_id: &str, volume_serial: u32) {
        if let Some(runtime) = self.runtime_for_identity(volume_id, volume_serial) {
            if runtime.usage.is_removing() {
                self.remove_index_if_owned(&runtime);
                self.indexing_progress.clear(runtime.drive_letter);
            }
            runtime.usage.cancel_removal();
        }
        let _ = self.discovery_wake.send(());
    }

    pub(crate) fn is_removing(&self, volume_id: &str, volume_serial: u32) -> bool {
        self.runtime_for_identity(volume_id, volume_serial)
            .is_some_and(|runtime| runtime.usage.is_removing())
    }

    pub(crate) fn is_shutting_down(&self) -> bool {
        self.global_shutdown.load(Ordering::Acquire)
    }

    pub(crate) fn is_drive_suspended(&self, letter: char) -> bool {
        self.runtimes
            .lock()
            .get(&letter)
            .is_some_and(|runtime| runtime.usage.is_removing())
    }

    pub(crate) fn drive_selection(&self) -> &DriveSelection {
        &self.drive_selection
    }

    /// Discovery must not touch suspended drives nor drives whose indexing
    /// the user turned off.
    pub(crate) fn is_drive_excluded(&self, letter: char) -> bool {
        self.is_drive_suspended(letter) || self.drive_selection.is_disabled(letter)
    }

    pub(crate) fn wake_discovery(&self) {
        let _ = self.discovery_wake.send(());
    }

    pub(crate) fn disconnect_by_identity(&self, volume_id: &str, volume_serial: u32) {
        if let Some(runtime) = self.runtime_for_identity(volume_id, volume_serial) {
            self.disconnect_volume(runtime.drive_letter, volume_id, volume_serial);
        }
    }

    pub(crate) fn acquire_volume(&self, drive_letter: char) -> Result<Option<VolumeUseGuard>, ()> {
        let runtime = self.runtimes.lock().get(&drive_letter).cloned();
        match runtime {
            Some(runtime) => runtime.usage.acquire().map(Some).ok_or(()),
            None => Ok(None),
        }
    }

    fn runtime_for_identity(
        &self,
        volume_id: &str,
        volume_serial: u32,
    ) -> Option<Arc<VolumeRuntime>> {
        self.runtimes
            .lock()
            .values()
            .find(|runtime| {
                volume_ids_match(&runtime.volume_id, volume_id)
                    && runtime.volume_serial == volume_serial
            })
            .cloned()
    }

    fn disconnect_volume(&self, drive_letter: char, volume_id: &str, volume_serial: u32) {
        let disconnected = {
            let mut runtimes = self.runtimes.lock();
            let matches = runtimes.get(&drive_letter).is_some_and(|runtime| {
                volume_ids_match(&runtime.volume_id, volume_id)
                    && runtime.volume_serial == volume_serial
            });
            if matches {
                let runtime = runtimes.remove(&drive_letter).unwrap();
                let worker = runtime.worker.lock();
                runtime.usage.begin_removal();
                if let Some(worker) = worker.as_ref() {
                    worker.stop.request_stop();
                }
                self.remove_index_if_owned(&runtime);
                self.indexing_progress.clear(drive_letter);
                true
            } else {
                false
            }
        };

        if disconnected {
            let _ = self.discovery_wake.send(());
        }
    }

    fn remove_index_if_owned(&self, runtime: &VolumeRuntime) {
        volume_indices::remove_volume_if_identity_matches(
            &self.indices,
            runtime.drive_letter,
            &runtime.volume_id,
            runtime.volume_serial,
        );
    }
}

impl VolumeWorkerTicket {
    pub(crate) fn stop_signal(&self) -> VolumeStopSignal {
        self.stop.clone()
    }
}

impl Drop for VolumeWorkerTicket {
    fn drop(&mut self) {
        {
            let mut worker = self.runtime.worker.lock();
            if worker
                .as_ref()
                .is_some_and(|state| state.generation == self.generation)
            {
                *worker = None;
            }
        }
        if self.stop.was_requested() {
            self.indexing_progress.clear(self.runtime.drive_letter);
            let _ = self.discovery_wake.send(());
        }
        self.completion.finish();
    }
}

#[cfg(test)]
mod tests;

//! Recycle Bin check-and-repair commands. The scan and the actions run on a
//! background thread holding the Recycle Bin operation guard, so they never
//! overlap emptying the bin or removing bin items.
use crate::app::recycle_bin_repair_state::{RepairAction, RepairMessage, RepairPhase};
use crate::app::state::ImageViewerApp;
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::recycle_bin::repair;
use rust_i18n::t;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;

impl ImageViewerApp {
    pub fn can_repair_recycle_bin(&self) -> bool {
        self.navigation_state.is_recycle_bin_view
            && self.recycle_bin_repair_state.phase == RepairPhase::Idle
            && !self
                .file_operation_state
                .copy_runtime
                .empty_recycle_bin_running
                .load(Ordering::Acquire)
    }

    pub fn start_recycle_bin_repair(&mut self) {
        if !self.can_repair_recycle_bin() {
            return;
        }
        self.recycle_bin_repair_state.reset();
        self.recycle_bin_repair_state.phase = RepairPhase::Scanning;
        self.spawn_recycle_bin_repair(|cancelled| RepairMessage::Scanned(repair::scan(cancelled)));
    }

    /// Asks for a destination folder, then moves the selected entries there.
    pub fn recover_recycle_bin_selection(&mut self) {
        let entries = self.recycle_bin_repair_state.selected_entries();
        if entries.is_empty() {
            return;
        }
        let Some(destination) = rfd::FileDialog::new()
            .set_title(t!("recycle_bin_repair.choose_folder").as_ref())
            .pick_folder()
        else {
            return;
        };
        if destination
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
        {
            self.notifications
                .warning(t!("operations.invalid_move_destination").to_string());
            return;
        }
        self.recycle_bin_repair_state.phase = RepairPhase::Working(RepairAction::Recover);
        self.spawn_recycle_bin_repair(move |cancelled| {
            RepairMessage::Applied(
                RepairAction::Recover,
                repair::recover(&entries, &destination, cancelled),
            )
        });
    }

    /// Permanent deletion always passes through the confirmation step.
    pub fn confirm_recycle_bin_repair_delete(&mut self) {
        if self.recycle_bin_repair_state.selection_totals().0 > 0 {
            self.recycle_bin_repair_state.phase = RepairPhase::ConfirmDelete;
        }
    }

    pub fn delete_recycle_bin_selection(&mut self) {
        if self.recycle_bin_repair_state.phase != RepairPhase::ConfirmDelete {
            return;
        }
        let entries = self.recycle_bin_repair_state.selected_entries();
        self.recycle_bin_repair_state.phase = RepairPhase::Working(RepairAction::Delete);
        self.spawn_recycle_bin_repair(move |cancelled| {
            RepairMessage::Applied(RepairAction::Delete, repair::delete(&entries, cancelled))
        });
    }

    pub fn back_to_recycle_bin_repair_review(&mut self) {
        let state = &mut self.recycle_bin_repair_state;
        if matches!(
            state.phase,
            RepairPhase::ConfirmDelete | RepairPhase::Done(_)
        ) {
            state.report = None;
            state.phase = RepairPhase::Review;
        }
    }

    /// Closing discards the scan or the result; while an action runs, use
    /// `cancel_recycle_bin_repair` so its report still arrives.
    pub fn close_recycle_bin_repair(&mut self) {
        self.recycle_bin_repair_state.reset();
    }

    /// A scan is discarded; an action stops before its next entry and still
    /// reports what it completed.
    pub fn cancel_recycle_bin_repair(&mut self) {
        let state = &mut self.recycle_bin_repair_state;
        match state.phase {
            RepairPhase::Working(_) => state.cancel.store(true, Ordering::Relaxed),
            _ => state.reset(),
        }
    }

    /// Applies the background result, if any; called once per frame.
    pub fn poll_recycle_bin_repair(&mut self) {
        let state = &mut self.recycle_bin_repair_state;
        let Some(receiver) = &state.receiver else {
            return;
        };
        let message = match receiver.try_recv() {
            Ok(message) => message,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                state.receiver = None;
                state.phase = RepairPhase::Failed(t!("recycle_bin_repair.failed").to_string());
                return;
            }
        };
        state.receiver = None;
        match message {
            RepairMessage::Scanned(Ok(report)) => state.scanned(report),
            RepairMessage::Applied(action, Ok(report)) => state.applied(action, report),
            RepairMessage::Scanned(Err(error)) | RepairMessage::Applied(_, Err(error))
                if error.kind() == std::io::ErrorKind::Interrupted =>
            {
                state.reset();
            }
            RepairMessage::Scanned(Err(error)) | RepairMessage::Applied(_, Err(error)) => {
                log::warn!("[RecycleBin] Repair failed: {error}");
                state.phase = RepairPhase::Failed(
                    t!("recycle_bin_repair.failed_with", error = error.to_string()).to_string(),
                );
            }
            RepairMessage::Busy => {
                state.phase = RepairPhase::Failed(t!("recycle_bin_repair.busy").to_string());
            }
        }
    }

    fn spawn_recycle_bin_repair(
        &mut self,
        work: impl FnOnce(&dyn Fn() -> bool) -> RepairMessage + Send + 'static,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        let state = &mut self.recycle_bin_repair_state;
        state.receiver = Some(receiver);
        // Each task gets its own flag: an earlier cancelled one keeps its own.
        state.cancel = Arc::new(AtomicBool::new(false));
        let cancel = state.cancel.clone();
        let runtime = self.file_operation_state.copy_runtime.clone();
        let ctx = self.ui_ctx.clone();
        std::thread::spawn(move || {
            let message = match BinGuard::acquire(runtime) {
                Some(_guard) => work(&|| cancel.load(Ordering::Relaxed)),
                None => RepairMessage::Busy,
            };
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }
}

/// The guard emptying the bin and removing bin items also hold.
struct BinGuard(Arc<CopyRuntime>);

impl BinGuard {
    fn acquire(runtime: Arc<CopyRuntime>) -> Option<Self> {
        runtime
            .empty_recycle_bin_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(runtime))
    }
}

impl Drop for BinGuard {
    fn drop(&mut self) {
        self.0
            .empty_recycle_bin_running
            .store(false, Ordering::Release);
    }
}

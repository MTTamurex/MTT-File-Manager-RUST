//! State of the Recycle Bin check-and-repair modal:
//! scan → review → (delete confirmation) → action → result.
//!
//! The scan and the actions run on a background thread and report on a std
//! mpsc channel drained once per frame, like the cleanup scan.
use crate::infrastructure::windows::recycle_bin::repair::{ActionReport, HiddenEntry, ScanReport};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc::Receiver, Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepairPhase {
    Idle,
    Scanning,
    Review,
    ConfirmDelete,
    Working(RepairAction),
    Done(RepairAction),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairAction {
    Recover,
    Delete,
}

pub(crate) enum RepairMessage {
    Scanned(std::io::Result<ScanReport>),
    Applied(RepairAction, std::io::Result<ActionReport>),
    /// Another Recycle Bin operation is running.
    Busy,
}

pub(crate) struct RecycleBinRepairState {
    pub(crate) phase: RepairPhase,
    pub(crate) receiver: Option<Receiver<RepairMessage>>,
    /// Stops the running scan or action between entries.
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) hidden: Vec<HiddenEntry>,
    pub(crate) selected: Vec<bool>,
    pub(crate) orphan_records_removed: usize,
    pub(crate) bins: usize,
    pub(crate) unreadable_bins: usize,
    pub(crate) report: Option<ActionReport>,
}

impl Default for RecycleBinRepairState {
    fn default() -> Self {
        Self {
            phase: RepairPhase::Idle,
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            hidden: Vec::new(),
            selected: Vec::new(),
            orphan_records_removed: 0,
            bins: 0,
            unreadable_bins: 0,
            report: None,
        }
    }
}

impl RecycleBinRepairState {
    /// An action was asked to stop; it finishes its current entry first.
    pub(crate) fn is_cancelling(&self) -> bool {
        matches!(self.phase, RepairPhase::Working(_)) && self.cancel.load(Ordering::Relaxed)
    }

    /// Cancels any running work and returns to `Idle`.
    pub(crate) fn reset(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        *self = Self::default();
    }

    pub(crate) fn scanned(&mut self, report: ScanReport) {
        self.selected = vec![true; report.hidden.len()];
        self.hidden = report.hidden;
        self.orphan_records_removed = report.orphan_records_removed;
        self.bins = report.bins;
        self.unreadable_bins = report.unreadable_bins;
        self.phase = RepairPhase::Review;
    }

    pub(crate) fn selected_entries(&self) -> Vec<HiddenEntry> {
        self.hidden
            .iter()
            .zip(&self.selected)
            .filter(|(_, selected)| **selected)
            .map(|(entry, _)| entry.clone())
            .collect()
    }

    /// Selected entries and their total size.
    pub(crate) fn selection_totals(&self) -> (usize, u64) {
        self.hidden
            .iter()
            .zip(&self.selected)
            .filter(|(_, selected)| **selected)
            .fold((0, 0u64), |(count, size), (entry, _)| {
                (count + 1, size.saturating_add(entry.size))
            })
    }

    pub(crate) fn set_all(&mut self, selected: bool) {
        self.selected.iter_mut().for_each(|value| *value = selected);
    }

    /// After an action, the entries it completed are no longer hidden.
    pub(crate) fn applied(&mut self, action: RepairAction, report: ActionReport) {
        let kept: std::collections::HashSet<&std::path::Path> = report
            .skipped
            .iter()
            .map(|skipped| skipped.data.as_path())
            .collect();
        let (hidden, selected) = self
            .hidden
            .drain(..)
            .zip(self.selected.drain(..))
            .filter(|(entry, selected)| !*selected || kept.contains(entry.data.as_path()))
            .unzip();
        self.hidden = hidden;
        self.selected = selected;
        self.report = Some(report);
        self.phase = RepairPhase::Done(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::windows::recycle_bin::repair::{Skip, Skipped};
    use std::path::PathBuf;

    fn entry(name: &str, size: u64) -> HiddenEntry {
        HiddenEntry {
            data: PathBuf::from(format!(r"C:\$Recycle.Bin\account\$R{name}")),
            index: None,
            name: name.to_string(),
            is_dir: false,
            size,
            modified_unix: 0,
        }
    }

    fn scanned(names: &[(&str, u64)]) -> RecycleBinRepairState {
        let mut state = RecycleBinRepairState::default();
        state.scanned(ScanReport {
            hidden: names
                .iter()
                .map(|(name, size)| entry(name, *size))
                .collect(),
            orphan_records_removed: 3,
            bins: 2,
            unreadable_bins: 1,
        });
        state
    }

    #[test]
    fn a_scan_selects_every_hidden_entry_for_review() {
        let mut state = scanned(&[("ONE.txt", 10), ("TWO.txt", 5)]);
        assert_eq!(state.phase, RepairPhase::Review);
        assert_eq!(state.selection_totals(), (2, 15));
        state.selected[0] = false;
        assert_eq!(state.selection_totals(), (1, 5));
        assert_eq!(state.selected_entries(), [entry("TWO.txt", 5)]);
        state.set_all(false);
        assert_eq!(state.selection_totals(), (0, 0));
    }

    #[test]
    fn completed_entries_leave_the_list_and_skipped_ones_stay() {
        let mut state = scanned(&[("DONE.txt", 1), ("SKIPPED.txt", 2), ("UNSELECTED.txt", 3)]);
        state.selected[2] = false;
        state.applied(
            RepairAction::Delete,
            ActionReport {
                completed: 1,
                pending_deletion: 0,
                skipped: vec![Skipped {
                    data: entry("SKIPPED.txt", 2).data,
                    name: "SKIPPED.txt".to_string(),
                    reason: Skip::Failed,
                }],
            },
        );
        let names: Vec<_> = state
            .hidden
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["SKIPPED.txt", "UNSELECTED.txt"]);
        assert_eq!(state.selected, [true, false]);
        assert_eq!(state.phase, RepairPhase::Done(RepairAction::Delete));
    }

    #[test]
    fn only_a_running_action_reports_that_it_is_stopping() {
        let mut state = scanned(&[("ONE.txt", 1)]);
        state.cancel.store(true, Ordering::Relaxed);
        assert!(!state.is_cancelling());
        state.phase = RepairPhase::Working(RepairAction::Recover);
        assert!(state.is_cancelling());
        state.cancel.store(false, Ordering::Relaxed);
        assert!(!state.is_cancelling());
    }

    #[test]
    fn reset_cancels_running_work() {
        let mut state = scanned(&[("ONE.txt", 1)]);
        let cancel = state.cancel.clone();
        state.reset();
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(state.phase, RepairPhase::Idle);
        assert!(!state.cancel.load(Ordering::Relaxed));
    }
}

//! Count selected roots once, never Shell work units or recursive child callbacks.
use crate::infrastructure::copy_engine::{CopyOperation, OperationText, Outcome, OutcomeKind};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{Error, Result, HRESULT};
use windows::Win32::Foundation::{ERROR_CANCELLED, E_ABORT, S_OK};
use windows::Win32::UI::Shell::{
    COPYENGINE_E_CANCELLED, COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_ALREADY_DONE,
    COPYENGINE_S_COLLISIONRESOLVED, COPYENGINE_S_DONT_PROCESS_CHILDREN,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemState {
    NotStarted,
    Pending,
    Removed,
    /// The checked handle was closed and the name was absent in the pinned bin.
    /// A later occupant of that name is a different entry.
    Purged {
        index_handled: bool,
    },
    Failed,
}

/// What the operation removes, for its failure message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    WholeBin,
    SelectedItems,
}

impl Scope {
    pub(super) fn diagnostic(self, error: Option<&Error>, unconfirmed: bool) -> OperationText {
        let key = match self {
            Self::WholeBin => "operations.empty_recycle_bin_failed",
            Self::SelectedItems => "operations.delete_recycle_bin_items_failed",
        };
        OperationText::RecycleBin {
            error: error.map(|error| (key, error.to_string())),
            unconfirmed,
        }
    }
}

pub(super) struct Tracking {
    pub(super) operation: Arc<CopyOperation>,
    scope: Scope,
    items: Mutex<Vec<ItemState>>,
    shell_started: AtomicBool,
    finish_error: Mutex<Option<HRESULT>>,
    callback_results: Mutex<BTreeMap<(i32, bool), usize>>,
}

impl Tracking {
    pub(super) fn new(operation: Arc<CopyOperation>, total: usize) -> Self {
        Self::with_scope(operation, total, Scope::WholeBin)
    }

    pub(super) fn with_scope(operation: Arc<CopyOperation>, total: usize, scope: Scope) -> Self {
        Self {
            operation,
            scope,
            items: Mutex::new(vec![ItemState::NotStarted; total]),
            shell_started: AtomicBool::new(false),
            finish_error: Mutex::new(None),
            callback_results: Mutex::new(BTreeMap::new()),
        }
    }

    pub(super) fn shell_started(&self) {
        self.shell_started.store(true, Ordering::Relaxed);
    }

    pub(super) fn started(&self, index: usize) {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if items[index] == ItemState::NotStarted {
            items[index] = ItemState::Pending;
        }
    }

    pub(super) fn record(&self, index: usize, is_root: bool, result: HRESULT) {
        *self
            .callback_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((result.0, is_root))
            .or_default() += 1;
        // A post callback is itself evidence of an attempt, even without a pre.
        self.started(index);
        if is_cancellation(result) {
            self.operation.progress.cancel();
            return;
        }
        // S_OK is not the only successful completion. Conversely, informational
        // codes (skip, retry, pending, etc.) prove neither removal nor failure.
        let completed = [
            S_OK,
            COPYENGINE_S_DONT_PROCESS_CHILDREN,
            COPYENGINE_S_ALREADY_DONE,
            COPYENGINE_S_COLLISIONRESOLVED,
        ]
        .contains(&result);
        if result.is_ok() && !completed {
            return;
        }
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(items[index], ItemState::Failed | ItemState::Purged { .. }) {
            return;
        }
        let progress = self.operation.deletion.as_ref().unwrap();
        if result.is_err() {
            // A failed child makes the selected folder incomplete, but counts
            // as one failed root even when more descendants subsequently fail.
            if items[index] == ItemState::Removed {
                progress.permanently_removed.fetch_sub(1, Ordering::Relaxed);
                progress.removed.fetch_sub(1, Ordering::Relaxed);
            }
            items[index] = ItemState::Failed;
            progress.failed();
        } else if !is_root {
            // Keep the evidence of partial processing separate from root counts.
            progress.child_removed.store(true, Ordering::Relaxed);
        } else if items[index] == ItemState::Pending {
            items[index] = ItemState::Removed;
            progress.removed();
        }
    }

    pub(super) fn finish_result(&self, result: HRESULT) {
        if is_cancellation(result) {
            self.operation.progress.cancel();
        } else if result.is_err() {
            *self.finish_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        }
    }

    pub(super) fn reconcile_item(&self, index: usize, present: bool) {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let progress = self.operation.deletion.as_ref().unwrap();
        match (items[index], present) {
            (ItemState::NotStarted | ItemState::Pending, false) => {
                items[index] = ItemState::Removed;
                progress.removed();
            }
            (ItemState::Removed, true) => {
                // A callback is not sufficient if a fresh enumeration still
                // contains that same selected namespace entry.
                items[index] = ItemState::Pending;
                progress.permanently_removed.fetch_sub(1, Ordering::Relaxed);
                progress.removed.fetch_sub(1, Ordering::Relaxed);
            }
            // Preserve actual item failures even when the namespace entry has
            // disappeared; verification must not hide a reported Shell error.
            _ => {}
        }
    }

    /// Whether the entry at `index` is already confirmed as removed.
    pub(super) fn is_removed(&self, index: usize) -> bool {
        matches!(
            self.items.lock().unwrap_or_else(|e| e.into_inner())[index],
            ItemState::Removed | ItemState::Purged { .. }
        )
    }

    pub(super) fn index_handled(&self, index: usize) -> bool {
        matches!(
            self.items.lock().unwrap_or_else(|e| e.into_inner())[index],
            ItemState::Purged {
                index_handled: true
            }
        )
    }

    pub(super) fn confirm_purge(&self, index: usize, index_handled: bool) {
        self.confirm_removal(index, ItemState::Purged { index_handled });
    }

    /// Shell can report a denial before removing the same entry elevated.
    /// A partly removed folder keeps its data entry.
    pub(super) fn confirm_gone(&self, index: usize) {
        self.confirm_removal(index, ItemState::Removed);
    }

    fn confirm_removal(&self, index: usize, confirmed: ItemState) {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let progress = self.operation.deletion.as_ref().unwrap();
        match items[index] {
            ItemState::Purged { .. } => return,
            ItemState::Removed => {}
            ItemState::Failed => {
                progress.failures.fetch_sub(1, Ordering::Relaxed);
                progress.removed();
            }
            ItemState::NotStarted | ItemState::Pending => progress.removed(),
        }
        items[index] = confirmed;
    }

    pub(super) fn outcome(&self, result: Result<bool>) -> Outcome {
        // Aggregate codes only: never log Shell item names, identities or paths.
        for (&(code, is_root), &count) in self
            .callback_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            log::info!(
                "[RecycleBin] Delete callbacks: hresult=0x{:08X}, selected_root={}, count={}",
                code as u32,
                is_root,
                count
            );
        }
        let execution_error = result.as_ref().err().map(|error| error.code());
        let finish_error = *self.finish_error.lock().unwrap_or_else(|e| e.into_inner());
        // A subsequent E_ABORT must not hide the actual error reported at
        // FinishOperations, even if cancellation races with that error.
        let error = execution_error
            .filter(|code| !is_cancellation(*code))
            .or(finish_error)
            .or(execution_error);
        let cancelled = self.operation.progress.is_cancelled()
            || error.is_some_and(is_cancellation)
            // Shell also aborts batches on errors: do not mask those failures
            // as a user cancellation merely because the aborted bit is set.
            || (matches!(result, Ok(true)) && error.is_none());
        let progress = self.operation.deletion.as_ref().unwrap();
        progress.set_current(None);
        // Queuing does not remove entries. Once PerformOperations runs, even
        // an error can follow removals for which Shell omitted callbacks.
        let may_have_missing_callbacks =
            !cancelled && (result.is_ok() || self.shell_started.load(Ordering::Relaxed));
        let unresolved = self
            .items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|&&state| {
                state == ItemState::Pending
                    || (may_have_missing_callbacks && state == ItemState::NotStarted)
            })
            .count() as u64;
        progress.unconfirmed.store(unresolved, Ordering::Relaxed);
        let unconfirmed = !cancelled && unresolved > 0;
        let failures = progress.failures.load(Ordering::Relaxed);
        let operation_error = error.filter(|code| !is_cancellation(*code));
        if failures > 0 || operation_error.is_some() || unconfirmed {
            Outcome {
                kind: OutcomeKind::Failed,
                message: (operation_error.is_some() || unconfirmed).then(|| {
                    self.scope.diagnostic(
                        operation_error.map(Error::from_hresult).as_ref(),
                        unconfirmed,
                    )
                }),
            }
        } else if cancelled {
            Outcome {
                kind: OutcomeKind::Cancelled,
                message: None,
            }
        } else {
            Outcome {
                kind: OutcomeKind::Completed,
                message: None,
            }
        }
    }
}

pub(super) fn is_cancellation(result: HRESULT) -> bool {
    result == E_ABORT
        || result == COPYENGINE_E_USER_CANCELLED
        || result == COPYENGINE_E_CANCELLED
        || result == HRESULT::from_win32(ERROR_CANCELLED.0)
}

pub(super) fn error_message(scope: Scope, error: &Error) -> String {
    scope
        .diagnostic(Some(error), false)
        .localized(&rust_i18n::locale())
}

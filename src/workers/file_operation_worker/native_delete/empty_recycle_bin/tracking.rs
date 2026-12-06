//! Count selected roots once, never Shell work units or recursive child callbacks.
use crate::infrastructure::copy_engine::{CopyOperation, Outcome, OutcomeKind};
use std::collections::BTreeMap;
use std::sync::{atomic::Ordering, Arc, Mutex};
use windows::core::{Error, Result, HRESULT};
use windows::Win32::Foundation::{ERROR_CANCELLED, E_ABORT, S_OK};
use windows::Win32::UI::Shell::{
    COPYENGINE_E_CANCELLED, COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_ALREADY_DONE,
    COPYENGINE_S_COLLISIONRESOLVED, COPYENGINE_S_DONT_PROCESS_CHILDREN,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemState {
    Pending,
    Removed,
    Failed,
}

/// What the operation removes, for its failure message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    WholeBin,
    SelectedItems,
}

pub(super) struct Tracking {
    pub(super) operation: Arc<CopyOperation>,
    scope: Scope,
    items: Mutex<Vec<ItemState>>,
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
            items: Mutex::new(vec![ItemState::Pending; total]),
            finish_error: Mutex::new(None),
            callback_results: Mutex::new(BTreeMap::new()),
        }
    }

    pub(super) fn record(&self, index: usize, is_root: bool, result: HRESULT) {
        *self
            .callback_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((result.0, is_root))
            .or_default() += 1;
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
        if items[index] == ItemState::Failed {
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
        } else if is_root && completed && items[index] == ItemState::Pending {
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
            (ItemState::Pending, false) => {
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

    /// The entry's data entry is gone, checked on disk: everything it held
    /// was removed. An error Shell reported first does not stand — it reports
    /// an access denial before its elevation prompt and then removes the
    /// same entry elevated. A partly removed folder keeps its data entry.
    /// Whether the entry at `index` is already confirmed as removed.
    pub(super) fn is_removed(&self, index: usize) -> bool {
        self.items.lock().unwrap_or_else(|e| e.into_inner())[index] == ItemState::Removed
    }

    pub(super) fn confirm_gone(&self, index: usize) {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        let progress = self.operation.deletion.as_ref().unwrap();
        match items[index] {
            ItemState::Removed => {}
            ItemState::Failed => {
                items[index] = ItemState::Removed;
                progress.failures.fetch_sub(1, Ordering::Relaxed);
                progress.removed();
            }
            ItemState::Pending => {
                items[index] = ItemState::Removed;
                progress.removed();
            }
        }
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
        // Missing callbacks do not prove a deletion error, nor success.
        let unconfirmed = !cancelled
            && self
                .items
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&ItemState::Pending);
        let failures = progress.failures.load(Ordering::Relaxed);
        let operation_error = error.filter(|code| !is_cancellation(*code));
        if failures > 0 || operation_error.is_some() || unconfirmed {
            let mut messages = Vec::new();
            if failures > 0 {
                messages.push(rust_i18n::t!("delete_engine.failed", count = failures).to_string());
            }
            if let Some(code) = operation_error {
                messages.push(error_message(self.scope, &Error::from_hresult(code)));
            }
            if unconfirmed {
                messages
                    .push(rust_i18n::t!("operations.empty_recycle_bin_unconfirmed").to_string());
            }
            Outcome {
                kind: OutcomeKind::Failed,
                message: Some(messages.join("\n")),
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
    let error = error.to_string();
    match scope {
        Scope::WholeBin => rust_i18n::t!("operations.empty_recycle_bin_failed", error = error),
        Scope::SelectedItems => {
            rust_i18n::t!("operations.delete_recycle_bin_items_failed", error = error)
        }
    }
    .to_string()
}

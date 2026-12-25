//! The Shell opens its own DELETE handle. Validate the reviewed tree from
//! PreDeleteItem so Shell preparation is outside the validation window.

use super::*;
use crate::infrastructure::windows::shell_operations::{
    comparable_path, recycle_single_item_if, RecycleSingleError,
};
use std::sync::OnceLock;

impl RunOutcome<'_> {
    /// Returns false when cancellation leaves this item pending.
    pub(super) fn recycle(
        &mut self,
        item: &CleanupCandidate,
        safe_path: &Path,
        cutoff: Option<u64>,
        hwnd: SendHwnd,
    ) -> bool {
        let path = &item.path;
        if let Err(reason) = candidate_metadata(safe_path, item) {
            return self.rejected(path, reason);
        }
        let checked = Arc::new(OnceLock::new());
        let decision = checked.clone();
        let operation = self.job.operation.clone();
        let expected = comparable_path(safe_path);
        let reviewed = item.clone();
        let result = recycle_single_item_if(safe_path, hwnd.0, move |actual| {
            let cancelled = || operation.progress.is_cancelled();
            let status = if comparable_path(actual) == expected {
                // Release the checked handle before returning control to the Shell.
                revalidate(actual, &reviewed, cutoff, None, &cancelled).map(drop)
            } else {
                Err(Rejection::Stale("rejected"))
            };
            let allow = status.is_ok() && !cancelled();
            decision.set(status).is_ok() && allow
        });

        match (result, checked.get().cloned()) {
            (_, Some(Err(reason))) => return self.rejected(path, reason),
            (Ok(()), Some(Ok(()))) => self.deleted(path),
            _ if self.job.operation.progress.is_cancelled() => return false,
            (Err(RecycleSingleError::NotRecyclable), _) => self.skip(path, "not_recyclable".into()),
            (Err(RecycleSingleError::Failed(code)), _) => {
                self.record_failure(path, safe_path, hresult_failure_reason(code.0 as u32));
            }
            (Ok(()), None) => self.skip(path, "unavailable".into()),
        }
        true
    }

    /// Only the reviewed root can be recycled. A smaller folder after a
    /// failure is not evidence that the Shell recycled any of its children.
    pub(super) fn record_failure(&mut self, path: &Path, safe_path: &Path, reason: String) {
        if safe_path
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            self.gone(path);
            return;
        }
        self.skip(path, reason);
    }
}

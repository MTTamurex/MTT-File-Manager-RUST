//! Item diagnostics travel with the operation, never through the activity log.
use crate::{Progress, Summary};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct ItemFailure {
    pub path: PathBuf,
    pub reason: String,
}

impl Progress {
    /// Preparation stops on the first error, before a Summary exists. Keep the
    /// path separately so callers still receive the original OS error and code.
    pub fn preflight_failure_path(&self) -> Option<&Path> {
        self.preflight_failure.get().map(PathBuf::as_path)
    }

    pub(crate) fn fail_at(&self, path: &Path, error: io::Error) -> io::Error {
        if error.kind() != io::ErrorKind::Interrupted {
            self.preflight_failure.get_or_init(|| path.to_owned());
        }
        error
    }
}

impl Summary {
    pub(crate) fn record_failure(&mut self, path: PathBuf, error: io::Error) {
        self.failed_items.push(ItemFailure {
            path,
            reason: error.to_string(),
        });
        self.failures = self.failed_items.len();
        self.first_error.get_or_insert(error);
    }
}

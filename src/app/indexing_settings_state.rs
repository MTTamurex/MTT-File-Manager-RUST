//! State of the Indexing settings page that outlives a frame.

use std::sync::{Arc, Mutex, MutexGuard};

/// A change sent to the service and not answered yet, or the last failure.
#[derive(Default)]
pub struct IndexingSaveState {
    pub pending: bool,
    pub error: Option<String>,
}

/// Shared with the thread that sends a change to the service.
#[derive(Clone, Default)]
pub struct SharedIndexingSaveState(Arc<Mutex<IndexingSaveState>>);

impl SharedIndexingSaveState {
    pub fn lock(&self) -> MutexGuard<'_, IndexingSaveState> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }
}

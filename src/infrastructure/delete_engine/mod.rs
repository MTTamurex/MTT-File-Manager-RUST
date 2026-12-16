//! Optional deletion backend. No enumeration-only pass precedes deletion.
pub mod activity;
pub mod confirmation;
pub(crate) mod permanent;
pub(crate) mod recycle;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub(crate) type RemovalObserver = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

pub struct DeleteProgress {
    /// Cleanup shares the operation window but uses its own deletion workflow.
    pub(crate) is_cleanup: bool,
    /// A Shell batch can leave roots without a definitive result, even on cancel.
    pub(crate) unconfirmed: AtomicU64,
    /// A child can be gone even though its selected Recycle Bin root remains.
    pub(crate) child_removed: AtomicBool,
    pub permanent_phase: AtomicBool,
    pub used_permanent_fallback: AtomicBool,
    pub confirmation: confirmation::Confirmation,
    pub permanently: bool,
    pub removed: AtomicU64,
    pub recycled: AtomicU64,
    pub permanently_removed: AtomicU64,
    pub failures: AtomicU64,
    pub total: AtomicU64,
    current: Mutex<Option<PathBuf>>,
}

impl DeleteProgress {
    pub fn new(permanently: bool) -> Self {
        Self {
            is_cleanup: false,
            unconfirmed: AtomicU64::new(0),
            child_removed: AtomicBool::new(false),
            permanent_phase: AtomicBool::new(false),
            used_permanent_fallback: AtomicBool::new(false),
            confirmation: Default::default(),
            permanently,
            removed: AtomicU64::new(0),
            recycled: AtomicU64::new(0),
            permanently_removed: AtomicU64::new(0),
            failures: AtomicU64::new(0),
            total: AtomicU64::new(0),
            current: Mutex::new(None),
        }
    }

    pub fn current(&self) -> Vec<PathBuf> {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub(crate) fn set_current(&self, path: Option<&Path>) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = path.map(Path::to_path_buf);
    }

    pub(crate) fn removed(&self) {
        self.permanently_removed.fetch_add(1, Ordering::Relaxed);
        self.removed.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn recycled(&self) {
        self.recycled.fetch_add(1, Ordering::Relaxed);
        self.removed.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn failed(&self) {
        self.failures.fetch_add(1, Ordering::Relaxed);
    }
}

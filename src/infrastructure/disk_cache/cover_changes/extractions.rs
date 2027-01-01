use crate::domain::folder_preview_validity::FolderPreviewValidity;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

pub(crate) enum ThumbnailExtraction {
    File {
        sequence: u64,
        committed: Arc<AtomicU64>,
    },
    /// A user-selected frame wins over automatic work started while saving it.
    Manual(Arc<AtomicU64>),
    Cover {
        extraction: FolderPreviewValidity,
        preview: FolderPreviewValidity,
    },
}

impl ThumbnailExtraction {
    pub(crate) fn is_current(&self) -> bool {
        match self {
            Self::File {
                sequence,
                committed,
            } => *sequence > committed.load(Ordering::Acquire),
            Self::Manual(committed) => committed.load(Ordering::Acquire) != u64::MAX,
            Self::Cover {
                extraction,
                preview,
            } => extraction.is_current() && preview.is_current(),
        }
    }
}

/// File jobs can finish WebP encoding out of order. Starting a new job does
/// not guarantee it will produce pixels, so retire older jobs only on commit.
#[derive(Default)]
pub(super) struct FileExtractions {
    sequence: u64,
    committed: HashMap<PathBuf, Weak<AtomicU64>>,
}

impl FileExtractions {
    pub(super) fn begin(&mut self, path: &Path) -> ThumbnailExtraction {
        let committed = self.tracker(path);
        ThumbnailExtraction::File {
            sequence: self.sequence,
            committed,
        }
    }

    pub(super) fn tracker(&mut self, path: &Path) -> Arc<AtomicU64> {
        self.sequence += 1;
        if self.sequence.is_multiple_of(1024) {
            self.committed.retain(|_, state| state.strong_count() > 0);
        }
        self.committed
            .get(path)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let state = Arc::new(AtomicU64::new(0));
                self.committed
                    .insert(path.to_owned(), Arc::downgrade(&state));
                state
            })
    }

    pub(super) fn record(&mut self, path: &Path, extraction: Option<&ThumbnailExtraction>) {
        match extraction {
            Some(ThumbnailExtraction::File {
                sequence,
                committed,
            }) => {
                committed.fetch_max(*sequence, Ordering::Release);
            }
            // A speculative cover must not cancel file pixels sent to the grid.
            Some(ThumbnailExtraction::Cover { .. }) => {}
            Some(ThumbnailExtraction::Manual(_)) | None => {
                if let Some(state) = self
                    .committed
                    .remove(path)
                    .and_then(|state| state.upgrade())
                {
                    state.store(u64::MAX, Ordering::Release);
                }
            }
        }
    }

    pub(super) fn cancel_under(&mut self, path: &Path) {
        self.committed.retain(|candidate, state| {
            if !candidate.starts_with(path) {
                return state.strong_count() > 0;
            }
            if let Some(state) = state.upgrade() {
                state.store(u64::MAX, Ordering::Release);
            }
            false
        });
    }
}

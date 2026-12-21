//! MTT: only the root swapchain follows the user's material preference.
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

const UNAVAILABLE: u8 = 0;
const OPAQUE: u8 = 1;
const TRANSLUCENT: u8 = 2;

/// Shared between the painter and the application's clone of `RenderState`.
/// egui outputs premultiplied colours; a straight-alpha surface is unsuitable.
#[derive(Clone, Default)]
pub struct RootAlpha(Arc<AtomicU8>);

impl RootAlpha {
    /// Whether the current window can blend its content with the desktop.
    pub fn supported(&self) -> bool {
        self.0.load(Ordering::Relaxed) != UNAVAILABLE
    }

    /// Change composition on the next paint, without replacing the window.
    pub fn request(&self, enabled: bool) {
        let target = if enabled { TRANSLUCENT } else { OPAQUE };
        let current = self.0.load(Ordering::Relaxed);
        if current != UNAVAILABLE && current != target {
            // A concurrent loss of support takes precedence over a UI request.
            let _ = self
                .0
                .compare_exchange(current, target, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.0.load(Ordering::Relaxed) == TRANSLUCENT
    }

    pub(super) fn set_supported(&self, supported: bool) {
        if !supported {
            self.0.store(UNAVAILABLE, Ordering::Relaxed);
        } else if !self.supported() {
            self.0.store(OPAQUE, Ordering::Relaxed);
        }
    }
}

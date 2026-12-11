//! MTT's own Properties windows: one native window per selection.
pub mod actions;
pub mod loader;
pub mod model;
pub mod security_editor;

use crate::infrastructure::windows::file_properties::PropertiesTarget;
use eframe::egui;
use loader::Shared;
use model::{Request, WindowModel};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub const MIN_SIZE: [f32; 2] = [420.0, 460.0];
pub const DEFAULT_SIZE: [f32; 2] = [460.0, 560.0];
pub const SIZE_PREFERENCE_KEY: &str = "properties_window_size";

pub struct PropertiesWindow {
    pub id: egui::ViewportId,
    pub shared: Shared,
    /// Loading starts on the first frame, when a context is at hand.
    pub started: bool,
    /// Chosen once, at the first frame; `Some(None)` leaves it to Windows.
    pub position: Option<Option<egui::Pos2>>,
}

#[derive(Default)]
pub struct PropertiesWindows {
    windows: Vec<PropertiesWindow>,
    next_id: u64,
}

impl PropertiesWindows {
    /// Opens a window for `target`, or brings the one already showing it forward.
    pub fn open(&mut self, target: PropertiesTarget) {
        let key = target.key();
        // Compared with each window's current target, which follows renames.
        for window in &self.windows {
            let mut model = window.shared.lock();
            if model.target.key() == key {
                model.focus = true;
                return;
            }
        }
        self.next_id += 1;
        self.windows.push(PropertiesWindow {
            id: egui::ViewportId::from_hash_of(("mtt_properties_window", self.next_id)),
            shared: Arc::new(Mutex::new(WindowModel::new(target))),
            started: false,
            position: None,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn windows_mut(&mut self) -> impl Iterator<Item = &mut PropertiesWindow> {
        self.windows.iter_mut()
    }

    /// Drops closed windows and returns what the windows asked of the main window.
    pub fn take_requests(&mut self) -> Vec<Request> {
        let mut requests = Vec::new();
        self.windows.retain(|window| {
            let mut model = window.shared.lock();
            requests.append(&mut model.requests);
            if model.closed {
                model.cancel.store(true, Ordering::Relaxed);
                model.hash_cancel.store(true, Ordering::Relaxed);
                if let Some(size) = model.size {
                    requests.push(Request::SaveSize(size));
                }
            }
            !model.closed
        });
        requests
    }

    /// Stops every window's background work (application exit). Returns the
    /// size of the last window that reported one, to be remembered.
    pub fn close_all(&mut self) -> Option<[f32; 2]> {
        let mut size = None;
        for window in &self.windows {
            let mut model = window.shared.lock();
            model.closed = true;
            model.cancel.store(true, Ordering::Relaxed);
            model.hash_cancel.store(true, Ordering::Relaxed);
            size = model.size.or(size);
        }
        self.windows.clear();
        size
    }
}

/// Window size within the minimum and a sane maximum.
pub fn clamp_size(size: [f32; 2]) -> [f32; 2] {
    let clamp = |value: f32, min: f32| {
        if value.is_finite() {
            value.clamp(min, 4096.0)
        } else {
            min
        }
    };
    [clamp(size[0], MIN_SIZE[0]), clamp(size[1], MIN_SIZE[1])]
}

#[cfg(test)]
mod tests;

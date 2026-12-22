use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemDragOrigin {
    #[default]
    FileView,
    GlobalSearch,
    Shelf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutboundDragInputGuard {
    #[default]
    Inactive,
    WaitingForRelease,
    WaitingForNewPress,
}

impl OutboundDragInputGuard {
    pub fn armed(primary_down: bool) -> Self {
        if primary_down {
            Self::WaitingForRelease
        } else {
            Self::WaitingForNewPress
        }
    }

    pub fn update(self, primary_down: bool, primary_press_received_by_egui: bool) -> Self {
        match self {
            Self::WaitingForRelease if primary_press_received_by_egui => Self::Inactive,
            Self::WaitingForRelease if !primary_down => Self::WaitingForNewPress,
            Self::WaitingForNewPress if primary_down && primary_press_received_by_egui => {
                Self::Inactive
            }
            current => current,
        }
    }
}

/// Frames the physical primary button may read as up before egui delivers the
/// release event. One frame covers a release that lands mid-pass.
const STALE_DRAG_BUTTON_UP_FRAMES: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleItemDragCheck {
    Keep,
    /// The button is physically up but egui has not reported the release yet.
    Recheck,
    Cancel,
}

/// Detects an item drag whose release went to another window (for example the
/// button was released after Alt+Tab). egui keeps the button down in that case,
/// so the drag would otherwise complete on the next click wherever it lands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaleItemDragMonitor {
    drag_seen: bool,
    button_up_frames: u8,
}

impl StaleItemDragMonitor {
    pub fn update(
        &mut self,
        dragging: bool,
        primary_pressed: bool,
        primary_released: bool,
        os_primary_down: bool,
    ) -> StaleItemDragCheck {
        if !dragging {
            *self = Self::default();
            return StaleItemDragCheck::Keep;
        }
        let drag_started_this_pass = !self.drag_seen;
        self.drag_seen = true;
        if primary_released {
            self.button_up_frames = 0;
            return StaleItemDragCheck::Keep;
        }
        // A drag holds the button, so a new press proves the release was missed.
        if primary_pressed && !drag_started_this_pass {
            *self = Self::default();
            return StaleItemDragCheck::Cancel;
        }
        if os_primary_down {
            self.button_up_frames = 0;
            return StaleItemDragCheck::Keep;
        }
        self.button_up_frames = self.button_up_frames.saturating_add(1);
        if self.button_up_frames >= STALE_DRAG_BUTTON_UP_FRAMES {
            *self = Self::default();
            StaleItemDragCheck::Cancel
        } else {
            StaleItemDragCheck::Recheck
        }
    }
}

#[derive(Clone, Debug)]
pub struct PendingDragMoveConfirmation {
    pub(crate) filesystem_preview: bool,
    pub(crate) preview_parent: Option<PathBuf>,
    pub(crate) preview: std::sync::OnceLock<super::copy_panel_state::selection::Snapshot>,
    pub paths: Vec<PathBuf>,
    pub dest_folder: PathBuf,
    pub source_folder: Option<PathBuf>,
    pub origin: ItemDragOrigin,
}

impl PendingDragMoveConfirmation {
    pub fn new(
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        source_folder: Option<PathBuf>,
        origin: ItemDragOrigin,
    ) -> Self {
        // Move resolution and drop validation already excluded archive entries.
        // Only classify the remaining path syntax for the preview.
        let filesystem_preview = !paths.is_empty()
            && std::iter::once(&dest_folder).chain(&paths).all(|path| {
                path.is_absolute()
                    && crate::infrastructure::security::classify_shell_namespace_path(path)
                        .is_none()
            });
        Self {
            filesystem_preview,
            preview: Default::default(),
            preview_parent: if filesystem_preview {
                crate::infrastructure::copy_engine::selection_parent(&paths)
            } else {
                None
            },
            paths,
            dest_folder,
            source_folder,
            origin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OutboundDragInputGuard, StaleItemDragCheck, StaleItemDragMonitor};

    #[test]
    fn outbound_guard_requires_release_then_a_new_press() {
        let guard = OutboundDragInputGuard::armed(true);
        assert_eq!(
            guard.update(true, false),
            OutboundDragInputGuard::WaitingForRelease
        );

        let guard = guard.update(false, false);
        assert_eq!(guard, OutboundDragInputGuard::WaitingForNewPress);
        assert_eq!(
            guard.update(false, false),
            OutboundDragInputGuard::WaitingForNewPress
        );
        assert_eq!(
            guard.update(true, false),
            OutboundDragInputGuard::WaitingForNewPress
        );
        assert_eq!(guard.update(true, true), OutboundDragInputGuard::Inactive);
    }

    #[test]
    fn new_egui_press_proves_a_missed_release_occurred() {
        assert_eq!(
            OutboundDragInputGuard::WaitingForRelease.update(true, true),
            OutboundDragInputGuard::Inactive
        );
    }

    #[test]
    fn outbound_guard_arms_for_new_press_when_button_is_already_up() {
        assert_eq!(
            OutboundDragInputGuard::armed(false),
            OutboundDragInputGuard::WaitingForNewPress
        );
    }

    #[test]
    fn native_window_drag_does_not_release_outbound_guard() {
        let guard = OutboundDragInputGuard::WaitingForNewPress;

        // A non-client window drag changes the physical button state but does
        // not produce a primary PointerButton event for egui.
        assert_eq!(
            guard.update(true, false),
            OutboundDragInputGuard::WaitingForNewPress
        );
        assert_eq!(
            guard.update(false, false),
            OutboundDragInputGuard::WaitingForNewPress
        );
    }

    #[test]
    fn stale_drag_monitor_keeps_a_held_drag() {
        let mut monitor = StaleItemDragMonitor::default();
        for _ in 0..5 {
            assert_eq!(
                monitor.update(true, false, false, true),
                StaleItemDragCheck::Keep
            );
        }
    }

    #[test]
    fn stale_drag_monitor_waits_one_pass_for_a_late_release_event() {
        let mut monitor = StaleItemDragMonitor::default();
        assert_eq!(
            monitor.update(true, false, false, true),
            StaleItemDragCheck::Keep
        );
        assert_eq!(
            monitor.update(true, false, false, false),
            StaleItemDragCheck::Recheck
        );
        assert_eq!(
            monitor.update(true, false, true, false),
            StaleItemDragCheck::Keep
        );
    }

    #[test]
    fn stale_drag_monitor_cancels_when_button_stays_up_without_release() {
        let mut monitor = StaleItemDragMonitor::default();
        assert_eq!(
            monitor.update(true, false, false, false),
            StaleItemDragCheck::Recheck
        );
        assert_eq!(
            monitor.update(true, false, false, false),
            StaleItemDragCheck::Cancel
        );
    }

    #[test]
    fn stale_drag_monitor_cancels_on_a_new_press_after_returning() {
        let mut monitor = StaleItemDragMonitor::default();
        assert_eq!(
            monitor.update(true, false, false, true),
            StaleItemDragCheck::Keep
        );
        assert_eq!(
            monitor.update(true, true, false, true),
            StaleItemDragCheck::Cancel
        );
    }

    #[test]
    fn stale_drag_monitor_ignores_the_press_of_a_drag_starting_this_pass() {
        let mut monitor = StaleItemDragMonitor::default();
        assert_eq!(
            monitor.update(true, true, false, true),
            StaleItemDragCheck::Keep
        );
    }

    #[test]
    fn stale_drag_monitor_resets_between_drags() {
        let mut monitor = StaleItemDragMonitor::default();
        monitor.update(true, false, false, true);
        monitor.update(false, false, false, true);
        assert_eq!(
            monitor.update(true, true, false, true),
            StaleItemDragCheck::Keep
        );
    }
}

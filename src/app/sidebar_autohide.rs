//! Reveal state of auto-hidden sidebars: a sidebar whose auto-hide option is
//! on and which is not pinned opens over the content when the pointer touches
//! its window edge, and closes shortly after the pointer leaves it.

use std::time::{Duration, Instant};

/// Grace period after the pointer leaves an open sidebar before it closes.
pub(crate) const HIDE_DELAY: Duration = Duration::from_millis(350);

/// Where the pointer is relative to one auto-hidden sidebar this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EdgeProbe {
    /// The pointer touches the window edge the sidebar slides out from.
    pub at_edge: bool,
    /// The pointer is over the open sidebar.
    pub over_panel: bool,
    /// Something in progress (a popup, a drag, a rename) keeps it open.
    pub hold: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EdgeReveal {
    open: bool,
    left_at: Option<Instant>,
}

impl EdgeReveal {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// The pointer has left and the sidebar closes once [`HIDE_DELAY`] ends.
    pub(crate) fn is_closing(&self) -> bool {
        self.left_at.is_some()
    }

    /// `enabled`: auto-hide is on and the sidebar is not pinned. Returns
    /// whether the sidebar opened or closed.
    pub(crate) fn update(&mut self, enabled: bool, probe: EdgeProbe, now: Instant) -> bool {
        let was_open = self.open;
        if !enabled {
            self.open = false;
            self.left_at = None;
        } else if !self.open {
            self.open = probe.at_edge;
        } else if probe.at_edge || probe.over_panel || probe.hold {
            self.left_at = None;
        } else {
            let left_at = *self.left_at.get_or_insert(now);
            if now.duration_since(left_at) >= HIDE_DELAY {
                self.open = false;
                self.left_at = None;
            }
        }
        was_open != self.open
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SidebarReveal {
    pub left: EdgeReveal,
    pub right: EdgeReveal,
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_EDGE: EdgeProbe = EdgeProbe {
        at_edge: true,
        over_panel: false,
        hold: false,
    };
    const OVER: EdgeProbe = EdgeProbe {
        at_edge: false,
        over_panel: true,
        hold: false,
    };
    const AWAY: EdgeProbe = EdgeProbe {
        at_edge: false,
        over_panel: false,
        hold: false,
    };

    #[test]
    fn opens_only_at_the_edge_and_only_when_enabled() {
        let now = Instant::now();
        let mut reveal = EdgeReveal::default();
        assert!(!reveal.update(true, OVER, now));
        assert!(!reveal.update(false, AT_EDGE, now));
        assert!(!reveal.is_open());
        assert!(reveal.update(true, AT_EDGE, now));
        assert!(reveal.is_open());
    }

    #[test]
    fn stays_open_over_the_panel_and_closes_after_the_delay() {
        let start = Instant::now();
        let mut reveal = EdgeReveal::default();
        reveal.update(true, AT_EDGE, start);
        assert!(!reveal.update(true, OVER, start + HIDE_DELAY * 4));
        assert!(!reveal.update(true, AWAY, start + HIDE_DELAY * 5));
        assert!(reveal.is_closing());
        // Coming back before the delay ends cancels the close.
        reveal.update(true, OVER, start + HIDE_DELAY * 5 + HIDE_DELAY / 2);
        assert!(!reveal.is_closing());
        let left = start + HIDE_DELAY * 6;
        reveal.update(true, AWAY, left);
        assert!(!reveal.update(true, AWAY, left + HIDE_DELAY / 2));
        assert!(reveal.update(true, AWAY, left + HIDE_DELAY));
        assert!(!reveal.is_open() && !reveal.is_closing());
    }

    #[test]
    fn hold_keeps_it_open_and_disabling_closes_at_once() {
        let start = Instant::now();
        let mut reveal = EdgeReveal::default();
        reveal.update(true, AT_EDGE, start);
        let hold = EdgeProbe { hold: true, ..AWAY };
        reveal.update(true, hold, start);
        assert!(!reveal.update(true, hold, start + HIDE_DELAY * 3));
        assert!(reveal.is_open());
        assert!(reveal.update(false, OVER, start + HIDE_DELAY * 3));
        assert!(!reveal.is_open());
    }
}

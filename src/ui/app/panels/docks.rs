//! Measure the docked panels once for both hit testing and rendering.
use super::{
    dragged_edge, LayoutState, SidebarMode, LEFT_SIDEBAR_MAX, LEFT_SIDEBAR_MIN, RIGHT_SIDEBAR_MAX,
    RIGHT_SIDEBAR_MIN,
};
use crate::app::tab_preferences::TabLayout;
use eframe::egui;

#[derive(Clone, Copy, Debug)]
pub(super) struct Docks {
    pub sidebar: f32,
    pub tabs: f32,
    pub preview: f32,
    pub tabs_first: bool,
}

impl Docks {
    pub fn measure(
        width: f32,
        mode: SidebarMode,
        preview: bool,
        layout: &LayoutState,
        tabs: TabLayout,
        dual: bool,
    ) -> Self {
        let mut sizes = Self {
            sidebar: match mode {
                SidebarMode::Normal => layout
                    .sidebar_left_width
                    .clamp(LEFT_SIDEBAR_MIN, LEFT_SIDEBAR_MAX),
                SidebarMode::Compact => crate::ui::sidebar::COMPACT_WIDTH,
                SidebarMode::AutoHide => 0.0,
            },
            tabs: tabs.docked_width(),
            preview: if preview {
                layout
                    .sidebar_right_width
                    .clamp(RIGHT_SIDEBAR_MIN, RIGHT_SIDEBAR_MAX)
            } else {
                0.0
            },
            tabs_first: tabs.vertical && tabs.left_of_sidebar,
        };
        if tabs.vertical {
            // A temporary size constraint must never overwrite a preferred width.
            let files = (width * 0.32).min(if dual { 260.0 } else { 160.0 });
            let mut excess = sizes.sidebar + sizes.tabs + sizes.preview + files - width;
            let mut reduce = |size: &mut f32, min: f32| {
                let delta = excess.min(*size - min).max(0.0);
                *size -= delta;
                excess -= delta;
            };
            reduce(&mut sizes.preview, RIGHT_SIDEBAR_MIN);
            reduce(&mut sizes.sidebar, LEFT_SIDEBAR_MIN);
            reduce(&mut sizes.tabs, f32::from(TabLayout::MIN_WIDTH));
            // At high interface zoom even the combined minimums can exceed the window.
            reduce(&mut sizes.preview, 110.0);
            reduce(&mut sizes.sidebar, 76.0);
            reduce(&mut sizes.tabs, 102.0);
        }
        sizes
    }

    pub fn sidebar_offset(self) -> f32 {
        if self.tabs_first {
            self.tabs
        } else {
            0.0
        }
    }

    pub fn resize(
        self,
        ctx: &egui::Context,
        region: egui::Rect,
        mode: SidebarMode,
        layout: &mut LayoutState,
        tabs: &mut TabLayout,
    ) {
        if !region.is_positive() {
            return;
        }
        let left = region.left() + self.sidebar_offset();
        if mode == SidebarMode::Normal {
            if let Some(x) = dragged_edge(ctx, "left_sidebar_resize", region, left + self.sidebar) {
                layout.sidebar_left_width =
                    (x.min(region.right()) - left).clamp(LEFT_SIDEBAR_MIN, LEFT_SIDEBAR_MAX);
            }
        }
        if tabs.vertical && !tabs.compact {
            let start = region.left() + if self.tabs_first { 0.0 } else { self.sidebar };
            if let Some(x) = dragged_edge(ctx, "vertical_tabs_resize", region, start + self.tabs) {
                tabs.expanded_width =
                    ((x - start).round() as u16).clamp(TabLayout::MIN_WIDTH, TabLayout::MAX_WIDTH);
            }
        }
        let remaining = region.with_min_x(region.left() + self.sidebar + self.tabs);
        if self.preview > 0.0 && remaining.width() > RIGHT_SIDEBAR_MIN {
            let max_width = RIGHT_SIDEBAR_MAX.min(remaining.width());
            let edge = remaining.right() - self.preview.min(max_width);
            if let Some(x) = dragged_edge(ctx, "right_sidebar_resize", remaining, edge) {
                layout.sidebar_right_width =
                    (remaining.right() - x).clamp(RIGHT_SIDEBAR_MIN, max_width);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event};

    #[test]
    fn both_positions_leave_the_same_viewport_in_all_sidebar_modes() {
        let layout = LayoutState::default();
        for (mode, sidebar) in [
            (SidebarMode::Normal, 200.0),
            (SidebarMode::Compact, crate::ui::sidebar::COMPACT_WIDTH),
            (SidebarMode::AutoHide, 0.0),
        ] {
            for compact in [false, true] {
                for left_of_sidebar in [false, true] {
                    let tabs = TabLayout {
                        vertical: true,
                        compact,
                        left_of_sidebar,
                        ..Default::default()
                    };
                    for preview in [true, false] {
                        let docks = Docks::measure(1200.0, mode, preview, &layout, tabs, true);
                        assert_eq!(docks.sidebar, sidebar);
                        assert_eq!(docks.tabs, if compact { 46.0 } else { 184.0 });
                        assert_eq!(
                            docks.sidebar_offset(),
                            if left_of_sidebar { docks.tabs } else { 0.0 }
                        );
                        assert_eq!(docks.preview, if preview { 300.0 } else { 0.0 });
                        let narrow = Docks::measure(400.0, mode, preview, &layout, tabs, true);
                        assert!(400.0 - narrow.sidebar - narrow.tabs - narrow.preview >= 110.0);
                        assert_eq!(tabs.expanded_width, 184);
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_the_tab_divider_changes_only_the_expanded_width() {
        for mode in [
            SidebarMode::Normal,
            SidebarMode::Compact,
            SidebarMode::AutoHide,
        ] {
            for left_of_sidebar in [true, false] {
                let ctx = egui::Context::default();
                let mut tabs = TabLayout {
                    vertical: true,
                    left_of_sidebar,
                    ..Default::default()
                };
                let mut layout = LayoutState::default();
                let rect = egui::Rect::from_min_size(pos2(0.0, 80.0), vec2(1200.0, 540.0));
                let initial = Docks::measure(rect.width(), mode, true, &layout, tabs, false);
                let x = initial.tabs
                    + if left_of_sidebar {
                        0.0
                    } else {
                        initial.sidebar
                    };
                let origin = pos2(x, 190.0);
                let end = origin + vec2(60.0, 0.0);
                for events in [
                    vec![],
                    vec![Event::PointerMoved(origin)],
                    vec![super::super::tests::button(origin, true)],
                    vec![Event::PointerMoved(end)],
                    vec![super::super::tests::button(end, false)],
                ] {
                    let _ =
                        ctx.run_ui(
                            egui::RawInput {
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                Docks::measure(rect.width(), mode, true, &layout, tabs, false)
                                    .resize(ui.ctx(), rect, mode, &mut layout, &mut tabs);
                            },
                        );
                }
                assert_eq!(tabs.expanded_width, 244);
                assert_eq!(
                    (layout.sidebar_left_width, layout.sidebar_right_width),
                    (200.0, 300.0)
                );
            }
        }
    }
}

//! Auto-hidden sidebars: edge detection and the overlay they open in.

use super::{LEFT_SIDEBAR_MAX, LEFT_SIDEBAR_MIN, RIGHT_SIDEBAR_MAX, RIGHT_SIDEBAR_MIN};
use crate::app::sidebar_autohide::{EdgeProbe, HIDE_DELAY};
use crate::app::ImageViewerApp;
use eframe::egui;

/// Width of the window-edge strip that opens an auto-hidden sidebar.
const EDGE_TRIGGER_WIDTH: f32 = 4.0;

/// Where each auto-hidden sidebar is drawn this frame, if open.
#[derive(Clone, Copy, Default)]
pub(super) struct Overlays {
    pub left: Option<egui::Rect>,
    pub right: Option<egui::Rect>,
}

/// `region`: the space between the top bars and the status bar, where the
/// sidebars live.
pub(super) fn update(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    region: egui::Rect,
) -> Overlays {
    let left_rect = egui::Rect::from_min_size(
        region.min,
        egui::vec2(
            app.layout
                .sidebar_left_width
                .clamp(LEFT_SIDEBAR_MIN, LEFT_SIDEBAR_MAX),
            region.height(),
        ),
    );
    let right_rect = egui::Rect::from_min_max(
        egui::pos2(
            region.right()
                - app
                    .layout
                    .sidebar_right_width
                    .clamp(RIGHT_SIDEBAR_MIN, RIGHT_SIDEBAR_MAX),
            region.top(),
        ),
        region.max,
    );

    // Pointer outside the window counts as having left both sidebars.
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let hold = egui::Popup::is_any_open(ctx)
        || ctx.dragged_id().is_some()
        || app.sidebar_renaming.is_some()
        || app.sidebar_folder_rename.is_some();
    let probe = |rect: egui::Rect, at_edge: fn(egui::Pos2, egui::Rect) -> bool| EdgeProbe {
        at_edge: pointer
            .is_some_and(|pos| region.y_range().contains(pos.y) && at_edge(pos, region)),
        over_panel: pointer.is_some_and(|pos| rect.contains(pos)),
        hold,
    };
    let now = std::time::Instant::now();

    let left_enabled =
        app.explorer_preferences.sidebar_mode == crate::app::sidebar_mode::SidebarMode::AutoHide;
    let left_probe = probe(left_rect, |pos, region| {
        pos.x <= region.left() + EDGE_TRIGGER_WIDTH
    });
    if app
        .sidebar_reveal
        .left
        .update(left_enabled, left_probe, now)
    {
        if !app.sidebar_reveal.left.is_open() {
            app.cancel_sidebar_folder_rename();
        }
        ctx.request_repaint();
    }

    let right_enabled = app.explorer_preferences.autohide_preview_panel && !app.show_preview_panel;
    let right_probe = probe(right_rect, |pos, region| {
        pos.x >= region.right() - EDGE_TRIGGER_WIDTH
    });
    if app
        .sidebar_reveal
        .right
        .update(right_enabled, right_probe, now)
    {
        app.preview_panel_overlay_changed();
        ctx.request_repaint();
    }

    if app.sidebar_reveal.left.is_closing() || app.sidebar_reveal.right.is_closing() {
        ctx.request_repaint_after(HIDE_DELAY);
    }

    Overlays {
        left: app.left_sidebar_overlay_open().then_some(left_rect),
        right: app.preview_panel_overlay_open().then_some(right_rect),
    }
}

/// Window side an overlay sidebar opens from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlaySide {
    Left,
    Right,
}

/// Draws a sidebar over the content, filling `rect` with `frame`, with the
/// same separator line a docked panel draws on its inner edge.
pub(super) fn show_overlay<R>(
    ctx: &egui::Context,
    id: &str,
    side: OverlaySide,
    rect: egui::Rect,
    frame: egui::Frame,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(ctx, |ui| {
            let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
            let x = match side {
                OverlaySide::Left => rect.right() + 0.5 * stroke.width,
                OverlaySide::Right => rect.left() - 0.5 * stroke.width,
            };
            let margin = frame.inner_margin;
            let inner = rect.size()
                - egui::vec2(
                    f32::from(margin.left) + f32::from(margin.right),
                    f32::from(margin.top) + f32::from(margin.bottom),
                );
            let inner = frame
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.set_min_size(inner);
                    ui.set_max_size(inner);
                    // An Area clips to the whole window; rows that span the
                    // clip rect (tags, folder groups) must stop at the sidebar.
                    ui.set_clip_rect(ui.clip_rect().intersect(rect));
                    add_contents(ui)
                })
                .inner;
            ui.painter().vline(x, rect.y_range(), stroke);
            inner
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_contents_are_clipped_to_the_sidebar() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(240.0, 500.0));
        let mut clip = egui::Rect::NOTHING;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| {
                show_overlay(
                    ui.ctx(),
                    "overlay_clip_test",
                    OverlaySide::Left,
                    rect,
                    egui::Frame::new(),
                    |ui| {
                        clip = ui.clip_rect();
                    },
                );
            },
        );
        assert!(rect.contains_rect(clip), "{clip:?} exceeds {rect:?}");
    }

    #[test]
    fn overlay_draws_the_docked_separator_on_its_inner_edge() {
        let rect = egui::Rect::from_min_max(egui::pos2(200.0, 40.0), egui::pos2(440.0, 540.0));
        for (side, edge) in [
            (OverlaySide::Left, rect.right()),
            (OverlaySide::Right, rect.left()),
        ] {
            let ctx = egui::Context::default();
            // Areas fade in; compare the settled colors.
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            let mut stroke = egui::Stroke::NONE;
            let mut render = |ui: &mut egui::Ui| {
                stroke = ui.visuals().widgets.noninteractive.bg_stroke;
                show_overlay(
                    ui.ctx(),
                    "overlay_separator_test",
                    side,
                    rect,
                    egui::Frame::new(),
                    |_| {},
                );
            };
            // A new Area is only measured on its first frame.
            let _ = ctx.run_ui(egui::RawInput::default(), &mut render);
            let output = ctx.run_ui(egui::RawInput::default(), &mut render);
            let found = output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::LineSegment {
                    points,
                    stroke: line,
                } => {
                    points[0].x == points[1].x
                        && (points[0].x - edge).abs() <= stroke.width
                        && line.width == stroke.width
                        && line.color == stroke.color
                }
                _ => false,
            });
            assert!(found, "{side:?}");
        }
    }
}

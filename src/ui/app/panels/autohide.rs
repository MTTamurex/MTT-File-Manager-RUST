//! Auto-hidden sidebars: edge detection and the overlay they open in.

use super::{LEFT_SIDEBAR_MAX, LEFT_SIDEBAR_MIN, RIGHT_SIDEBAR_MAX, RIGHT_SIDEBAR_MIN};
use crate::app::sidebar_autohide::{EdgeProbe, HIDE_DELAY};
use crate::app::ImageViewerApp;
use crate::infrastructure::windows::window_subclass::{track_resize_edges, ResizeEdgeHover};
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
    sidebar_offset: f32,
) -> Overlays {
    let left_rect = egui::Rect::from_min_size(
        region.min + egui::vec2(sidebar_offset, 0.0),
        egui::vec2(
            app.layout
                .sidebar_left_width
                .clamp(LEFT_SIDEBAR_MIN, LEFT_SIDEBAR_MAX),
            region.height(),
        ),
    )
    .intersect(region);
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

    let left_enabled =
        app.explorer_preferences.sidebar_mode == crate::app::sidebar_mode::SidebarMode::AutoHide;
    let right_enabled = app.explorer_preferences.autohide_preview_panel && !app.show_preview_panel;
    let border = track_resize_edges(left_enabled || right_enabled);
    let pointer = panel_pointer(ctx, region, border);
    let hold = egui::Popup::is_any_open(ctx)
        || ctx.dragged_id().is_some()
        || app.sidebar_renaming.is_some()
        || app.sidebar_folder_rename.is_some();
    let edge = triggered_edge(
        pointer,
        region,
        app.navigation_state.show_settings_window
            || egui::Popup::is_any_open(ctx)
            || app.tab_dialog.is_some(),
    );
    let probe = |rect: egui::Rect, side: OverlaySide| EdgeProbe {
        at_edge: edge == Some(side),
        over_panel: pointer.is_some_and(|pos| rect.contains(pos)),
        hold,
    };
    let now = std::time::Instant::now();

    let left_probe = probe(left_rect, OverlaySide::Left);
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

    let right_probe = probe(right_rect, OverlaySide::Right);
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
    Tabs,
}

fn panel_pointer(
    ctx: &egui::Context,
    region: egui::Rect,
    border: Option<ResizeEdgeHover>,
) -> Option<egui::Pos2> {
    // Only the auto-hide probes treat the native resize strip as the window edge.
    let (x, y_px) = match border {
        Some(ResizeEdgeHover::Left(y)) => (region.left(), y),
        Some(ResizeEdgeHover::Right(y)) => (region.right(), y),
        None => return ctx.pointer_hover_pos(),
    };
    Some(egui::pos2(x, y_px as f32 / ctx.pixels_per_point()))
}

fn triggered_edge(
    pointer: Option<egui::Pos2>,
    region: egui::Rect,
    settings_open: bool,
) -> Option<OverlaySide> {
    let pos = pointer?;
    // A newly opened overlay would take clicks from the settings backdrop.
    if settings_open || !region.contains(pos) {
        return None;
    }
    if pos.x <= region.left() + EDGE_TRIGGER_WIDTH {
        Some(OverlaySide::Left)
    } else if pos.x >= region.right() - EDGE_TRIGGER_WIDTH {
        Some(OverlaySide::Right)
    } else {
        None
    }
}

/// Draws a sidebar over the content, filling `rect` with `frame`, with the
/// same separator line a docked panel draws on its inner edge.
pub(super) fn show_overlay<R>(
    root_ui: &egui::Ui,
    id: &str,
    side: OverlaySide,
    rect: egui::Rect,
    frame: egui::Frame,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .fade_in(side != OverlaySide::Tabs)
        .default_size(rect.size())
        .enabled(root_ui.is_enabled())
        .fixed_pos(rect.min)
        .constrain(false)
        .show(root_ui.ctx(), |ui| {
            if side == OverlaySide::Tabs && ui.is_sizing_pass() {
                // Avoid one blank frame when replacing the compact panel for the first time.
                ui.ctx().request_discard("measure the tab overlay");
            }
            // Areas do not inherit the parent panel's disabled appearance.
            if !root_ui.is_enabled() {
                ui.set_opacity(root_ui.opacity());
            }
            let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
            let x = match side {
                OverlaySide::Left | OverlaySide::Tabs => rect.right() + 0.5 * stroke.width,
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
    fn settings_backdrop_keeps_clicks_at_the_newly_exposed_edge() {
        check_settings_backdrop(false);
        check_settings_backdrop(true);
    }

    fn check_settings_backdrop(already_open: bool) {
        use crate::ui::components::settings_window::{
            disable_background, render_settings_backdrop,
        };

        let ctx = egui::Context::default();
        let region = egui::Rect::from_min_max(egui::pos2(0.0, 82.0), egui::pos2(800.0, 550.0));
        let pos = egui::pos2(2.0, 100.0);
        let mut closed = false;
        let mut overlay = None;
        for frame in 0..7 {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::PointerMoved(pos));
            if frame >= 5 {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    pressed: frame == 5,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run_ui(input, |ui| {
                let settings_open = !already_open || frame >= 2;
                let pending = settings_open.then(|| disable_background(ui));
                if settings_open {
                    closed |= render_settings_backdrop(ui.ctx());
                }
                overlay = overlay.or(triggered_edge(
                    panel_pointer(ui.ctx(), region, None),
                    region,
                    settings_open,
                ));
                if let Some(side) = overlay {
                    let rect = region.split_left_right_at_x(200.0).0;
                    show_overlay(ui, "sidebar", side, rect, egui::Frame::NONE, |ui| {
                        let row = ui.interact(rect, ui.id().with("row"), egui::Sense::click());
                        if settings_open {
                            assert!(!row.enabled());
                        }
                        assert!(!row.clicked());
                    });
                }
                if let Some(input) = pending {
                    input.restore(ui.ctx());
                }
            });
        }
        assert_eq!(overlay.is_some(), already_open);
        assert!(closed);
    }

    #[test]
    fn resize_borders_trigger_only_the_corresponding_visible_panel_without_client_hover() {
        let ctx = egui::Context::default();
        let region = egui::Rect::from_min_max(egui::pos2(0.0, 82.0), egui::pos2(800.0, 550.0));
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.0);
        input.events.push(egui::Event::PointerGone);
        let _ = ctx.run_ui(input, |_| {
            for (border, expected) in [
                (ResizeEdgeHover::Left(600), Some(OverlaySide::Left)),
                (ResizeEdgeHover::Right(600), Some(OverlaySide::Right)),
                (ResizeEdgeHover::Left(140), None),
                (ResizeEdgeHover::Right(1120), None),
            ] {
                let pos = panel_pointer(&ctx, region, Some(border));
                assert_eq!(triggered_edge(pos, region, false), expected);
                assert_eq!(triggered_edge(pos, region, true), None);
            }
            assert_eq!(panel_pointer(&ctx, region, None), None);
        });
    }

    #[test]
    fn only_visible_panel_edges_trigger_an_overlay() {
        let bottom = egui::pos2(800.0, 550.0);
        let with_bar = egui::Rect::from_min_max(egui::pos2(0.0, 128.0), bottom);
        let without_bar = egui::Rect::from_min_max(egui::pos2(0.0, 82.0), bottom);
        for (x, side) in [(2.0, OverlaySide::Left), (798.0, OverlaySide::Right)] {
            let pos = Some(egui::pos2(x, 100.0));
            assert_eq!(triggered_edge(pos, with_bar, false), None);
            assert_eq!(triggered_edge(pos, without_bar, true), None);
            assert_eq!(triggered_edge(pos, without_bar, false), Some(side));
        }
        for x in [-1.0, 801.0] {
            let pos = Some(egui::pos2(x, 100.0));
            assert_eq!(triggered_edge(pos, without_bar, false), None);
        }
    }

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
                    ui,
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
                    ui,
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

use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::domain::icon_area::{IconArea, IconAreas};
use crate::domain::icon_pack::{IconPack, IconStyle};
use egui::{accesskit, pos2, vec2, Event, Modifiers, RawInput, Rect};

mod interruptions;
mod keyboard;

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    ctx
}

#[test]
fn close_mark_is_centered_on_the_theme_highlight_at_each_scale() {
    let mut areas = IconAreas::NONE;
    areas.set(IconArea::Buttons, true);
    for pack in IconPack::ALL {
        let ctx = context();
        let style = IconStyle {
            pack,
            ..Default::default()
        };
        crate::ui::icon_pack::remember(&ctx, style, areas);
        check_close_mark(&ctx, pack);
    }
}

fn check_close_mark(ctx: &egui::Context, pack: IconPack) {
    let rect = Rect::from_min_size(pos2(36.25, 10.5), vec2(32.0, 28.0));
    let draw = |ui: &mut egui::Ui| {
        close_button(ui, rect);
    };
    for (mode, scale) in [
        (ThemeMode::Light, 1.0),
        (ThemeMode::Dark, 1.25),
        (ThemeMode::DarkDeep, 1.5),
        (ThemeMode::GitHubDark, 1.75),
        (ThemeMode::SoftGraphite, 1.25),
        (ThemeMode::WarmIvory, 1.5),
        (ThemeMode::Light, 2.0),
    ] {
        theme::apply_theme_visuals(ctx, mode);
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        let _ = ctx.run_ui(input.clone(), draw);
        input.events.push(Event::PointerMoved(rect.center()));
        let output = ctx.run_ui(input, draw);
        let colors = theme::settings_colors(ctx);
        let uses_texture = output
            .shapes
            .iter()
            .any(|shape| shape.shape.texture_id() != egui::TextureId::default());
        assert_eq!(uses_texture, pack.is_custom(), "{pack:?} at {scale}");
        let highlight = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(bg) if bg.fill == colors.control_hover => Some(bg.rect),
                _ => None,
            })
            .expect("themed hover background");

        // Check the rendered glyph or SVG quad after pixel snapping.
        let mut mark = Rect::NOTHING;
        for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                for vertex in &mesh.vertices {
                    if vertex.color == colors.accent {
                        mark.extend_with(vertex.pos);
                    }
                }
            }
        }
        assert!(mark.is_positive(), "missing accent-colored X at {scale}");
        let offset = (mark.center() - highlight.center()).abs() * scale;
        assert!(
            offset.max_elem() <= 0.501,
            "{pack:?} at {scale}: {offset:?}"
        );
    }
}

fn header_frames(
    ctx: &egui::Context,
) -> impl FnMut(f32, Vec<Event>) -> (egui::FullOutput, bool) + '_ {
    let mut icons = SvgIconManager::new();
    move |width, events| {
        let mut keep_open = true;
        let input = RawInput {
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            ui.set_width(width);
            render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
        });
        (output, keep_open)
    }
}

fn close_node(output: &egui::FullOutput) -> &(accesskit::NodeId, accesskit::Node) {
    let tree = output.platform_output.accesskit_update.as_ref().unwrap();
    let label = t!("settings.close");
    tree.nodes
        .iter()
        .find(|(_, node)| {
            node.role() == accesskit::Role::Button && node.label() == Some(label.as_ref())
        })
        .expect("accessible close button")
}

fn accessible_click(id: accesskit::NodeId) -> Event {
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target_tree: accesskit::TreeId::ROOT,
        target_node: id,
        data: None,
    })
}

fn reported_close(output: &egui::FullOutput) -> bool {
    output.platform_output.events.iter().any(|event| {
        matches!(event, egui::output::OutputEvent::Clicked(info)
            if info.label.as_deref() == Some(t!("settings.close").as_ref()))
    })
}

#[test]
fn narrow_header_keeps_the_close_button_clear() {
    for width in [320.0, 120.0, 72.0, 40.0, 28.0, 24.0, 18.0] {
        let ctx = context();
        ctx.enable_accesskit();
        let mut frame = header_frames(&ctx);
        let (output, _) = frame(width, vec![]);
        let controls = ctx.interactive_rects_last_pass();
        assert_eq!(controls.len(), 1);
        let close = controls[0];
        let (id, node) = close_node(&output);
        let bounds = node.bounds().unwrap();
        assert_eq!(bounds.x0, f64::from(close.left()), "width {width}");
        assert_eq!(bounds.x1, f64::from(close.right()), "width {width}");
        assert_eq!(bounds.y0, f64::from(close.top()), "width {width}");
        assert_eq!(bounds.y1, f64::from(close.bottom()), "width {width}");
        assert!(
            close.left() >= 0.0 && close.right() <= width,
            "{width}: {close:?}"
        );
        let overlapping = output.shapes.iter().filter(|s| {
            let bounds = s.shape.visual_bounding_rect().intersect(s.clip_rect);
            bounds.is_positive() && bounds.intersects(close)
        });
        assert_eq!(
            overlapping.count(),
            1,
            "only the X should occupy the button at {width}"
        );
        let (hovered, _) = frame(width, vec![Event::PointerMoved(close.center())]);
        let fill = theme::settings_colors(&ctx).control_hover;
        let highlight = hovered.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(bg) if bg.fill == fill => Some(bg.rect.intersect(s.clip_rect)),
            _ => None,
        });
        let highlight = highlight.expect("visible close highlight");
        assert_eq!(highlight, close, "highlight at width {width}");
        let (_, keep_open) = frame(width, vec![accessible_click(*id)]);
        assert!(!keep_open, "accessible click at width {width}");
    }
}

#[test]
fn close_feedback_stays_inside_the_current_button() {
    let ctx = context();
    ctx.global_style_mut(|style| {
        style.animation_time = 0.0;
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let mut frame = header_frames(&ctx);
    frame(320.0, vec![]);
    let close = ctx.interactive_rects_last_pass()[0];
    let hand = egui::CursorIcon::PointingHand;
    let fill = theme::settings_colors(&ctx).control_hover;
    for (width, pos, inside) in [
        (320.0, close.left_center() + vec2(1.0, 0.0), true),
        (320.0, close.left_center() - vec2(1.0, 0.0), false),
        (320.0, close.center(), true),
        (200.0, close.center(), false),
    ] {
        let (output, _) = frame(width, vec![Event::PointerMoved(pos)]);
        assert_eq!(
            output.platform_output.cursor_icon == hand,
            inside,
            "{pos:?}"
        );
        let highlighted = output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Rect(bg) if bg.fill == fill));
        assert_eq!(highlighted, inside, "{pos:?}");
        if !inside {
            assert!(!output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(text) if text.galley.text() == t!("settings.close"))
            }));
        }
    }
}

#[test]
fn a_child_modal_blocks_accessible_close_until_dismissed() {
    let ctx = context();
    ctx.enable_accesskit();
    let mut icons = SvgIconManager::new();
    let mut frame = |modal, events| {
        let mut keep_open = true;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            super::super::render_settings_backdrop(ui.ctx());
            super::super::geometry::window(ui.ctx(), None).show(ui.ctx(), |ui| {
                render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
                if modal {
                    egui::Modal::new(egui::Id::new("test_creation")).show(ui.ctx(), |ui| {
                        ui.label("Create item");
                    });
                }
            });
        });
        (output, keep_open)
    };
    frame(false, vec![]);
    let (open, _) = frame(false, vec![]);
    let id = close_node(&open).0;
    frame(true, vec![]);
    frame(true, vec![]);
    let (covered, keep_open) = frame(true, vec![accessible_click(id)]);
    assert!(keep_open, "the child dialog owns input");
    assert!(close_node(&covered).1.is_disabled());
    frame(false, vec![]);
    let (_, keep_open) = frame(false, vec![accessible_click(id)]);
    assert!(!keep_open, "click is available again after dismissal");
}

#[test]
fn close_tooltip_uses_the_localized_label_outside_the_button() {
    let ctx = context();
    ctx.global_style_mut(|style| {
        style.animation_time = 0.0;
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let rect = Rect::from_min_size(pos2(100.0, 10.0), vec2(32.0, 28.0));
    let mut visible = false;
    for frame in 0..5 {
        let input = RawInput {
            events: vec![Event::PointerMoved(rect.center())],
            time: Some(f64::from(frame)),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            close_button(ui, rect);
        });
        visible = output.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Text(text) if text.galley.text() == t!("settings.close")
                && s.clip_rect.contains_rect(text.visual_bounding_rect()))
        });
    }
    assert!(visible);
}

fn button(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn close_uses_the_release_position_and_the_current_button_bounds() {
    let ctx = context();
    let mut frame = header_frames(&ctx);
    frame(320.0, vec![]);
    let pos = ctx.interactive_rects_last_pass()[0].center();
    let (_, held) = frame(320.0, vec![Event::PointerMoved(pos), button(pos, true)]);
    assert!(held);
    let (output, keep_open) = frame(200.0, vec![button(pos, false)]);
    assert!(keep_open, "the button moved before release");
    assert!(!reported_close(&output), "canceled click was announced");

    let new_pos = ctx.interactive_rects_last_pass()[0].center();
    frame(
        200.0,
        vec![Event::PointerMoved(new_pos), button(new_pos, true)],
    );
    let (output, keep_open) = frame(
        200.0,
        vec![button(new_pos, false), Event::PointerMoved(pos)],
    );
    assert!(!keep_open, "the pointer moved after release");
    assert!(reported_close(&output));
}

#[test]
fn moving_onto_close_after_pressing_the_header_is_not_a_click() {
    for same_frame in [true, false] {
        let ctx = context();
        let mut frame = header_frames(&ctx);
        frame(320.0, vec![]);
        let edge = ctx.interactive_rects_last_pass()[0].left_center();
        let start = edge - vec2(1.0, 0.0);
        let end = edge + vec2(1.0, 0.0);
        let mut events = vec![Event::PointerMoved(start), button(start, true)];
        if !same_frame {
            frame(320.0, std::mem::take(&mut events));
        }
        events.extend([Event::PointerMoved(end), button(end, false)]);
        assert!(frame(320.0, events).1, "same frame: {same_frame}");
        assert!(!frame(320.0, vec![button(end, true), button(end, false)]).1);
    }
}

#[test]
fn dragging_the_close_button_does_not_move_or_close_the_window() {
    let ctx = context();
    let mut icons = SvgIconManager::new();
    let mut frame = |events| {
        let mut keep_open = true;
        let mut rect = Rect::NOTHING;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            rect = super::super::geometry::window(ui.ctx(), None)
                .frame(egui::Frame::new())
                .show(ui.ctx(), |ui| {
                    render_settings_title_bar(ui, &mut icons, true, &mut keep_open);
                    ui.allocate_space(ui.available_size());
                })
                .unwrap()
                .response
                .rect;
        });
        (rect, keep_open)
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    let (window, _) = frame(vec![]);
    let pos = window.right_top() + vec2(-28.0, TITLE_BAR_HEIGHT * 0.5);
    frame(vec![Event::PointerMoved(pos)]);
    frame(vec![button(pos, true)]);
    let end = pos - vec2(60.0, 0.0);
    frame(vec![Event::PointerMoved(end)]);
    assert_eq!(frame(vec![button(end, false)]), (window, true));
    frame(vec![Event::PointerMoved(pos), button(pos, true)]);
    assert_eq!(frame(vec![button(pos, false)]), (window, false));
}

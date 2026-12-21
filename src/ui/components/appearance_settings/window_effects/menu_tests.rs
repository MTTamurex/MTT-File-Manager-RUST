use super::*;
use crate::ui::{fonts, theme};
use egui::{vec2, Event, Pos2, Rect};

fn render_menu(ui: &mut egui::Ui, open: bool) -> Rect {
    let id = ui
        .make_persistent_id(egui::IdSalt::new("window_effect"))
        .with("popup");
    if open {
        egui::Popup::open_id(ui.ctx(), id);
    }
    let mut prefs = WindowEffects::default();
    controls(ui, &mut prefs);
    ui.ctx().read_response(id).unwrap().rect
}

fn has_scrollbar(output: &egui::FullOutput) -> bool {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
}

fn visible_rows(output: &egui::FullOutput, popup: Rect) -> impl Iterator<Item = (&str, Rect)> {
    output.shapes.iter().filter_map(move |entry| {
        let egui::Shape::Text(text) = &entry.shape else {
            return None;
        };
        let row = Rect::from_min_size(text.pos, text.galley.size());
        popup
            .intersect(entry.clip_rect)
            .contains_rect(row)
            .then_some((text.galley.text(), row))
    })
}

#[test]
fn effect_menu_scrolls_to_the_last_choice_when_space_is_limited() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    theme::apply_scroll_style(&ctx);
    let mut popup = Rect::NOTHING;
    for frame in 0..24 {
        let small = frame < 16;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(380., if small { 110. } else { 500. }));
        let mut events = Vec::new();
        if small && frame > 4 {
            events.push(Event::PointerMoved(popup.center()));
            events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: vec2(0., -60.),
                modifiers: egui::Modifiers::NONE,
            });
        }
        let input = egui::RawInput {
            screen_rect: Some(screen),
            predicted_dt: 0.1,
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| popup = render_menu(ui, frame == 0));
        if frame == 4 || frame == 15 {
            assert!(screen.contains_rect(popup), "{popup:?}");
            assert!(has_scrollbar(&output));
            let glass = t!("settings.window_effect_glass");
            let last_visible = visible_rows(&output, popup).any(|(text, _)| text == glass);
            assert_eq!(last_visible, frame == 15);
        }
        if frame >= 20 {
            assert!(!has_scrollbar(&output));
            assert_eq!(visible_rows(&output, popup).count(), 6);
        }
    }
}

#[test]
fn effect_menu_fits_all_six_rows_after_font_and_display_changes() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    theme::apply_theme_visuals(&ctx, crate::app::navigation_state::ThemeMode::Dark);
    let mut pointer = Pos2::ZERO;
    for (dpi, scale) in [
        (2., 1.),
        (2., 1.05),
        (1.25, 1.2),
        (1.5, 1.5),
        (1.75, 1.),
        (1., 1.),
    ] {
        let mut fonts = egui::FontDefinitions::default();
        fonts::install_system_fonts(&mut fonts);
        fonts::sizing::apply(&mut fonts, scale);
        ctx.set_fonts(fonts);
        let mut previous = None;
        for frame in 0..12 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                predicted_dt: 0.1,
                events: vec![Event::PointerMoved(pointer)],
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(dpi);
            let mut rect = Rect::NOTHING;
            let output = ctx.run_ui(input, |ui| {
                ui.add_space(460.25);
                rect = render_menu(ui, frame == 0);
            });
            pointer = if frame % 2 == 0 {
                rect.right_center() - vec2(9., 0.)
            } else {
                rect.center()
            };
            if frame >= 4 {
                assert!(
                    !has_scrollbar(&output),
                    "unnecessary scrollbar: dpi={dpi} text={scale}"
                );
                let rows: Vec<_> = visible_rows(&output, rect).map(|(_, row)| row).collect();
                let geometry = (rect, rows);
                assert_eq!(geometry.1.len(), 6, "dpi={dpi} text={scale} {geometry:?}");
                if let Some(last) = &previous {
                    assert_eq!(last, &geometry, "menu moved at {dpi} {scale}");
                }
                previous = Some(geometry);
            }
        }
    }
}

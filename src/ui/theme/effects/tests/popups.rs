use super::*;
use crate::ui::{
    components::settings_ui::SettingsIcon, context_menu, svg_icons::SvgIconManager, video_overlay,
    views::file_tooltip,
};
use eframe::egui_wgpu::DESTINATION_OUT;
use egui::{epaint::RectShape, pos2, Shape};

fn render(ctx: &egui::Context, mut show: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    // Settle the sizing pass and fade-in, including nested menus.
    let input = egui::RawInput {
        events: vec![egui::Event::PointerMoved(pos2(80., 60.))],
        predicted_dt: 0.25,
        ..Default::default()
    };
    for _ in 0..3 {
        let _ = ctx.run_ui(input.clone(), &mut show);
    }
    ctx.run_ui(input, show)
}

fn frames(output: &egui::FullOutput) -> Vec<&RectShape> {
    output
        .shapes
        .iter()
        .filter_map(|entry| {
            let Shape::Vec(parts) = &entry.shape else {
                return None;
            };
            let parts = match parts.as_slice() {
                [Shape::Rect(shadow), Shape::Vec(frame)] if shadow.blur_width > 0. => frame,
                _ => parts,
            };
            match parts.as_slice() {
                [Shape::Rect(mask), Shape::Rect(frame), ..]
                    if mask.fill_texture_id() == DESTINATION_OUT =>
                {
                    assert_eq!(mask.rect, frame.rect);
                    assert_eq!(mask.corner_radius, frame.corner_radius);
                    assert!(mask.fill.is_opaque());
                    assert!(!frame.fill.is_opaque());
                    Some(frame)
                }
                _ => None,
            }
        })
        .collect()
}

#[test]
fn file_menu_and_hovered_submenu_both_reveal_the_material_even_over_video() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    let mut menu = context_menu::ContextMenuState::new();
    menu.open(pos2(40., 40.), None, Vec::new(), true);
    menu.items.push(
        context_menu::ContextMenuItem::new(1, "Sort")
            .with_subitems(vec![context_menu::ContextMenuItem::new(2, "Name")]),
    );
    menu.partition_items();
    let mut icons = SvgIconManager::new();
    for kind in [
        Effect::Transparent,
        Effect::Acrylic,
        Effect::Mica,
        Effect::MicaAlt,
        Effect::Glass,
    ] {
        simulate(&ctx, kind, 60);
        for video in [false, true] {
            let output = render(&ctx, |ui| {
                video_overlay::begin_frame(ui.ctx());
                if video {
                    video_overlay::set_video_rect(ui.ctx(), ui.max_rect());
                }
                context_menu::render_context_menu(ui.ctx(), &mut menu, &mut icons);
                video_overlay::finish_frame(ui.ctx());
            });
            let backgrounds = frames(&output);
            assert_eq!(backgrounds.len(), 2, "{kind:?}, video={video}");
            assert_eq!(backgrounds[0].fill, backgrounds[1].fill);
            let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            let masks = jobs.iter().filter(|job| {
                matches!(&job.primitive, egui::epaint::Primitive::Mesh(mesh)
                    if mesh.texture_id == DESTINATION_OUT
                        && mesh.vertices.iter().all(|v| v.uv == egui::epaint::WHITE_UV))
            });
            assert_eq!(masks.count(), 2);
        }
    }
}

#[test]
fn default_context_menu_and_tooltip_follow_live_settings_without_tinting_other_areas() {
    let ctx = egui::Context::default();
    for apply in [theme::apply_theme_visuals, theme::apply_viewer_visuals] {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::WarmIvory] {
            apply(&ctx, mode);
            let mut last_alpha = 255;
            for (kind, strength) in [
                (Effect::Glass, 0),
                (Effect::Glass, 50),
                (Effect::Glass, 100),
                (Effect::Off, 100),
            ] {
                simulate(&ctx, kind, strength);
                let output = render(&ctx, |ui| {
                    let response = ui.button("Item");
                    egui::Popup::context_menu(&response)
                        .open(true)
                        .at_position(pos2(50., 90.))
                        .show(|ui| ui.label("Menu"));
                    egui::Tooltip::for_widget(&response).show(|ui| ui.label("Hint"));
                    egui::Area::new("other".into())
                        .order(egui::Order::Foreground)
                        .fixed_pos(pos2(300., 90.))
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| ui.label("Other"));
                        });
                });
                let backgrounds = frames(&output);
                if strength == 0 || kind == Effect::Off {
                    assert!(backgrounds.is_empty());
                } else {
                    assert_eq!(backgrounds.len(), 2);
                    assert_eq!(backgrounds[0].fill, backgrounds[1].fill);
                    assert!(backgrounds[0].fill.a() < last_alpha);
                    last_alpha = backgrounds[0].fill.a();
                }
                assert!(ctx.global_style().visuals.window_fill.is_opaque());
            }
        }
    }
}

#[test]
fn right_click_replaces_the_hover_hint_with_a_tinted_menu_at_double_dpi() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    simulate(&ctx, Effect::Acrylic, 35);
    let pos = pos2(80., 60.);
    let frame = |events| {
        let mut input = egui::RawInput {
            events,
            predicted_dt: 0.25,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.);
        ctx.run_ui(input, |ui| {
            ui.allocate_response(egui::vec2(180., 90.), egui::Sense::click())
                .on_hover_text("Hint")
                .context_menu(|ui| {
                    let _ = ui.button("Menu");
                });
        })
    };
    let check_popup = |expected: &str| {
        // Allow the hover delay and the popup's fade-in to finish.
        for _ in 0..4 {
            let _ = frame(vec![]);
        }
        let output = frame(vec![]);
        assert_eq!(output.pixels_per_point, 2.);
        let labels = output.shapes.iter().filter_map(|entry| match &entry.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        });
        assert!(labels.eq([expected]));
        assert_eq!(frames(&output).len(), 1, "{expected}");
    };
    let _ = frame(vec![]);
    let _ = frame(vec![egui::Event::PointerMoved(pos)]);
    check_popup("Hint");
    for pressed in [true, false] {
        let _ = frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    check_popup("Menu");
}

#[test]
fn file_card_keeps_the_thumbnail_and_text_at_their_original_opacity() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::SoftGraphite);
    let image = ctx.load_texture(
        "preview",
        egui::ColorImage::filled([32, 32], Color32::RED),
        Default::default(),
    );
    let card = file_tooltip::HoverCard {
        name: "file.png".into(),
        icon: Some(&image),
        fallback_icon: SettingsIcon::Folder,
        kind: "PNG".into(),
        size: None,
        thumbnail: Some(&image),
        location: None,
        rows: vec![],
        tags: vec![],
    };
    let show = |ui: &mut egui::Ui| file_tooltip::show(ui, "owner".into(), &card);
    let original = render(&ctx, show);
    simulate(&ctx, Effect::Glass, 75);
    let glass = render(&ctx, show);
    assert_eq!(frames(&glass).len(), 1);
    assert_eq!(
        glass
            .shapes
            .iter()
            .filter(|s| s.shape.texture_id() == image.id())
            .count(),
        2
    );
    assert!(glass
        .shapes
        .iter()
        .any(|s| matches!(s.shape, Shape::Text(_))));
    assert_eq!(original.shapes[1..], glass.shapes[1..]);
}

use super::*;
use crate::ui::{
    components::settings_ui::SettingsIcon, context_menu, svg_icons::SvgIconManager, video_overlay,
    views::file_tooltip,
};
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

fn translucent_frames(output: &egui::FullOutput) -> Vec<&RectShape> {
    output
        .shapes
        .iter()
        .filter_map(|entry| {
            let Shape::Vec(parts) = &entry.shape else {
                return None;
            };
            let [Shape::Rect(shadow), body] = parts.as_slice() else {
                return None;
            };
            if shadow.blur_width == 0. {
                return None;
            }
            let frame = match body {
                Shape::Rect(frame) => frame,
                Shape::Vec(layers) => {
                    let [Shape::Rect(frame), Shape::Mesh(_)] = layers.as_slice() else {
                        panic!("only the glass reflection may accompany the frame");
                    };
                    frame
                }
                _ => return None,
            };
            assert!(frame.brush.is_none());
            (0 < frame.fill.a() && !frame.fill.is_opaque()).then_some(frame)
        })
        .collect()
}

#[test]
fn file_menu_and_hovered_submenu_blend_over_the_thumbnail_and_keep_video_cutouts() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    let thumbnail = ctx.load_texture(
        "thumbnail",
        egui::ColorImage::filled([16, 16], Color32::RED),
        Default::default(),
    );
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
            let mut overlays = Vec::new();
            let output = render(&ctx, |ui| {
                video_overlay::begin_frame(ui.ctx());
                if video {
                    video_overlay::set_video_rect(ui, ui.max_rect());
                }
                ui.painter().image(
                    thumbnail.id(),
                    egui::Rect::from_min_max(pos2(0., 0.), pos2(600., 160.)),
                    egui::Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    Color32::WHITE,
                );
                context_menu::render_context_menu(ui.ctx(), &mut menu, &mut icons);
                overlays = video_overlay::current_rects(ui.ctx(), None, None);
            });
            let backgrounds = translucent_frames(&output);
            assert_eq!(backgrounds.len(), 2, "{kind:?}, video={video}");
            assert_eq!(backgrounds[0].fill, backgrounds[1].fill);
            assert_eq!(overlays.len(), if video { 2 } else { 0 });
            if video {
                for background in backgrounds {
                    assert!(overlays.iter().any(|cut| cut.rect == background.rect));
                }
            }
            let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            let mut textures = jobs.iter().map(|job| match &job.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.texture_id,
                _ => panic!("unexpected paint callback"),
            });
            assert_eq!(textures.next(), Some(thumbnail.id()));
            assert!(textures.all(|id| id == egui::TextureId::default()));
        }
    }
}

#[test]
fn docked_video_leaves_room_for_builtin_menus_and_hints_until_they_close() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    let video = egui::Rect::from_min_max(pos2(40., 40.), pos2(360., 260.));
    for kind in [Effect::MicaAlt, Effect::Glass, Effect::Off] {
        simulate(&ctx, kind, 85);
        let mut cutouts = Vec::new();
        let output = render(&ctx, |ui| {
            video_overlay::begin_frame(&ctx);
            let owner = ui.button("Item");
            let frame = egui::Frame::popup(ui.style()).corner_radius(5);
            egui::Popup::context_menu(&owner)
                .open(true)
                .at_position(pos2(60., 70.))
                .frame(frame)
                .show(|ui| ui.label("Menu"));
            let mut tip = egui::Tooltip::for_widget(&owner);
            tip.popup = tip.popup.at_position(pos2(90., 150.));
            tip.show(|ui| ui.label("Hint"));
            egui::Area::new(egui::Id::new("drag"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos2(210., 110.))
                .show(&ctx, |ui| frame.show(ui, |ui| ui.label("Drag")));
            // The toolbars are drawn before the preview's location is known.
            video_overlay::set_video_rect(ui, video);
            cutouts = video_overlay::current_rects(&ctx, None, None);
        });
        assert_eq!(cutouts.len(), 2, "{kind:?}");
        for (text, radius) in [("Menu", 5.), ("Hint", 8.)] {
            let point = output.shapes.iter().find_map(|entry| match &entry.shape {
                Shape::Text(label) if label.galley.text() == text => Some(label.pos),
                _ => None,
            });
            let point = point.unwrap();
            assert!(cutouts
                .iter()
                .any(|cut| cut.rect.contains(point) && cut.corner_radius == radius));
        }
        assert_eq!(
            translucent_frames(&output).len(),
            if kind == Effect::Off { 0 } else { 2 }
        );
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            video_overlay::begin_frame(&ctx);
            video_overlay::set_video_rect(ui, video);
            assert!(video_overlay::current_rects(&ctx, None, None).is_empty());
        });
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
                    for order in [egui::Order::Foreground, egui::Order::Tooltip] {
                        egui::Area::new(egui::Id::new(("other", order)))
                            .order(order)
                            .fixed_pos(pos2(300., 90.))
                            .show(ui.ctx(), |ui| {
                                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label("Other"));
                            });
                    }
                });
                let backgrounds = translucent_frames(&output);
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
fn viewer_search_panel_tints_only_its_frame() {
    let ctx = egui::Context::default();
    theme::apply_viewer_visuals(&ctx, ThemeMode::DarkDeep);
    let panel = ctx.global_style().visuals.panel_fill;
    for kind in [Effect::Mica, Effect::Off] {
        simulate(&ctx, kind, 100);
        let output = render(&ctx, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                crate::document_viewer::search_panel(&ctx, "search", ui.max_rect(), None, |ui| {
                    ui.label("Search");
                });
            });
        });
        let fill = overlay(&ctx, theme::settings_colors(&ctx).card);
        assert!(output.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Vec(parts)
                if matches!(parts.last(), Some(Shape::Rect(rect)) if rect.fill == fill))
        }));
        assert!(output.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(rect) if rect.fill == panel && rect.fill.is_opaque())
        }));
        assert_eq!(
            translucent_frames(&output).len(),
            usize::from(kind != Effect::Off)
        );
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
        assert_eq!(translucent_frames(&output).len(), 1, "{expected}");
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
    assert_eq!(translucent_frames(&glass).len(), 1);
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

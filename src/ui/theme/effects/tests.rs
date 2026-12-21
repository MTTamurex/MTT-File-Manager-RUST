use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::ui::theme;
use egui::Color32;

mod popups;
mod tabs;

fn simulate(ctx: &egui::Context, kind: Effect, intensity: u8) {
    let applied = Applied {
        requested: WindowEffects { kind, intensity },
        ..Default::default()
    };
    ctx.data_mut(|data| data.insert_temp(egui::ViewportId::ROOT.0, applied));
}

#[test]
fn themes_recolor_the_background_without_changing_the_effect_or_the_foreground() {
    let ctx = egui::Context::default();
    let reference = egui::Context::default();
    simulate(&ctx, Effect::Glass, 67);
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        for apply in [theme::apply_theme_visuals, theme::apply_viewer_visuals] {
            apply(&ctx, mode);
            apply(&reference, mode);
            assert_eq!(
                current(&ctx),
                WindowEffects {
                    kind: Effect::Glass,
                    intensity: 67
                }
            );
            assert_eq!(ctx.global_style().visuals, reference.global_style().visuals);
            let original = theme::palette::surface(&reference, Color32::GRAY);
            let tinted = surface(&ctx, Color32::GRAY);
            assert!(tinted.a() < original.a());
            assert_eq!(tinted, bar(&ctx, original));
            assert_eq!(theme::text_color(&ctx), theme::text_color(&reference));
            assert_eq!(theme::accent_color(&ctx), theme::accent_color(&reference));
        }
    }
}

#[test]
fn tabs_share_the_navigation_tint_without_painting_a_second_background() {
    use crate::ui::tab_bar::TabBackgrounds;

    let ctx = egui::Context::default();
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        theme::apply_theme_visuals(&ctx, mode);
        for kind in [
            Effect::Transparent,
            Effect::Acrylic,
            Effect::Mica,
            Effect::MicaAlt,
            Effect::Glass,
        ] {
            simulate(&ctx, kind, 60);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(tab_strip(ui), navigation_bar(ui));
                assert!(!tab_strip(ui).is_opaque());
                for tabs in [TabBackgrounds::main(ui), TabBackgrounds::panel(ui)] {
                    assert_eq!(tabs.inactive, Color32::TRANSPARENT);
                    for selected in [true, false] {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(160.0, 36.0), egui::Sense::hover());
                        tabs.paint(ui, rect, &response, selected, false, false);
                    }
                }
            });
            let outlines = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(rect) => {
                    assert_eq!(rect.fill, Color32::TRANSPARENT);
                    assert!(rect.stroke.width > 0.0);
                    assert!(s.clip_rect.bottom() < rect.rect.bottom() - rect.stroke.width);
                    Some(rect)
                }
                _ => None,
            });
            assert_eq!(outlines.count(), 2, "{mode:?} {kind:?}");
        }
    }
}

#[test]
fn opaque_tabs_keep_their_distinct_theme_fills() {
    use crate::ui::tab_bar::TabBackgrounds;

    let ctx = egui::Context::default();
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::GitHubDark] {
        theme::apply_theme_visuals(&ctx, mode);
        let mut active = Color32::TRANSPARENT;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let tabs = TabBackgrounds::main(ui);
            assert_eq!(tabs.inactive, tab_strip(ui));
            active = navigation_bar(ui);
            assert!(tabs.inactive.is_opaque());
            assert_ne!(tabs.inactive, active);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(160.0, 36.0), egui::Sense::hover());
            tabs.paint(ui, rect, &response, true, false, false);
        });
        assert!(output.shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(rect) if rect.fill == active && active.is_opaque())
        }));
    }
}

#[test]
fn opacity_is_bounded_and_decreases_with_intensity() {
    let ctx = egui::Context::default();
    let color = Color32::from_rgb(30, 70, 100);
    for kind in [
        Effect::Transparent,
        Effect::Acrylic,
        Effect::Mica,
        Effect::MicaAlt,
        Effect::Glass,
    ] {
        simulate(&ctx, kind, 0);
        assert_eq!(bar(&ctx, color), color);
        assert_eq!(content(&ctx, color), color);
        assert_eq!(base(&ctx, color), color);
        assert_eq!(root(&ctx).kind, Effect::Off);
        simulate(&ctx, kind, 50);
        let half = bar(&ctx, color).a();
        simulate(&ctx, kind, 100);
        let full = bar(&ctx, color).a();
        assert!(0 < full && full < half && half < 255);
        assert!(full < content(&ctx, color).a());
        assert!(content(&ctx, color).a() < overlay(&ctx, color).a());
        assert_eq!(base(&ctx, color), Color32::TRANSPARENT);
    }
    simulate(&ctx, Effect::Off, 100);
    for paint in [base, bar, content, overlay] {
        assert_eq!(paint(&ctx, color), color);
    }
}

#[test]
fn zero_intensity_restores_the_opaque_frame_and_keeps_the_selected_effect() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::Dark);
    let mut requested = WindowAppearance::default();
    requested.effect.kind = Effect::MicaAlt;
    simulate(&ctx, requested.effect.kind, 75);
    requested.effect.intensity = 0;
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        assert!(!sync_root(&ctx, None, &requested, None, TitleBar::Tabs));
        assert_eq!(issue(&ctx, requested.effect.kind), None);
        assert_eq!(
            state(&ctx, egui::ViewportId::ROOT).requested,
            requested.effect
        );
        assert_ne!(tab_strip(ui), navigation_bar(ui));
        assert!(crate::ui::tab_bar::TabBackgrounds::main(ui)
            .inactive
            .is_opaque());
    });
    requested.effect.intensity = 1;
    assert!(!sync_root(&ctx, None, &requested, None, TitleBar::Tabs));
    assert_eq!(
        issue(&ctx, requested.effect.kind),
        Some(Unavailable::Renderer)
    );
}

#[test]
fn dialogs_keep_their_original_geometry_and_only_tint_the_fill() {
    let ctx = egui::Context::default();
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::WarmIvory] {
        theme::apply_theme_visuals(&ctx, mode);
        let style = ctx.global_style();
        for (kind, intensity) in [(Effect::Glass, 100), (Effect::Mica, 0), (Effect::Off, 60)] {
            simulate(&ctx, kind, intensity);
            let window = egui::Frame::window(&style);
            let popup = egui::Frame::popup(&style);
            assert_eq!(window_frame(&ctx), window.fill(overlay(&ctx, window.fill)));
            assert_eq!(
                modal(&ctx, egui::Id::new("dialog")).frame,
                Some(popup.fill(overlay(&ctx, popup.fill)))
            );
            assert!(ctx.global_style().visuals.window_fill.is_opaque());
        }
    }
}

#[test]
fn switching_dark_palettes_wakes_an_idle_properties_window() {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    theme::apply_theme_visuals(&ctx, ThemeMode::DarkDeep);
    simulate(&ctx, Effect::Mica, 65);
    let properties = egui::ViewportId::from_hash_of("properties");
    let mut input = egui::RawInput::default();
    input.viewports.insert(properties, Default::default());
    let register = || ctx.show_viewport_deferred(properties, Default::default(), |_, _| {});
    let _ = ctx.run_ui(input.clone(), |_| register());
    let mut child = input.clone();
    child.viewport_id = properties;
    for _ in 0..3 {
        let _ = ctx.run_ui(child.clone(), |_| {});
    }
    let _ = ctx.run_ui(input, |_| {
        register();
        assert!(!ctx.has_requested_repaint_for(&properties));
        let before = bar(&ctx, theme::settings_colors(&ctx).card);
        theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
        let after = bar(&ctx, theme::settings_colors(&ctx).card);
        assert_ne!(before, after);
        assert_eq!(before.a(), after.a());
        assert!(ctx.has_requested_repaint_for(&properties));
    });
}

#[test]
fn system_notifications_recheck_properties_and_leave_floating_tabs_alone() {
    let ctx = egui::Context::default();
    let properties = egui::ViewportId::from_hash_of("properties");
    let tab = egui::ViewportId::from_hash_of("floating_tab");
    let mut input = egui::RawInput::default();
    input.viewports.insert(properties, Default::default());
    input.viewports.insert(tab, Default::default());
    simulate(&ctx, Effect::Mica, 60);
    let root = state(&ctx, egui::ViewportId::ROOT);
    ctx.data_mut(|data| data.insert_temp(properties.0, root));
    let _ = ctx.run_ui(input, |_| {
        recheck_system(&ctx);
        poll_system_settings(&ctx);
        for id in [egui::ViewportId::ROOT, properties] {
            assert!(state(&ctx, id).recheck == Recheck::Composition);
        }
        assert!(state(&ctx, tab).recheck == Recheck::None);
    });
}

#[test]
fn periodic_checks_retry_a_failed_material_on_an_unchanged_window() {
    let ctx = egui::Context::default();
    let id = egui::ViewportId::ROOT;
    let properties = egui::ViewportId::from_hash_of("properties");
    let mut input = egui::RawInput::default();
    input.viewports.insert(properties, Default::default());
    let failed = Applied {
        requested: WindowEffects {
            kind: Effect::Mica,
            intensity: 65,
        },
        issue: Some(Unavailable::Material),
        ..Default::default()
    };
    let _ = ctx.run_ui(input, |_| {
        ctx.data_mut(|data| {
            data.insert_temp(id.0, failed);
            data.insert_temp(properties.0, failed);
        });
        poll_system_settings(&ctx);
        for viewport in [id, properties] {
            let applied = state(&ctx, viewport);
            assert!(applied.recheck == Recheck::Settings);
            assert_eq!(applied.requested, failed.requested);
            assert_eq!(applied.effective().kind, Effect::Off);
        }
        let delayed = Applied {
            retry_after: Some(Instant::now() + Duration::from_secs(30)),
            ..failed
        };
        ctx.data_mut(|data| data.insert_temp(id.0, delayed));
        poll_system_settings(&ctx);
        assert!(state(&ctx, id).recheck == Recheck::None);
        recheck_system(&ctx);
        assert!(state(&ctx, id).recheck == Recheck::Composition);
    });
}

#[test]
fn closing_properties_releases_its_composition_state_only() {
    let ctx = egui::Context::default();
    let properties = egui::ViewportId::from_hash_of("properties");
    simulate(&ctx, Effect::MicaAlt, 80);
    let applied = state(&ctx, egui::ViewportId::ROOT);
    ctx.data_mut(|data| data.insert_temp(properties.0, applied));
    let mut input = egui::RawInput {
        viewport_id: properties,
        ..Default::default()
    };
    input
        .viewports
        .entry(properties)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let _ = ctx.run_ui(input, |_| {
        sync_properties(&ctx, HWND::default());
        assert!(ctx.data(|data| data.get_temp::<Applied>(properties.0).is_none()));
        assert_eq!(root(&ctx), applied.requested);
    });
}

#[test]
fn unavailable_renderer_keeps_the_request_but_paints_opaque_until_recovered() {
    let ctx = egui::Context::default();
    let mut request = WindowAppearance::default();
    request.effect.kind = Effect::Mica;
    request.effect.intensity = 80;
    assert!(!sync_root(&ctx, None, &request, None, TitleBar::Tabs));
    assert_eq!(
        issue(&ctx, request.effect.kind),
        Some(Unavailable::Renderer)
    );
    assert_eq!(issue(&ctx, Effect::Glass), None);
    assert_eq!(
        state(&ctx, egui::ViewportId::ROOT).requested,
        request.effect
    );
    assert_eq!(bar(&ctx, Color32::WHITE), Color32::WHITE);
    assert!(!sync_root(
        &ctx,
        None,
        &WindowAppearance::default(),
        None,
        TitleBar::Tabs
    ));
    assert_eq!(issue(&ctx, request.effect.kind), None);
}

#[test]
fn only_translucent_maximized_tabs_suppress_the_native_caption() {
    for kind in [
        Effect::Off,
        Effect::Transparent,
        Effect::Acrylic,
        Effect::Mica,
        Effect::MicaAlt,
        Effect::Glass,
    ] {
        let mut frame = Applied {
            requested: WindowEffects {
                kind,
                intensity: 60,
            },
            ..Default::default()
        };
        assert!(!frame.composition().hide_caption);
        frame.maximized_tabs = true;
        assert_eq!(frame.composition().hide_caption, kind != Effect::Off);
        frame.issue = Some(Unavailable::WindowsSettings);
        assert!(!frame.composition().hide_caption);
    }
}

#[test]
fn every_failure_falls_back_without_changing_the_preference() {
    for reason in [
        Unavailable::Renderer,
        Unavailable::WindowsSettings,
        Unavailable::Material,
    ] {
        let requested = WindowEffects {
            kind: Effect::Acrylic,
            intensity: 83,
        };
        let mut applied = Applied {
            requested,
            issue: Some(reason),
            ..Default::default()
        };
        assert_eq!(applied.effective().kind, Effect::Off);
        applied.issue = None;
        assert_eq!(applied.effective(), requested);
    }
}

#[test]
fn only_glass_adds_reflections_and_floating_tabs_do_not_inherit_them() {
    let ctx = egui::Context::default();
    for (kind, strength, visible) in [
        (Effect::Transparent, 100, false),
        (Effect::Glass, 0, false),
        (Effect::Glass, 60, true),
    ] {
        simulate(&ctx, kind, strength);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| paint_backdrop(ui));
        assert_eq!(
            output
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Mesh(_))),
            visible
        );
        assert_eq!(
            output
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Rect(_))),
            visible
        );
    }
    let tab = egui::ViewportId::from_hash_of("floating_tab");
    assert_eq!(state(&ctx, tab).effective().kind, Effect::Off);
}

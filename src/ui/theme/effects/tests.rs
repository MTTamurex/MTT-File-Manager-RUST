use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::ui::theme;
use egui::Color32;

mod popups;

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
fn unavailable_renderer_keeps_the_request_but_paints_opaque_until_recovered() {
    let ctx = egui::Context::default();
    let request = WindowEffects {
        kind: Effect::Mica,
        intensity: 80,
    };
    assert!(!sync_root(&ctx, None, request, None, TitleBar::Tabs));
    assert_eq!(issue(&ctx, request.kind), Some(Unavailable::Renderer));
    assert_eq!(issue(&ctx, Effect::Glass), None);
    assert_eq!(state(&ctx, egui::ViewportId::ROOT).requested, request);
    assert_eq!(bar(&ctx, Color32::WHITE), Color32::WHITE);
    assert!(!sync_root(
        &ctx,
        None,
        WindowEffects::default(),
        None,
        TitleBar::Tabs
    ));
    assert_eq!(issue(&ctx, request.kind), None);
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
        let output = ctx.run_ui(egui::RawInput::default(), |ui| paint_glass(ui));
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

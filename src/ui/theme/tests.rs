use super::*;

#[test]
fn system_theme_uses_the_resolved_value_and_preserves_system_mode() {
    let ctx = egui::Context::default();
    for dark in [true, false, true] {
        apply_system_theme_visuals(&ctx, dark);
        assert_eq!(current_mode(&ctx), ThemeMode::System);
        assert_eq!(ctx.global_style().visuals.dark_mode, dark);
        assert_eq!(
            ctx.global_style().visuals.panel_fill,
            if dark {
                egui::Visuals::dark().panel_fill
            } else {
                egui::Visuals::light().panel_fill
            }
        );
    }
}

#[test]
fn drive_usage_ratio_handles_capacity_boundaries() {
    assert_eq!(drive_usage_ratio(0, 0), None);
    assert_eq!(drive_usage_ratio(100, 100), Some(0.0));
    assert_eq!(drive_usage_ratio(100, 0), Some(1.0));
}

#[test]
fn drive_usage_ratio_handles_free_space_above_total() {
    assert_eq!(drive_usage_ratio(100, 120), Some(0.0));
}

#[test]
fn drive_usage_becomes_critical_only_above_ninety_percent() {
    let ctx = egui::Context::default();
    assert_eq!(drive_usage_color(&ctx, 0.9), DRIVE_USAGE_NORMAL_COLOR);
    assert_eq!(drive_usage_color(&ctx, 0.91), DRIVE_USAGE_CRITICAL_COLOR);
}

#[test]
fn drive_usage_uses_the_chosen_colors() {
    let ctx = egui::Context::default();
    let colors = crate::ui::drive_usage_colors::DriveUsageColors {
        normal: Some([1, 2, 3]),
        critical: Some([4, 5, 6]),
    };
    crate::ui::drive_usage_colors::remember(&ctx, colors);
    assert_eq!(drive_usage_color(&ctx, 0.5), Color32::from_rgb(1, 2, 3));
    assert_eq!(drive_usage_color(&ctx, 0.95), Color32::from_rgb(4, 5, 6));
}

#[test]
fn legacy_themes_keep_their_visuals_and_colors() {
    let ctx = egui::Context::default();
    for (mode, expected) in [
        (ThemeMode::Light, DRIVE_USAGE_LIGHT_BACKGROUND_COLOR),
        (ThemeMode::Dark, DRIVE_USAGE_DARK_BACKGROUND_COLOR),
    ] {
        apply_theme_visuals(&ctx, mode);
        assert_eq!(drive_usage_background_color(&ctx), expected);
        let default = if mode.resolve_dark() {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        assert_eq!(ctx.global_style().visuals.panel_fill, default.panel_fill);
    }
}

#[test]
fn every_theme_preference_round_trips() {
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        assert_eq!(ThemeMode::from_preference(mode.preference()), mode);
    }
    assert_eq!(ThemeMode::from_preference("unknown"), ThemeMode::Light);
}

#[test]
fn new_themes_use_the_requested_backgrounds() {
    let deep = palette::for_mode(ThemeMode::DarkDeep).unwrap();
    let github = palette::for_mode(ThemeMode::GitHubDark).unwrap();
    assert_eq!(deep.background, Color32::from_rgb(24, 24, 24));
    assert!(deep.background.r() < viewer_visuals(true).panel_fill.r());
    assert_eq!(github.background, Color32::from_rgb(0x0d, 0x11, 0x17));
    assert_eq!(github.surface, Color32::from_rgb(0x16, 0x1b, 0x22));
    assert_eq!(github.border, Color32::from_rgb(0x30, 0x36, 0x3d));
    assert_eq!(github.accent, Color32::from_rgb(0x58, 0xa6, 0xff));
}

#[test]
fn light_palettes_use_the_requested_colors_and_render_light() {
    for (mode, [sidebar, background, tab_strip, panel, border, accent]) in [
        (
            ThemeMode::SoftGraphite,
            [0xEAECEF, 0xF8F9FA, 0xF1F2F4, 0xFCFCFD, 0xD6D9DF, 0x596D86],
        ),
        (
            ThemeMode::WarmIvory,
            [0xEEE9E1, 0xFAF8F4, 0xF4F0EA, 0xFFFCF8, 0xDCD5CA, 0xA17A4C],
        ),
    ] {
        let hex = |value: u32| {
            let [_, r, g, b] = value.to_be_bytes();
            Color32::from_rgb(r, g, b)
        };
        let p = palette::for_mode(mode).unwrap();
        assert_eq!(p.surface, hex(sidebar), "{mode:?}");
        assert_eq!(p.background, hex(background), "{mode:?}");
        assert_eq!(p.tab_strip, hex(tab_strip), "{mode:?}");
        assert_eq!(p.panel, hex(panel), "{mode:?}");
        assert_eq!(p.border, hex(border), "{mode:?}");
        assert_eq!(p.accent, hex(accent), "{mode:?}");
        assert!(!mode.resolve_dark(), "{mode:?}");
    }
}

#[test]
fn selected_rows_stand_out_from_hovered_rows_in_custom_palettes() {
    for mode in [
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        let p = palette::for_mode(mode).unwrap();
        let distance: u32 = [
            (p.hover.r(), p.selection.r()),
            (p.hover.g(), p.selection.g()),
            (p.hover.b(), p.selection.b()),
        ]
        .iter()
        .map(|&(a, b)| u32::from(a.abs_diff(b)))
        .sum();
        assert!(distance >= 30, "{mode:?}: {distance}");
    }
}

#[test]
fn native_captions_match_the_main_tab_strip_for_custom_themes() {
    let ctx = egui::Context::default();
    for mode in [
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        apply_viewer_visuals(&ctx, mode);
        let (caption, text) = native::title_bar_colors(&ctx).unwrap();
        let tab_strip = palette::tab_strip(&ctx, Color32::TRANSPARENT);
        assert_eq!(caption, [tab_strip.r(), tab_strip.g(), tab_strip.b()]);
        let foreground = text_color(&ctx);
        assert_eq!(text, [foreground.r(), foreground.g(), foreground.b()]);
    }
    apply_viewer_visuals(&ctx, ThemeMode::GitHubDark);
    assert_eq!(native::title_bar_colors(&ctx).unwrap().0, [13, 17, 23]);
}

#[test]
fn switching_back_to_legacy_themes_restores_native_caption_defaults() {
    let ctx = egui::Context::default();
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::System] {
        apply_viewer_visuals(&ctx, ThemeMode::GitHubDark);
        assert!(native::title_bar_colors(&ctx).is_some());
        apply_viewer_visuals(&ctx, mode);
        assert_eq!(native::title_bar_colors(&ctx), None);
    }
}

#[test]
fn new_palettes_apply_to_main_window_and_viewers() {
    let ctx = egui::Context::default();
    for mode in [
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        let p = palette::for_mode(mode).unwrap();
        for apply in [apply_theme_visuals, apply_viewer_visuals] {
            apply(&ctx, mode);
            let style = ctx.global_style();
            let v = &style.visuals;
            assert_eq!(v.dark_mode, mode.resolve_dark());
            assert_eq!(current_mode(&ctx), mode);
            assert_eq!(v.panel_fill, p.background);
            assert_eq!(v.window_fill, p.panel);
            assert_eq!(v.extreme_bg_color, p.input);
            assert_eq!(v.widgets.hovered.bg_fill, p.hover);
            assert_eq!(v.widgets.active.bg_fill, p.active);
            assert_eq!(text_color(&ctx), p.text);
            assert_eq!(secondary_text_color(&ctx), p.secondary);
            assert_eq!(input_bg_color(&ctx), p.input);
            assert_eq!(selection_color(&ctx), p.selection);
            assert_eq!(selection_text_color(&ctx), p.selection_text);
            assert_eq!(selection_hover_color(&ctx), p.hover);
            assert_eq!(accent_color(&ctx), p.accent);
            assert_eq!(viewer_bar_colors(&ctx), (p.surface, p.border));
        }
    }
}

#[test]
fn switching_between_dark_palettes_updates_colors_without_leaking_between_contexts() {
    let first = egui::Context::default();
    let second = egui::Context::default();
    apply_theme_visuals(&first, ThemeMode::DarkDeep);
    apply_theme_visuals(&second, ThemeMode::GitHubDark);
    assert_ne!(text_color(&first), text_color(&second));
    apply_theme_visuals(&first, ThemeMode::Dark);
    assert_eq!(text_color(&first), Color32::from_gray(220));
    assert_eq!(current_mode(&second), ThemeMode::GitHubDark);
}

#[test]
fn custom_palettes_have_readable_text_contrast() {
    fn luminance(c: Color32) -> f32 {
        let channel = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }
    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    for mode in [
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        let p = palette::for_mode(mode).unwrap();
        for bg in [
            p.background,
            p.surface,
            p.input,
            p.raised,
            p.hover,
            p.active,
        ] {
            for fg in [p.text, p.secondary] {
                assert!(contrast(fg, bg) >= 4.5, "{mode:?}: {fg:?} on {bg:?}");
            }
        }
        assert!(contrast(p.selection_text, p.selection) >= 4.5, "{mode:?}");
    }
}

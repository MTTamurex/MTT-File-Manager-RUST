//! Compare material changes on the same maximized window, including the
//! transparent centre of a synthetic image and a solid foreground control.
use super::*;
use crate::domain::window_effects::BackgroundSource;
use crate::ui::theme::effects::picture::tests::test_image;
use egui::{pos2, vec2, Color32, Pos2, Rect};

pub(super) fn check(
    ctx: &egui::Context,
    painter: &mut egui_wgpu::winit::Painter,
    window: &Arc<Window>,
) {
    let id = egui::ViewportId::ROOT;
    let hwnd = handle(window);
    let size = window.inner_size();
    let (w, h) = (size.width as i32, size.height as i32);
    let surface = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
    let state = painter.render_state().unwrap();
    let mut draw = |prefs: &WindowAppearance, active: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(surface),
            ..Default::default()
        };
        input.viewports.get_mut(&id).unwrap().maximized = Some(true);
        let output = ctx.run_ui(input, |ui| {
            assert_eq!(
                sync_root(
                    ctx,
                    Some(hwnd),
                    prefs,
                    Some(&state.root_alpha),
                    TitleBar::Tabs
                ),
                active
            );
            paint_backdrop(ui);
            if active {
                ui.painter()
                    .rect_filled(surface, 0, bar(ctx, Color32::GRAY));
            }
            ui.painter().rect_filled(
                Rect::from_center_size(pos2(100., 100.), vec2(60., 60.)),
                0,
                Color32::GREEN,
            );
        });
        let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        painter.paint_and_update_textures(
            id,
            output.pixels_per_point,
            [0.; 4],
            &jobs,
            &output.textures_delta,
            vec![],
            window,
        );
        unsafe { DwmFlush().unwrap() };
    };
    let mut prefs = WindowAppearance::default();
    prefs.effect.kind = Effect::Mica;
    draw(&prefs, true);
    assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_MAINWINDOW);
    // Changing source before choosing a file must immediately hide the desktop.
    prefs.background.source = BackgroundSource::Image;
    draw(&prefs, false);
    assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_AUTO);
    let base = ctx.global_style().visuals.panel_fill;
    assert_uniform(
        window,
        Effect::Off,
        [base.r(), base.g(), base.b()],
        &[(w / 2, h / 2)],
    );
    let mut prefs = test_image(ctx);
    let mut mica = 0;
    for kind in [
        Effect::Mica,
        Effect::MicaAlt,
        Effect::Acrylic,
        Effect::Glass,
        Effect::Transparent,
    ] {
        prefs.effect.kind = kind;
        draw(&prefs, true);
        assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_AUTO);
        assert!(native_frame_enabled(hwnd));
        assert_uniform(window, kind, [0, 255, 0], &[(100, 100)]);
        let left = sample(window, w / 8, h / 2);
        let right = sample(window, w * 7 / 8, h / 2);
        let contrast = left[0].saturating_sub(left[2]);
        assert!(
            contrast > 12 && right[2].saturating_sub(right[0]) > 12,
            "{kind:?}: image colours lost: {left:?} {right:?}"
        );
        match kind {
            Effect::Mica => mica = contrast,
            Effect::MicaAlt => assert!(contrast > mica),
            Effect::Transparent => {
                let expected = base.blend(bar(ctx, Color32::GRAY));
                assert_uniform(
                    window,
                    kind,
                    [expected.r(), expected.g(), expected.b()],
                    &[(w / 2, h / 2)],
                );
                prefs.background.blur = 100;
                draw(&prefs, true);
                let blurred = sample(window, w / 8, h / 2);
                assert!(blurred[0].saturating_sub(blurred[2]) < contrast);
            }
            _ => {}
        }
    }
    prefs.background.source = BackgroundSource::System;
    prefs.effect.kind = Effect::MicaAlt;
    draw(&prefs, true);
    assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_TABBEDWINDOW);
    assert!(!native_frame_enabled(hwnd));
}

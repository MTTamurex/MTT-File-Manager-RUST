use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::domain::window_effects::{Effect, WindowEffects};
use crate::infrastructure::windows::system_tray::{popup, tests::NativeWindow};

#[test]
fn image_backed_tray_blends_the_tint_over_the_image_and_preserves_controls() {
    let mut row = [0x0020_2020, 0x0000_ff00, 0x0020_2020];
    let tint = Color32::from_black_alpha(128);
    let picture = [Color32::RED, Color32::BLUE, Color32::BLUE];
    composite(&mut row, COLORREF(0x0020_2020), tint, Some(&picture));
    assert_eq!(row, [0xff7f_0000, 0xff00_ff00, 0xff00_007f]);
}

#[test]
fn tray_repaints_the_entire_physical_edge_when_clipped_at_fractional_dpi() {
    let owner = NativeWindow::new();
    let mut state = popup::tests::state(owner.0);
    // A work area can cap either dimension between two logical pixels.
    let (width, height) = (508, 229);
    state.layout = Layout {
        dpi: 144,
        width: width * 96 / 144,
        height: height * 96 / 144,
        bounds: windows::Win32::Foundation::RECT {
            right: width,
            bottom: height,
            ..Default::default()
        },
    };
    let surface = || {
        let background = PopupBackground::for_tray(
            Color32::GRAY,
            WindowEffects {
                kind: Effect::Glass,
                intensity: 70,
            },
            Color32::BLUE,
        );
        Backdrop::allocate(&state.layout, background).unwrap()
    };
    let target = surface();
    surface().draw(target.dc, &state);
    for (x, y) in [(width - 1, 35), (35, height - 1)] {
        assert_eq!(
            unsafe { GetPixel(target.dc, x, y) },
            state.resources.colors.border
        );
    }
}

#[test]
fn tray_background_has_premultiplied_alpha_but_controls_remain_opaque() {
    let owner = NativeWindow::new();
    let mut state = popup::tests::state(owner.0);
    let ctx = eframe::egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    state.resources.colors = popup::resources::Colors::application(&ctx);
    let colors = |kind| {
        PopupBackground::for_tray(
            ctx.global_style().visuals.window_fill,
            WindowEffects {
                kind,
                intensity: 85,
            },
            theme::accent_color(&ctx),
        )
    };
    let target = Backdrop::allocate(&state.layout, colors(Effect::Off)).unwrap();
    let pixel = |x: i32, y: i32| {
        let x = state.layout.px(x) as usize;
        let y = state.layout.px(y) as usize;
        assert!(x < target.stride && y < target.height);
        // SAFETY: the selected DIB is alive, in bounds, and GDI has flushed.
        let [b, g, r, a] =
            unsafe { target.pixels.as_ptr().add(y * target.stride + x).read() }.to_le_bytes();
        Color32::from_rgba_premultiplied(r, g, b, a)
    };
    for kind in [
        Effect::Transparent,
        Effect::Glass,
        Effect::Acrylic,
        Effect::Mica,
        Effect::MicaAlt,
    ] {
        let surface = Backdrop::allocate(&state.layout, colors(kind)).unwrap();
        surface.draw(target.dc, &state);
        assert!(unsafe { GdiFlush() }.as_bool());
        let height = state.layout.bounds.bottom - state.layout.bounds.top;
        for y in [8, 32, state.layout.height - 8] {
            let expected = colors(kind).color_at(state.layout.px(y) as f32 / height as f32);
            assert!(!expected.is_opaque());
            assert_eq!(pixel(5, y), expected);
        }
        assert_eq!(
            pixel(100, 0),
            ctx.global_style().visuals.window_stroke.color
        );
        assert_eq!(
            pixel(state.layout.width - 42, 26),
            theme::accent_color(&ctx)
        );
    }
}

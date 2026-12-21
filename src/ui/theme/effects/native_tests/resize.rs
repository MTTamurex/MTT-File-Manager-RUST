//! Exercise the real maximize transition over a uniform test background. The
//! stale rectangle lives below DXGI, so a GPU readback alone cannot detect it.
use super::*;
use crate::gpu_backend::tuning::PresentTuning;
use crate::infrastructure::windows::window_corners::apply_window_corner_preference;
use crate::infrastructure::windows::window_subclass::BorderlessSubclass;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, PatBlt, ReleaseDC, WHITENESS};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetSystemMenu, GetSystemMetrics, PeekMessageW, SetWindowPos, WindowFromPoint,
    HWND_TOPMOST, MSG, PM_REMOVE, SM_CXSCREEN, SWP_NOACTIVATE, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
    WM_KILLFOCUS, WM_NCACTIVATE, WM_NCPAINT, WM_SETFOCUS,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::WindowLevel;

fn sample(window: &Window, x: i32, y: i32) -> [u8; 3] {
    let origin = window.inner_position().unwrap();
    let point = POINT {
        x: origin.x + x,
        y: origin.y + y,
    };
    // SAFETY: read only individual points covered by the synthetic test window.
    unsafe {
        assert_eq!(
            WindowFromPoint(point),
            handle(window),
            "test window covered at {x},{y}, maximized={}",
            window.is_maximized()
        );
        let dc = GetDC(None);
        assert!(!dc.is_invalid());
        let color = GetPixel(dc, point.x, point.y);
        ReleaseDC(None, dc);
        assert_ne!(color.0, u32::MAX);
        let [r, g, b, _] = color.0.to_le_bytes();
        [r, g, b]
    }
}

fn assert_uniform(window: &Window, kind: Effect, reference: [u8; 3], points: &[(i32, i32)]) {
    for &(x, y) in points {
        let pixel = sample(window, x, y);
        // Acrylic can add a small amount of noise.
        assert!(
            pixel
                .iter()
                .zip(reference)
                .all(|(a, b)| a.abs_diff(b) <= 12),
            "{kind:?} at {x},{y}: {pixel:?} vs {reference:?}"
        );
    }
}

fn exercise_caption(window: &Window) {
    let hwnd = handle(window);
    // SAFETY: these messages only exercise the test window's own event handler.
    unsafe {
        let _ = SendMessageW(hwnd, WM_SETFOCUS, None, None);
        for active in [true, false, true] {
            let _ = SendMessageW(hwnd, WM_NCPAINT, Some(WPARAM(1)), None);
            let _ = SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(active as usize)), None);
            assert_eq!(window.has_focus(), active);
        }
        let _ = SendMessageW(hwnd, WM_KILLFOCUS, None, None);
        assert!(!window.has_focus());
        assert!(!GetSystemMenu(hwnd, false).is_invalid());
    }
}

const POPUP_FILL: egui::Color32 = egui::Color32::from_gray(140);

fn draw_popups(ui: &mut egui::Ui) {
    // Both backgrounds straddle the right edge of the opaque marker.
    let frame = egui::Frame::popup(ui.style()).fill(POPUP_FILL);
    let contents = |ui: &mut egui::Ui| {
        ui.set_min_size(egui::vec2(410., 70.));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(45., 60.)),
            0,
            egui::Color32::GREEN,
        );
    };
    let owner = ui.allocate_response(egui::Vec2::splat(1.), egui::Sense::hover());
    egui::Popup::context_menu(&owner)
        .open(true)
        .at_position(egui::pos2(150., 120.))
        .frame(frame)
        .show(contents);
    let mut tip = egui::Tooltip::for_widget(&owner);
    tip.popup = tip.popup.at_position(egui::pos2(150., 320.)).frame(frame);
    tip.show(contents);
}

pub(super) fn check_resize(events: &EventLoop<()>) {
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let attributes = Window::default_attributes()
        .with_active(false)
        .with_skip_taskbar(true)
        .with_decorations(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_position(PhysicalPosition::new(0, 0))
        .with_inner_size(PhysicalSize::new(width as u32, 800));
    #[allow(deprecated)]
    let underlay = events.create_window(attributes.clone()).unwrap();
    let bg = handle(&underlay);
    // SAFETY: the solid background and its client DC belong to this test.
    unsafe {
        let dc = GetDC(Some(bg));
        let painted = PatBlt(dc, 0, 0, width, 800, WHITENESS);
        ReleaseDC(Some(bg), dc);
        assert!(painted.as_bool());
    }
    let tuning = PresentTuning::default();
    #[allow(deprecated)]
    let create = || {
        events
            .create_window(
                attributes
                    .with_visible(false)
                    .with_transparent(tuning.main_window_transparent)
                    // egui-winit enables this for an undecorated window.
                    .with_undecorated_shadow(true),
            )
            .unwrap()
    };
    let window = Arc::new(if tuning.dx12_without_redirection_bitmap() {
        with_direct_composition_window(create)
    } else {
        create()
    });
    let hwnd = handle(&window);
    let _guard = BorderlessSubclass::new(hwnd).unwrap();
    let ctx = egui::Context::default();
    crate::ui::theme::apply_theme_visuals(&ctx, crate::app::navigation_state::ThemeMode::Dark);
    ctx.global_style_mut(|style| style.animation_time = 0.001);
    let id = egui::ViewportId::ROOT;
    let mut painter = dx12_painter(&ctx, tuning.dx12_presentation_system());
    pollster::block_on(painter.set_window(id, Some(window.clone()))).unwrap();
    let state = painter.render_state().unwrap();
    window.set_visible(true);
    let mut draw = |kind| {
        let size = window.inner_size();
        let maximized = window.is_maximized();
        apply_window_corner_preference(hwnd, maximized);
        painter.on_window_resized(
            id,
            size.width.try_into().unwrap(),
            size.height.try_into().unwrap(),
        );
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&id).unwrap().maximized = Some(maximized);
        let output = ctx.run_ui(input, |ui| {
            assert!(sync_root(
                &ctx,
                Some(hwnd),
                WindowEffects {
                    kind,
                    intensity: 100
                },
                Some(&state.root_alpha),
                TitleBar::Tabs,
            ));
            if !maximized {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(egui::pos2(100., 100.), egui::pos2(470., 470.)),
                    0.,
                    egui::Color32::from_rgb(153, 45, 100),
                );
                draw_popups(ui);
            }
        });
        exercise_caption(&window);
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        // Compare the popup to the same tint directly over DWM, even when the
        // system is animating the material or using a different wallpaper.
        let clear = if maximized {
            [0.18, 0.18, 0.18, 0.46]
        } else {
            PopupBackground::new(
                POPUP_FILL,
                current(&ctx),
                crate::ui::theme::accent_color(&ctx),
            )
            .color_at(0.55)
            .to_normalized_gamma_f32()
        };
        painter.paint_and_update_textures(
            id,
            output.pixels_per_point,
            clear,
            &primitives,
            &output.textures_delta,
            vec![],
            &window,
        );
        assert_eq!(
            egui_wgpu::winit::last_root_present_size(),
            Some([size.width, size.height])
        );
        // Keep the test thread responsive during the system animation. winit
        // can requeue WM_PAINT indefinitely without a running event loop.
        // Wait in wall time so high-refresh displays also finish the transition.
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(400) {
            let mut msg = MSG::default();
            unsafe {
                if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                DwmFlush().unwrap();
            }
        }
    };

    for kind in [
        Effect::Acrylic,
        Effect::Transparent,
        Effect::Mica,
        Effect::MicaAlt,
        Effect::Glass,
    ] {
        window.set_maximized(false);
        // SAFETY: resize only this test window on its owning thread.
        unsafe {
            SetWindowPos(hwnd, Some(HWND_TOPMOST), 72, 48, 1040, 660, SWP_NOACTIVATE).unwrap();
            draw(kind);
            let _ = SendMessageW(hwnd, WM_ENTERSIZEMOVE, None, None);
            SetWindowPos(hwnd, Some(HWND_TOPMOST), 72, 48, 840, 550, SWP_NOACTIVATE).unwrap();
            let _ = SendMessageW(hwnd, WM_EXITSIZEMOVE, None, None);
        }
        draw(kind);
        let marker @ [r, g, _] = sample(&window, 310, 250);
        assert!(
            r.saturating_sub(g) > 60,
            "{kind:?}: missing marker before maximize: {marker:?}"
        );
        for y in [160, 360] {
            let reference = sample(&window, 660, y);
            assert_uniform(&window, kind, reference, &[(440, y), (500, y)]);
            assert_uniform(&window, kind, [0, 255, 0], &[(175, y)]);
        }
        assert_uniform(
            &window,
            kind,
            sample(&window, 660, 100),
            &[(660, 22), (790, 22)],
        );
        window.set_maximized(true);
        draw(kind);
        assert!(window.is_maximized());
        // Straddle the former right and bottom edges, then check the old
        // marker and the area where the native window buttons would appear.
        let right = window.inner_size().width as i32;
        assert_uniform(
            &window,
            kind,
            sample(&window, 660, 250),
            &[(310, 250), (900, 250), (924, 250), (310, 586), (310, 612)],
        );
        assert_uniform(
            &window,
            kind,
            sample(&window, right - 170, 100),
            &[(right - 170, 22), (right - 97, 22), (right - 50, 22)],
        );
    }
    window.set_visible(false);
}

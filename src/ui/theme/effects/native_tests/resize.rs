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

mod background;
mod deferred;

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

fn draw_popups(ui: &mut egui::Ui) {
    // Both backgrounds straddle the red and blue halves of the thumbnail.
    let frame = egui::Frame::popup(ui.style()).fill(egui::Color32::from_gray(140));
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

fn check_popup_pixels(window: &Window, kind: Effect) {
    assert_uniform(window, kind, [255, 0, 0], &[(310, 250)]);
    assert_uniform(window, kind, [0, 0, 255], &[(440, 250)]);
    for y in [160, 360] {
        // The image supplies red or blue; only the popup tint adds green.
        // Clearing the image first would show the same backdrop on both sides.
        let left = sample(window, 310, y);
        let right = sample(window, 440, y);
        assert!(
            left[0].saturating_sub(left[2]) > 25
                && right[2].saturating_sub(right[0]) > 25
                && left[1] > 40
                && right[1] > 40,
            "{kind:?} at y={y}: expected tinted red and blue, got {left:?} and {right:?}"
        );
        assert_uniform(window, kind, [0, 255, 0], &[(175, y)]);
    }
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
    let thumbnail = ctx.load_texture(
        "thumbnail",
        egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE]),
        egui::TextureOptions::NEAREST,
    );
    window.set_visible(true);
    deferred::check(&ctx, &mut painter, &window);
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
                &WindowAppearance {
                    effect: WindowEffects {
                        kind,
                        intensity: 100
                    },
                    ..Default::default()
                },
                Some(&state.root_alpha),
                TitleBar::Tabs,
            ));
            if !maximized {
                ui.painter().image(
                    thumbnail.id(),
                    egui::Rect::from_min_max(egui::pos2(100., 100.), egui::pos2(600., 470.)),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
                draw_popups(ui);
            }
        });
        exercise_caption(&window);
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        painter.paint_and_update_textures(
            id,
            output.pixels_per_point,
            [0.18, 0.18, 0.18, 0.46],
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
        check_popup_pixels(&window, kind);
        assert_uniform(
            &window,
            kind,
            sample(&window, 660, 100),
            &[(660, 22), (790, 22)],
        );
        if kind == Effect::Transparent {
            // Simulate the renderer returning to its initial opaque mode while
            // the app still has the same window, palette and active effect.
            let before = sample(&window, 660, 100);
            state.root_alpha.request(false);
            draw(kind);
            assert_uniform(&window, kind, before, &[(660, 100)]);
        }
        window.set_maximized(true);
        draw(kind);
        assert!(window.is_maximized());
        // Straddle the former right and bottom edges, then check the old
        // thumbnail and the area where the native window buttons would appear.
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
    background::check(&ctx, &mut painter, &window);
    check_shared_texture(&ctx, &mut painter, &window);
    window.set_visible(false);
}

fn check_shared_texture(
    ctx: &egui::Context,
    painter: &mut egui_wgpu::winit::Painter,
    window: &Arc<Window>,
) {
    use egui::{epaint, pos2, Color32, ColorImage, Rect, ViewportId};

    // A child can consume a shared texture edit even if it has no drawable.
    // The root's mesh, texture id and size all stay unchanged.
    let mut texture = ctx.load_texture(
        "shared",
        ColorImage::filled([8, 8], Color32::RED),
        Default::default(),
    );
    let mut mesh = egui::Mesh::with_texture(texture.id());
    mesh.add_rect_with_uv(
        Rect::from_min_max(pos2(200., 200.), pos2(400., 400.)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        Color32::WHITE,
    );
    let jobs = [epaint::ClippedPrimitive {
        clip_rect: Rect::EVERYTHING,
        primitive: epaint::Primitive::Mesh(mesh),
    }];
    let mut paint = |id| {
        let delta = ctx.tex_manager().write().take_delta();
        painter.paint_and_update_textures(id, 1., [0., 0., 0., 1.], &jobs, &delta, vec![], window);
        unsafe { DwmFlush().unwrap() };
    };
    paint(ViewportId::ROOT);
    assert_eq!(sample(window, 300, 300), [255, 0, 0]);
    texture.set_partial(
        [1, 1],
        ColorImage::filled([6, 6], Color32::GREEN),
        Default::default(),
    );
    paint(ViewportId::from_hash_of("closing_child"));
    paint(ViewportId::ROOT);
    assert_eq!(sample(window, 300, 300), [0, 255, 0]);
}

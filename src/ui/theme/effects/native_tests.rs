//! Exercise real DXGI surfaces and Win32 caption painting without loading user data.
mod resize;

use super::*;
use eframe::{egui_wgpu, wgpu};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWMWA_NCRENDERING_ENABLED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, SendMessageW, SetWindowLongW, GWL_STYLE, SIZE_MAXIMIZED, SIZE_RESTORED,
    WM_SIZE, WS_MAXIMIZE,
};
use winit::event_loop::EventLoop;
use winit::platform::windows::{with_direct_composition_window, EventLoopBuilderExtWindows};
use winit::window::Window;

fn native_frame_enabled(hwnd: HWND) -> bool {
    let mut enabled = BOOL::default();
    // SAFETY: DWM writes one BOOL to the supplied buffer.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_ENABLED,
            std::ptr::from_mut(&mut enabled).cast(),
            std::mem::size_of_val(&enabled) as u32,
        )
    }
    .unwrap();
    enabled.as_bool()
}

// Simulate maximization without taking over the monitor. Both Win32 and
// winit need to observe the transition.
fn set_maximized(hwnd: HWND, maximized: bool) {
    // SAFETY: the window belongs to this test thread.
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let (style, size) = if maximized {
            (style | WS_MAXIMIZE.0, SIZE_MAXIMIZED)
        } else {
            (style & !WS_MAXIMIZE.0, SIZE_RESTORED)
        };
        SetWindowLongW(hwnd, GWL_STYLE, style as i32);
        let _ = SendMessageW(
            hwnd,
            WM_SIZE,
            Some(WPARAM(size as usize)),
            Some(LPARAM(320 | (240 << 16))),
        );
    }
}

fn dx12_painter(
    ctx: &egui::Context,
    swapchain: wgpu::Dx12SwapchainKind,
) -> egui_wgpu::winit::Painter {
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    setup.native_adapter_selector = crate::gpu_backend::adapter_selector(0);
    setup
        .instance_descriptor
        .backend_options
        .dx12
        .presentation_system = swapchain;
    let config = egui_wgpu::WgpuConfiguration {
        wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    };
    pollster::block_on(egui_wgpu::winit::Painter::new(
        ctx.clone(),
        config,
        true,
        Default::default(),
    ))
}

fn handle(window: &Window) -> HWND {
    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw() else {
        unreachable!()
    };
    HWND(raw.hwnd.get() as _)
}

#[test]
#[ignore = "requires an interactive Windows 11 22H2+ desktop, DX12 and transparency enabled"]
fn window_effects_switch_on_live_dx12_surfaces() {
    let events = EventLoop::builder().with_any_thread(true).build().unwrap();
    for (viewer, swapchain) in [
        (false, wgpu::Dx12SwapchainKind::DxgiFromVisual),
        (true, wgpu::Dx12SwapchainKind::DxgiFromVisual),
        (false, wgpu::Dx12SwapchainKind::DxgiFromHwnd),
    ] {
        let supports_alpha = swapchain == wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let create = || {
            // The hidden test window never runs an application event loop.
            #[allow(deprecated)]
            events
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_decorations(viewer)
                        .with_transparent(true)
                        .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
                )
                .unwrap()
        };
        let window = Arc::new(if supports_alpha {
            with_direct_composition_window(create)
        } else {
            create()
        });
        let hwnd = handle(&window);
        let ctx = egui::Context::default();
        let mut painter = dx12_painter(&ctx, swapchain);
        let id = egui::ViewportId::ROOT;
        pollster::block_on(painter.set_window(id, Some(window.clone()))).unwrap();
        let state = painter.render_state().unwrap();
        assert_eq!(state.root_alpha.supported(), supports_alpha);
        let title_bar = if viewer {
            TitleBar::Native
        } else {
            TitleBar::Tabs
        };
        for (index, (kind, maximized, intensity)) in [
            (Effect::Off, true, 45),
            (Effect::Transparent, true, 50),
            (Effect::Transparent, false, 55),
            (Effect::Acrylic, false, 60),
            (Effect::Acrylic, true, 65),
            (Effect::Acrylic, true, 70),
            (Effect::Mica, true, 75),
            (Effect::Glass, true, 80),
            (Effect::Glass, false, 85),
            (Effect::Glass, true, 90),
            (Effect::Off, true, 95),
            (Effect::Mica, true, 100),
            (Effect::Mica, true, 100),
            (Effect::MicaAlt, true, 100),
            (Effect::MicaAlt, true, 0),
            (Effect::MicaAlt, true, 100),
            (Effect::Mica, true, 100),
            (Effect::Mica, false, 100),
            (Effect::MicaAlt, false, 100),
            (Effect::MicaAlt, false, 100),
            (Effect::Off, false, 100),
        ]
        .into_iter()
        .enumerate()
        {
            if window.is_maximized() != maximized {
                set_maximized(hwnd, maximized);
            }
            assert_eq!(window.is_maximized(), maximized);
            let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
            // Give every present a distinct size so a skipped or lost frame
            // cannot pass using the last successful presentation.
            let width = 320 + index as u32;
            painter.on_window_resized(id, width.try_into().unwrap(), 240_u32.try_into().unwrap());
            let requested = WindowEffects { kind, intensity };
            let enabled = kind != Effect::Off && intensity > 0;
            if supports_alpha && current(&ctx) == requested && kind == Effect::Mica && maximized {
                // Simulate Windows losing the current material and frame policy
                // on this test window while the selected settings stay the same.
                let before = super::state(&ctx, id).composition();
                native::apply(hwnd, title_bar, before, Default::default(), false).unwrap();
                assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_AUTO);
                if viewer {
                    poll_system_settings(&ctx);
                } else {
                    recheck_system(&ctx);
                }
            }
            if supports_alpha && current(&ctx) == requested && kind == Effect::MicaAlt {
                // Model a failed application after rollback. A later check
                // must restore the material without a new selection.
                let mut failed = super::state(&ctx, id);
                native::apply(
                    hwnd,
                    title_bar,
                    failed.composition(),
                    Default::default(),
                    false,
                )
                .unwrap();
                failed.issue = Some(Unavailable::Material);
                failed.retry_after = Some(Instant::now());
                ctx.data_mut(|data| data.insert_temp(id.0, failed));
                assert_eq!(current(&ctx).kind, Effect::Off);
                assert_eq!(native::current_backdrop(hwnd).unwrap(), DWMSBT_AUTO);
                poll_system_settings(&ctx);
            }
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&id).unwrap().maximized = Some(window.is_maximized());
            let output = ctx.run_ui(input, |ui| {
                let active = sync_root(
                    &ctx,
                    Some(hwnd),
                    &WindowAppearance {
                        effect: requested,
                        ..Default::default()
                    },
                    Some(&state.root_alpha),
                    title_bar,
                );
                let unavailable = !supports_alpha && enabled;
                assert_eq!(
                    issue(&ctx, kind),
                    unavailable.then_some(Unavailable::Renderer)
                );
                assert_eq!(active, supports_alpha && enabled);
                if active {
                    assert_eq!(current(&ctx), requested);
                }
                paint_backdrop(ui);
                ui.painter()
                    .rect_filled(ui.max_rect(), 0, bar(&ctx, egui::Color32::GRAY));
                ui.label("Test");
            });
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            painter.paint_and_update_textures(
                id,
                output.pixels_per_point,
                [0.0; 4],
                &primitives,
                &output.textures_delta,
                vec![],
                &window,
            );
            assert_eq!(state.root_alpha.supported(), supports_alpha);
            assert_eq!(
                egui_wgpu::winit::last_root_present_size(),
                Some([width, 240])
            );
            let expected = match (kind, supports_alpha && enabled) {
                (Effect::Acrylic, true) => DWMSBT_TRANSIENTWINDOW,
                (Effect::Mica, true) => DWMSBT_MAINWINDOW,
                (Effect::MicaAlt, true) => DWMSBT_TABBEDWINDOW,
                _ => DWMSBT_AUTO,
            };
            assert_eq!(native::current_backdrop(hwnd).unwrap(), expected);
            assert_eq!(
                native_frame_enabled(hwnd),
                viewer || !maximized || !supports_alpha || !enabled,
                "{kind:?}, maximized={maximized}, viewer={viewer}, swapchain={swapchain:?}"
            );
            assert_eq!(unsafe { GetWindowLongW(hwnd, GWL_STYLE) }, style);
        }
        if viewer {
            check_texture_updates_without_surface(&ctx, &mut painter, &window);
        }
    }
    resize::check_resize(&events);
}

fn check_texture_updates_without_surface(
    ctx: &egui::Context,
    painter: &mut egui_wgpu::winit::Painter,
    window: &Arc<Window>,
) {
    // A missing drawable must not lose atlas edits or leak discarded previews.
    let renderer = painter.render_state().unwrap().renderer;
    let root = egui::ViewportId::ROOT;
    painter.gc_viewports(&Default::default());
    let mut image = ctx.load_texture(
        "preview",
        egui::ColorImage::filled([8, 8], egui::Color32::BLUE),
        Default::default(),
    );
    let id = image.id();
    let paint = |painter: &mut egui_wgpu::winit::Painter| {
        let delta = ctx.tex_manager().write().take_delta();
        painter.paint_and_update_textures(root, 1., [0.; 4], &[], &delta, vec![], window);
    };
    paint(painter);
    assert!(renderer.read().texture(&id).is_some());
    pollster::block_on(painter.set_window(root, Some(window.clone()))).unwrap();
    image.set_partial(
        [2, 2],
        egui::ColorImage::filled([1, 1], egui::Color32::RED),
        Default::default(),
    );
    paint(painter);
    assert!(renderer.read().texture(&id).is_some());
    painter.gc_viewports(&Default::default());
    drop(image);
    paint(painter);
    assert!(renderer.read().texture(&id).is_none());
}

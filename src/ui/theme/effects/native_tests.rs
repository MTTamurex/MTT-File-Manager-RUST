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
    DWMSBT_TRANSIENTWINDOW, DWMWA_NCRENDERING_ENABLED, DWMWA_SYSTEMBACKDROP_TYPE,
    DWM_SYSTEMBACKDROP_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, SendMessageW, SetWindowLongW, GWL_STYLE, SIZE_MAXIMIZED, SIZE_RESTORED,
    WM_SIZE, WS_MAXIMIZE,
};
use winit::event_loop::EventLoop;
use winit::platform::windows::{with_direct_composition_window, EventLoopBuilderExtWindows};
use winit::window::Window;

fn backdrop(hwnd: HWND) -> DWM_SYSTEMBACKDROP_TYPE {
    let mut value = DWM_SYSTEMBACKDROP_TYPE::default();
    // SAFETY: native window and correctly sized output live for the call.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_mut(&mut value).cast(),
            std::mem::size_of_val(&value) as u32,
        )
    }
    .unwrap();
    value
}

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
        for (index, (kind, maximized)) in [
            (Effect::Off, true),
            (Effect::Transparent, true),
            (Effect::Transparent, false),
            (Effect::Acrylic, false),
            (Effect::Acrylic, true),
            (Effect::Acrylic, true),
            (Effect::Mica, true),
            (Effect::Glass, true),
            (Effect::Glass, false),
            (Effect::Glass, true),
            (Effect::Off, true),
            (Effect::Mica, true),
            (Effect::MicaAlt, true),
            (Effect::Mica, true),
            (Effect::Mica, false),
            (Effect::MicaAlt, false),
            (Effect::Off, false),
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
            let requested = WindowEffects {
                kind,
                intensity: (45 + index as u8 * 5).min(100),
            };
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&id).unwrap().maximized = Some(window.is_maximized());
            let output = ctx.run_ui(input, |ui| {
                let active = sync_root(
                    &ctx,
                    Some(hwnd),
                    requested,
                    Some(&state.root_alpha),
                    title_bar,
                );
                let unavailable = !supports_alpha && kind != Effect::Off;
                assert_eq!(
                    issue(&ctx, kind),
                    unavailable.then_some(Unavailable::Renderer)
                );
                assert_eq!(active, supports_alpha && kind != Effect::Off);
                if active {
                    assert_eq!(current(&ctx), requested);
                }
                paint_glass(ui);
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
            let expected = match kind {
                Effect::Acrylic if supports_alpha => DWMSBT_TRANSIENTWINDOW,
                Effect::Mica if supports_alpha => DWMSBT_MAINWINDOW,
                Effect::MicaAlt if supports_alpha => DWMSBT_TABBEDWINDOW,
                _ => DWMSBT_AUTO,
            };
            assert_eq!(backdrop(hwnd), expected);
            assert_eq!(
                native_frame_enabled(hwnd),
                viewer || !maximized || !supports_alpha || kind == Effect::Off,
                "{kind:?}, maximized={maximized}, viewer={viewer}, swapchain={swapchain:?}"
            );
            assert_eq!(unsafe { GetWindowLongW(hwnd, GWL_STYLE) }, style);
        }
    }
    resize::check_resize(&events);
}

use super::*;
use crate::infrastructure::windows::owned_surface::{self, Anchor, Layout};
use live_resize::Pixels;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, ScreenToClient, SIMPLEREGION};
use windows::Win32::UI::Shell::SetWindowSubclass;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindow, GetWindowLongW, GetWindowRect, IsWindow,
    SendMessageW, SetWindowPos, GWL_STYLE, GW_CHILD, GW_HWNDLAST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, WINDOWPOS, WINDOW_EX_STYLE, WS_CHILD, WS_DISABLED, WS_POPUP,
};

pub(super) fn hidden_owner() -> HWND {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("static"),
            w!(""),
            WS_POPUP,
            0,
            0,
            80,
            32,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    }
}

fn pixels(data: &[u8], size: [u32; 2]) -> Pixels<'_> {
    Pixels {
        data,
        size,
        capacity: [128, 48],
        format: TextureFormat::Bgra8Unorm,
    }
}

unsafe extern "system" fn paint_subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    handle(hwnd, msg, wp, lp).unwrap_or_else(|| unsafe { DefSubclassProc(hwnd, msg, wp, lp) })
}

#[test]
fn opaque_drag_image_reuses_padded_rows_and_retires_before_the_final_paint() {
    // A hidden owner and an existing child stand in for the manager and video.
    let owner = hidden_owner();
    unsafe {
        let video = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("static"),
            w!(""),
            WS_CHILD,
            0,
            0,
            24,
            16,
            Some(owner),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(SetWindowSubclass(owner, Some(paint_subclass), 1, 0).as_bool());
        let data = vec![0x50; 512 * 48];
        assert!(bitmap::Layer::prepare(owner, None, pixels(&data, [129, 32])).is_none());
        assert!(bitmap::Layer::prepare(owner, None, pixels(&data[..64], [80, 32])).is_none());
        let mut layer = bitmap::Layer::prepare(owner, None, pixels(&data, [80, 32])).unwrap();
        assert!(layer.show());
        assert_eq!(GetWindow(owner, GW_CHILD).unwrap(), video);
        let preview = GetWindow(video, GW_HWNDLAST).unwrap();
        assert_ne!(preview, video);
        assert_ne!(GetWindowLongW(preview, GWL_STYLE) as u32 & WS_DISABLED.0, 0);
        for [width, height] in [[67, 29], [98, 40], [80, 32]] {
            layer =
                bitmap::Layer::prepare(owner, Some(layer), pixels(&data, [width, height])).unwrap();
            assert!(layer.show());
            assert_eq!(layer.size, [width, height]);
            let mut rect = RECT::default();
            GetClientRect(preview, &mut rect).unwrap();
            assert_eq!([rect.right as u32, rect.bottom as u32], [128, 48]);
            GetWindowRect(preview, &mut rect).unwrap();
            let mut corner = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            assert!(ScreenToClient(owner, &mut corner).as_bool());
            assert_eq!([corner.x as u32, corner.y as u32], [width, height]);
        }
        PHASE.set(Phase::Drag(Target::Bitmap));
        assert!(Pending::Bitmap(layer).publish(owner));
        end(owner);
        assert!(PHASE.get() == Phase::Reconfigure);
        SendMessageW(owner, WM_PAINT, None, None);
        assert!(IsWindow(Some(preview)).as_bool());
        assert!(PHASE.get() == Phase::Refresh(FINAL_PAINTS));
        SendMessageW(owner, WM_PAINT, None, None);
        assert!(!IsWindow(Some(preview)).as_bool());
        for remaining in (1..FINAL_PAINTS).rev() {
            assert!(PHASE.get() == Phase::Refresh(remaining));
            SendMessageW(owner, WM_PAINT, None, None);
        }
        assert!(PHASE.get() == Phase::Idle);
        assert!(IsWindow(Some(video)).as_bool());
        DestroyWindow(owner).unwrap();
    }
}

#[test]
fn swapchain_resumes_after_each_drag_then_stops_requesting_paints() {
    let owner = hidden_owner();
    unsafe {
        assert!(SetWindowSubclass(owner, Some(paint_subclass), 1, 0).as_bool());
        for _ in 0..2 {
            PHASE.set(Phase::Drag(Target::Swapchain));
            end(owner);
            for remaining in (1..=3).rev() {
                assert!(PHASE.get() == Phase::Refresh(remaining));
                SendMessageW(owner, WM_PAINT, None, None);
            }
            assert!(PHASE.get() == Phase::Idle);
            assert!(handle(owner, WM_PAINT, WPARAM(0), LPARAM(0)).is_none());
        }
        DestroyWindow(owner).unwrap();
    }
}

#[test]
#[ignore = "requires the Windows DX12 software adapter (WARP)"]
fn repeated_dx12_resizes_restore_the_frame_latency_waits() {
    use eframe::wgpu;
    use raw_window_handle::{Win32WindowHandle, WindowsDisplayHandle};
    use std::num::NonZeroIsize;
    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;

    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::DX12;
    desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    let instance = wgpu::Instance::new(desc);
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
    let warp = adapters
        .iter()
        .find(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu)
        .expect("WARP adapter");
    let (device, _queue) = pollster::block_on(warp.request_device(&Default::default())).unwrap();
    for (latency, cancel) in [(1, false), (2, false), (3, false), (1, true), (2, true)] {
        let owner = hidden_owner();
        let hwnd = NonZeroIsize::new(owner.0 as isize).unwrap();
        // SAFETY: the hidden window belongs to this thread and outlives the surface.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(WindowsDisplayHandle::new().into()),
                raw_window_handle: Win32WindowHandle::new(hwnd).into(),
            })
        }
        .unwrap();
        let mut config = surface.get_default_config(warp, 80, 32).unwrap();
        for limit in [latency, 3, latency, 3, latency] {
            config.width = if limit == 3 { 512 } else { 80 };
            config.desired_maximum_frame_latency = limit;
            surface.configure(&device, &config);
            if cancel && limit == 3 {
                // A newer size can supersede the deferred frame before Present.
                for _ in 0..2 {
                    match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(frame)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => drop(frame),
                        other => panic!("failed to acquire resize frame: {other:?}"),
                    }
                }
            }
        }
        // SAFETY: the surface owns the handle. No frames are submitted, so
        // every available signal belongs to the configured queue capacity.
        unsafe {
            let native = surface.as_hal::<wgpu::hal::api::Dx12>().unwrap();
            let handle = native.waitable_handle().unwrap();
            for _ in 0..latency {
                assert_eq!(WaitForSingleObject(handle, 0), WAIT_OBJECT_0);
            }
            assert_eq!(WaitForSingleObject(handle, 0), WAIT_TIMEOUT);
        }
        drop(surface);
        unsafe { DestroyWindow(owner).unwrap() };
    }
}

#[test]
fn mismatched_frame_is_discarded_without_covering_the_window() {
    let owner = hidden_owner();
    let layer = bitmap::Layer::prepare(owner, None, pixels(&[0; 512 * 48], [81, 32])).unwrap();
    assert!(!Pending::Bitmap(layer).publish(owner));
    unsafe {
        assert!(GetWindow(owner, GW_CHILD).is_err());
        DestroyWindow(owner).unwrap();
    }
}

#[test]
fn cancellation_or_a_scale_change_releases_the_pending_frame() {
    let owner = hidden_owner();
    for msg in [WM_CANCELMODE, WM_DPICHANGED] {
        let layer = bitmap::Layer::prepare(owner, None, pixels(&[0; 512 * 48], [80, 32])).unwrap();
        PENDING.set(Some(Pending::Bitmap(layer)));
        PHASE.set(Phase::Drag(Target::Bitmap));
        assert!(handle(owner, msg, WPARAM(0), LPARAM(0)).is_none());
        assert!(PENDING.take().is_none());
        assert!(PHASE.get() == Phase::Idle);
        assert!(unsafe { GetWindow(owner, GW_CHILD) }.is_err());
    }
    unsafe { DestroyWindow(owner).unwrap() };
}

#[test]
fn teardown_during_a_queued_repaint_drops_the_visible_child() {
    let owner = hidden_owner();
    let layer = bitmap::Layer::prepare(owner, None, pixels(&[0; 512 * 48], [80, 32])).unwrap();
    PHASE.set(Phase::Drag(Target::Bitmap));
    assert!(Pending::Bitmap(layer).publish(owner));
    end(owner);
    assert!(PHASE.get() == Phase::Reconfigure);
    let preview = unsafe { GetWindow(owner, GW_CHILD) }.unwrap();
    reset();
    assert!(PHASE.get() == Phase::Idle);
    assert!(!unsafe { IsWindow(Some(preview)) }.as_bool());
    assert!(handle(owner, WM_PAINT, WPARAM(0), LPARAM(0)).is_none());
    unsafe { DestroyWindow(owner).unwrap() };
}

#[test]
fn video_uses_the_new_right_anchor_and_clip_when_native_size_catches_up() {
    let owner = hidden_owner();
    unsafe {
        let video = CreateWindowExW(
            Default::default(),
            w!("static"),
            w!(""),
            WS_POPUP,
            0,
            0,
            90,
            16,
            Some(owner),
            None,
            None,
            None,
        )
        .unwrap();
        let layout = Layout {
            position: (-14, 2),
            size: (90, 16),
            client_size: (80, 32),
            anchor: Anchor::TopRight,
        };
        owned_surface::place(video, owner, layout);
        let resize = WINDOWPOS {
            hwnd: owner,
            cx: 110,
            cy: 32,
            ..Default::default()
        };
        owned_surface::on_owner_pos_changing(owner, &resize, true);
        // The early egui pass knows the new width, while Win32 still reports 80.
        owned_surface::place(
            video,
            owner,
            Layout {
                position: (16, 2),
                client_size: (110, 32),
                ..layout
            },
        );
        let mut region = RECT::default();
        assert_eq!(GetWindowRgnBox(video, &mut region), SIMPLEREGION);
        assert_eq!(region.left, 14);
        SetWindowPos(
            owner,
            None,
            0,
            0,
            110,
            32,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .unwrap();
        owned_surface::on_prepared_resize(owner);
        let mut rect = RECT::default();
        GetWindowRect(video, &mut rect).unwrap();
        let mut top_left = POINT {
            x: rect.left,
            y: rect.top,
        };
        assert!(ScreenToClient(owner, &mut top_left).as_bool());
        assert_eq!((top_left.x, top_left.y), (16, 2));
        assert_eq!(GetWindowRgnBox(video, &mut region).0, 0);
        owned_surface::untrack(video);
        DestroyWindow(owner).unwrap();
    }
}

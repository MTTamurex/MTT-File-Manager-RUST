use super::overlay_pixel_regions;
use crate::infrastructure::windows::owned_surface::Anchor;
use crate::infrastructure::windows::surface_region::Cutout;
use eframe::egui;

fn popup_overlay(rect: egui::Rect) -> crate::ui::video_overlay::VideoOverlay {
    crate::ui::video_overlay::VideoOverlay {
        rect,
        corner_radius: 6.0,
        round_to_pixels: false,
    }
}

#[test]
fn converts_overlay_intersection_to_video_local_pixels() {
    let video = egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(300.0, 150.0));
    let overlay_rect = egui::Rect::from_min_max(egui::pos2(250.0, 25.0), egui::pos2(350.0, 100.0));

    assert_eq!(
        overlay_pixel_regions(video, &[popup_overlay(overlay_rect)], 1.5),
        vec![Cutout {
            left: 225,
            top: -38,
            right: 375,
            bottom: 75,
            corner_diameter: 18,
        }]
    );
}

#[test]
fn window_cutout_matches_the_inside_stroke_at_fractional_scale() {
    let video = egui::Rect::from_min_size(egui::pos2(40., 25.), egui::vec2(300., 180.));
    let frame = egui::Rect::from_min_max(egui::pos2(51.5, 43.5), egui::pos2(178.5, 102.5));
    let mut overlay = popup_overlay(frame);
    overlay.round_to_pixels = true;
    let cut = overlay_pixel_regions(video, &[overlay], 2.5)[0];
    assert_eq!((cut.left, cut.top), (29, 47));
    assert_eq!((cut.right, cut.bottom), (346, 194));
}

#[test]
fn ignores_overlays_outside_video() {
    let video = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(200.0, 100.0));
    let overlay_rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(20.0, 20.0));

    assert!(overlay_pixel_regions(video, &[popup_overlay(overlay_rect)], 1.25).is_empty());
}

#[cfg(target_os = "windows")]
mod native {
    use super::*;
    use crate::ui::components::mpv_preview::VideoSurface;
    use windows::core::w;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::SystemServices::{SS_BLACKRECT, SS_TYPEMASK};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, GWL_STYLE,
        WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD, WS_CLIPCHILDREN, WS_VISIBLE,
    };

    struct SurfaceFixture {
        surface: VideoSurface,
    }

    impl SurfaceFixture {
        fn new() -> Self {
            let parent = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("static"),
                    w!(""),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    640,
                    480,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("create hidden test parent")
            };
            let mut surface = VideoSurface::new();
            surface.main_hwnd = Some(parent);
            surface.popup = false;
            surface.mpv_hwnd = Some(super::super::create_surface_window(parent, false).unwrap());
            Self { surface }
        }

        fn style(&self) -> u32 {
            unsafe { GetWindowLongPtrW(self.surface.hwnd().unwrap(), GWL_STYLE) as u32 }
        }
    }

    impl Drop for SurfaceFixture {
        fn drop(&mut self) {
            self.surface.destroy();
            unsafe {
                let _ = DestroyWindow(self.surface.main_hwnd().unwrap());
            }
        }
    }

    #[test]
    fn native_surface_starts_hidden_with_black_background() {
        let fixture = SurfaceFixture::new();
        assert_ne!(fixture.style() & WS_CHILD.0, 0);
        assert_ne!(fixture.style() & WS_CLIPCHILDREN.0, 0);
        assert_eq!(fixture.style() & WS_VISIBLE.0, 0);
        assert_eq!(fixture.style() & SS_TYPEMASK.0, SS_BLACKRECT.0);

        let mut bounds = RECT::default();
        unsafe { GetWindowRect(fixture.surface.hwnd().unwrap(), &mut bounds).unwrap() };
        assert_eq!(bounds.right - bounds.left, 1);
        assert_eq!(bounds.bottom - bounds.top, 1);
    }

    #[test]
    fn native_surface_follows_scale_changes_even_with_the_same_logical_rect() {
        let mut fixture = SurfaceFixture::new();
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(200.0, 120.0));
        for scale in [1.0, 1.5, 2.0] {
            ctx.set_pixels_per_point(scale);
            let _ = ctx.run_ui(Default::default(), |ui| {
                fixture.surface.sync_rect(ui, rect, Anchor::TopLeft)
            });
            let mut bounds = RECT::default();
            unsafe { GetWindowRect(fixture.surface.hwnd().unwrap(), &mut bounds).unwrap() };
            assert_eq!(bounds.right - bounds.left, (200.0 * scale) as i32);
        }
    }

    #[test]
    fn native_surface_only_shows_after_layout_and_can_be_restored() {
        let mut fixture = SurfaceFixture::new();
        fixture.surface.set_visible(true);
        assert_eq!(fixture.style() & WS_VISIBLE.0, 0);

        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(320.0, 180.0));
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            fixture.surface.sync_rect(ui, rect, Anchor::TopLeft);
        });
        assert_eq!(fixture.style() & WS_VISIBLE.0, 0);
        fixture.surface.set_visible(true);
        assert_ne!(fixture.style() & WS_VISIBLE.0, 0);

        fixture.surface.set_visible(false);
        assert_eq!(fixture.style() & WS_VISIBLE.0, 0);
        fixture.surface.set_visible(true);
        assert_ne!(fixture.style() & WS_VISIBLE.0, 0);
    }

    #[test]
    fn shutdown_hides_surface_before_stopping_playback_resources() {
        use crate::ui::components::mpv_preview::MpvPreview;
        use std::cell::Cell;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, WM_SHOWWINDOW};

        struct HideProbe {
            running: Arc<AtomicBool>,
            running_when_hidden: Cell<Option<bool>>,
        }

        unsafe extern "system" fn observe_hide(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            _id: usize,
            data: usize,
        ) -> LRESULT {
            if message == WM_SHOWWINDOW && wparam.0 == 0 {
                let probe = &*(data as *const HideProbe);
                probe
                    .running_when_hidden
                    .set(Some(probe.running.load(Ordering::Acquire)));
            }
            DefSubclassProc(hwnd, message, wparam, lparam)
        }

        let fixture = SurfaceFixture::new();
        let mut preview = MpvPreview::new("video.mp4".into());
        let parent = fixture.surface.main_hwnd().unwrap();
        let child = super::super::create_surface_window(parent, false).unwrap();
        preview.surface.main_hwnd = Some(parent);
        preview.surface.mpv_hwnd = Some(child);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            preview.surface.sync_rect(
                ui,
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0)),
                Anchor::TopLeft,
            );
        });
        preview.first_frame_ready.store(true, Ordering::Release);
        preview.event_thread_running.store(true, Ordering::Release);
        preview.set_visibility(true);
        assert_ne!(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 } & WS_VISIBLE.0,
            0
        );

        let probe = HideProbe {
            running: preview.event_thread_running.clone(),
            running_when_hidden: Cell::new(None),
        };
        assert!(unsafe {
            SetWindowSubclass(
                child,
                Some(observe_hide),
                1,
                &probe as *const HideProbe as usize,
            )
        }
        .as_bool());

        preview.shutdown();

        assert_eq!(probe.running_when_hidden.get(), Some(true));
        assert!(!preview.event_thread_running.load(Ordering::Acquire));
        assert!(!preview.is_visible);
        assert!(!preview.first_frame_ready.load(Ordering::Acquire));
        assert!(!unsafe { IsWindow(Some(child)) }.as_bool());
        preview.shutdown();
    }

    #[test]
    fn preview_applies_visibility_requested_before_surface_creation() {
        use crate::ui::components::mpv_preview::MpvPreview;

        let fixture = SurfaceFixture::new();
        let mut preview = MpvPreview::new("video.mp4".into());
        preview.set_visibility(true);

        let parent = fixture.surface.main_hwnd().unwrap();
        let child = super::super::create_surface_window(parent, false).unwrap();
        preview.surface.main_hwnd = Some(parent);
        preview.surface.mpv_hwnd = Some(child);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            preview.surface.sync_rect(
                ui,
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0)),
                Anchor::TopLeft,
            );
        });

        preview.set_visibility(true);
        let style = unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 };
        assert_eq!(style & WS_VISIBLE.0, 0);
        preview.restore_from_overlay();
        let style = unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 };
        assert_eq!(style & WS_VISIBLE.0, 0);

        preview
            .first_frame_ready
            .store(true, std::sync::atomic::Ordering::Release);
        preview.set_visibility(true);
        let style = unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 };
        assert_ne!(style & WS_VISIBLE.0, 0);

        preview.hide_for_overlay();
        assert_eq!(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 } & WS_VISIBLE.0,
            0
        );
        preview.restore_from_overlay();
        assert_ne!(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 } & WS_VISIBLE.0,
            0
        );
    }

    #[test]
    #[ignore = "requires libmpv D3D11 output and a Windows desktop"]
    fn real_d3d11_startup_releases_visibility_after_playback_restart() {
        use crate::ui::components::mpv_preview::MpvPreview;
        use std::sync::atomic::Ordering;
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        };

        let fixture = SurfaceFixture::new();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("frame.bmp");
        // A generated image exercises the real video output without an external
        // encoder, personal media, or a checked-in binary fixture.
        image::RgbImage::from_pixel(64, 64, image::Rgb([20, 40, 60]))
            .save(&path)
            .unwrap();
        let mut preview = MpvPreview::new(path.clone());
        let mpv = Arc::new(
            mpv::Mpv::with_initializer(|init| {
                init.set_option("config", false)?;
                init.set_option("load-scripts", false)?;
                init.set_option("vo", "gpu")?;
                init.set_option("gpu-api", "d3d11")?;
                init.set_option("gpu-context", "d3d11")?;
                init.set_option("pause", true)?;
                Ok(())
            })
            .unwrap(),
        );
        preview.surface.main_hwnd = fixture.surface.main_hwnd();
        preview.surface.ensure_child_window(&mpv);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            preview.surface.sync_rect(
                ui,
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 180.0)),
                Anchor::TopLeft,
            );
        });
        preview.mpv = Some(mpv.clone());
        preview.start_event_loop_internal(mpv.clone(), ctx);
        preview.set_visibility(true);
        let child = preview.surface.hwnd().unwrap();
        assert_eq!(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 } & WS_VISIBLE.0,
            0
        );

        let generation = preview.begin_file_load();
        mpv.command("loadfile", &[path.to_str().unwrap()]).unwrap();
        preview.finish_file_load(generation, true);

        let deadline = Instant::now() + Duration::from_secs(15);
        while !preview.first_frame_ready.load(Ordering::Acquire) && Instant::now() < deadline {
            // MPV's native parent hook needs the owning thread's message loop.
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            preview.first_frame_ready.load(Ordering::Acquire),
            "MPV did not reach PlaybackRestart while its host was hidden"
        );
        assert_eq!(mpv.get_property::<String>("current-vo").unwrap(), "gpu");
        preview.set_visibility(true);
        assert_ne!(
            unsafe { GetWindowLongPtrW(child, GWL_STYLE) as u32 } & WS_VISIBLE.0,
            0
        );
    }

    #[test]
    fn popup_surface_is_owned_and_follows_the_owner_client_area() {
        use crate::infrastructure::windows::owned_surface;
        use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, GDI_REGION_TYPE};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClientRect, GetParent, GetWindow, SetWindowPos, GW_OWNER, SWP_NOACTIVATE,
            SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WINDOWPOS, WS_POPUP,
        };

        let owner = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("static"),
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                640,
                480,
                None,
                None,
                None,
                None,
            )
            .expect("create hidden test owner")
        };
        let mut surface = VideoSurface::new();
        surface.main_hwnd = Some(owner);
        surface.popup = true;
        let popup = super::super::create_surface_window(owner, true).unwrap();
        surface.mpv_hwnd = Some(popup);

        let style = unsafe { GetWindowLongPtrW(popup, GWL_STYLE) as u32 };
        assert_ne!(style & WS_POPUP.0, 0);
        assert_eq!(style & WS_CHILD.0, 0);
        assert_eq!(unsafe { GetWindow(popup, GW_OWNER) }.unwrap(), owner);

        let client_size = || {
            let mut client = RECT::default();
            unsafe { GetClientRect(owner, &mut client).unwrap() };
            (client.right, client.bottom)
        };
        let bounds = || {
            let mut bounds = RECT::default();
            unsafe { GetWindowRect(popup, &mut bounds).unwrap() };
            (
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
            )
        };
        let (width, height) = client_size();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, height as f32),
            )),
            ..Default::default()
        };
        // Docked to the right edge: its right side is 20 px from the client's.
        let rect = egui::Rect::from_min_size(
            egui::pos2((width - 340) as f32, 30.0),
            egui::vec2(320.0, 180.0),
        );
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(input, |ui| surface.sync_rect(ui, rect, Anchor::TopRight));
        let origin = surface.client_origin().unwrap();
        assert_eq!(bounds(), (origin.0 + width - 340, origin.1 + 30, 320, 180));

        // The owner's WM_MOVE/WM_SIZE handler re-projects it without an egui
        // pass: moved and 200 px wider, it keeps the distance to the right edge.
        unsafe {
            SetWindowPos(
                owner,
                None,
                100,
                50,
                840,
                480,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        owned_surface::on_owner_geometry(owner);
        let origin = surface.client_origin().unwrap();
        let (width, _) = client_size();
        assert_eq!(bounds(), (origin.0 + width - 340, origin.1 + 30, 320, 180));

        // Narrower than the video: the part outside the client area is clipped.
        unsafe {
            SetWindowPos(
                owner,
                None,
                100,
                50,
                300,
                480,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        owned_surface::on_owner_geometry(owner);
        let (width, _) = client_size();
        let mut region = RECT::default();
        assert_ne!(
            unsafe { GetWindowRgnBox(popup, &mut region) },
            GDI_REGION_TYPE(0)
        );
        assert_eq!((region.left, region.right), (340 - width, 320));

        // A size change hosts it as a child for the duration of the transition.
        let style = || unsafe { GetWindowLongPtrW(popup, GWL_STYLE) as u32 };
        let resize = WINDOWPOS {
            hwnd: owner,
            x: 100,
            y: 50,
            cx: 900,
            cy: 480,
            ..Default::default()
        };
        owned_surface::on_owner_pos_changing(owner, &resize, true);
        assert_ne!(style() & WS_CHILD.0, 0);
        assert_eq!(style() & WS_POPUP.0, 0);
        assert_eq!(unsafe { GetParent(popup) }.unwrap(), owner);
        owned_surface::end_size_transition(owner, true);
        assert_ne!(style() & WS_CHILD.0, 0, "still inside the size/move loop");
        // Hidden owners keep the child too; show it off-screen to settle.
        owned_surface::end_size_transition(owner, false);
        assert_ne!(style() & WS_CHILD.0, 0, "owner is hidden");
        unsafe {
            SetWindowPos(
                owner,
                None,
                -20000,
                -20000,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .unwrap();
        }
        owned_surface::end_size_transition(owner, false);
        assert_ne!(style() & WS_POPUP.0, 0);
        assert_eq!(style() & WS_CHILD.0, 0);
        assert_eq!(unsafe { GetWindow(popup, GW_OWNER) }.unwrap(), owner);

        surface.destroy();
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }
}

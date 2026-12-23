//! Verify that the visible right edge follows the client, including when a
//! larger DirectComposition buffer is reused after shrinking the window.
use super::*;
use egui::{pos2, Color32, Rect, ViewportId};
use egui_wgpu::winit::{last_root_present_size, live_resize};

pub(super) fn check(
    ctx: &egui::Context,
    painter: &mut egui_wgpu::winit::Painter,
    window: &Arc<Window>,
) {
    let id = ViewportId::ROOT;
    let height = 550u32;
    let background = [0., 0., 1., 1.];
    let position = |width: u32| unsafe {
        SetWindowPos(
            handle(window),
            Some(HWND_TOPMOST),
            72,
            48,
            width as i32,
            height as i32,
            SWP_NOACTIVATE,
        )
        .unwrap();
    };
    // Let the initial show animation finish over the white test background
    // before measuring the first resize.
    position(840);
    painter.on_window_resized(id, 840_u32.try_into().unwrap(), height.try_into().unwrap());
    painter.paint_and_update_textures(id, 1., background, &[], &Default::default(), vec![], window);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(400) {
        unsafe { DwmFlush().unwrap() };
        if sample(window, 834, 160) == [0, 0, 255] {
            break;
        }
    }
    assert_eq!(sample(window, 834, 160), [0, 0, 255]);
    for width in [890u32, 950, 845, 1050] {
        let previous = last_root_present_size();
        let (_, frame) = live_resize::prepare(live_resize::Target::Swapchain, || {
            painter.on_window_resized(id, width.try_into().unwrap(), height.try_into().unwrap());
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(
                    pos2(0., 0.),
                    pos2(width as f32, height as f32),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let right = ui.max_rect().right();
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(right - 12., 0.), pos2(right, height as f32)),
                    0,
                    Color32::RED,
                );
            });
            let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            painter.paint_and_update_textures(
                id,
                output.pixels_per_point,
                background,
                &jobs,
                &output.textures_delta,
                vec![],
                window,
            );
        });
        assert_eq!(last_root_present_size(), previous);
        let Some(live_resize::Frame::Swapchain(frame)) = frame else {
            panic!("missing deferred DX12 frame");
        };
        assert_eq!(frame.size, [width, height]);
        crate::infrastructure::windows::window_subclass::wait_for_compositor();
        position(width);
        frame.present();
        assert_eq!(last_root_present_size(), Some([width, height]));
        // DwmFlush can return for an interval already in progress. Check the
        // presented image after the next complete composition interval.
        unsafe {
            DwmFlush().unwrap();
            DwmFlush().unwrap();
        }
        let edge = width as i32;
        assert_eq!(sample(window, edge - 6, 160), [255, 0, 0], "width={width}");
        assert_eq!(sample(window, edge - 18, 160), [0, 0, 255], "width={width}");
    }
}

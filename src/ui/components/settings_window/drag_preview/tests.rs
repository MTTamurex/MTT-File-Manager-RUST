use super::*;
use crate::ui::video_overlay::{self, WindowOverlay};
use egui::{pos2, vec2, Color32, Event, Rect, Shape};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, SendMessageW, GWL_EXSTYLE,
    HTTRANSPARENT, WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_POPUP,
};

#[test]
fn preview_keeps_the_frame_and_scrolled_content_together_on_direction_changes() {
    let ctx = egui::Context::default();
    let size = vec2(400., 240.);
    let bounds = Rect::from_min_size(egui::Pos2::ZERO, size);
    for left in [120., 140., 160., 140., 120., 100., 120.] {
        let dialog = Rect::from_min_size(pos2(left, 50.), size);
        let mut shapes = PaintList::default();
        shapes.add(dialog, Shape::rect_filled(dialog, 10., Color32::GRAY));
        shapes.add(
            dialog.shrink(20.),
            Shape::rect_filled(dialog.shrink(10.), 0., Color32::WHITE),
        );
        let input = egui::RawInput {
            screen_rect: Some(bounds),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| paint(ui, &shapes, dialog, Color32::BLACK));
        let rects: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|entry| match &entry.shape {
                Shape::Rect(r) => Some((r.rect, r.fill, entry.clip_rect)),
                _ => None,
            })
            .collect();
        assert_eq!(rects[0].1, Color32::BLACK);
        assert_eq!(rects[1], (bounds, Color32::GRAY, bounds));
        assert_eq!(
            rects[2],
            (bounds.shrink(10.), Color32::WHITE, bounds.shrink(20.))
        );
    }
}

struct OffscreenWindow(HWND);

impl OffscreenWindow {
    fn new(title: &str) -> Self {
        let title: Vec<_> = title.encode_utf16().chain(Some(0)).collect();
        // This test thread owns both windows. Keep them outside the desktop.
        Self(unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                -24000,
                -24000,
                1600,
                960,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        })
    }
}

impl Drop for OffscreenWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
#[ignore = "requires a Windows desktop with DWM cloaking"]
fn moving_preview_replaces_the_cutout_only_between_press_and_release() {
    let owner = OffscreenWindow::new("Owner");
    let preview = OffscreenWindow::new(native::TITLE);
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    // Supply the offscreen viewport in place of eframe's swapchain.
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        assert_eq!(viewport.ids.this, viewport_id());
        assert_eq!(viewport.builder.transparent, Some(false));
        let mut input = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                viewport.builder.inner_size.unwrap(),
            )),
            ..Default::default()
        };
        input
            .viewports
            .insert(viewport.ids.this, Default::default());
        let _ = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
    });
    let video = Rect::from_min_max(pos2(1120., 200.), pos2(1460., 400.));
    let draw = |events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600., 960.))),
            predicted_dt: 0.25,
            events,
            ..Default::default()
        };
        let mut rect = Rect::NOTHING;
        let mut cuts = Vec::new();
        let output = ctx.run_ui(input, |ui| {
            video_overlay::begin_frame(&ctx);
            video_overlay::set_video_rect(ui, video);
            let mut overlay = None;
            let frame = egui::Frame::window(&ctx.global_style()).inner_margin(0.);
            let response = super::super::geometry::window(&ctx, None)
                .frame(frame)
                .show(&ctx, |ui| {
                    ui.set_min_size(ui.available_size());
                    overlay = WindowOverlay::from_body(ui, frame);
                })
                .unwrap()
                .response;
            rect = response.rect;
            if show(&ctx, &response, owner.0, Color32::BLACK) {
                overlay = None;
            }
            cuts = video_overlay::current_rects(&ctx, overlay);
        });
        (
            rect,
            cuts,
            output.viewport_output.contains_key(&viewport_id()),
        )
    };
    for _ in 0..3 {
        draw(vec![]);
    }
    let (initial, cuts, active) = draw(vec![]);
    assert!(!active);
    assert_eq!(cuts[0].rect, initial);
    let origin = initial.center_top() + vec2(0., 24.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(!draw(vec![Event::PointerMoved(origin)]).2);
    let (_, cuts, active) = draw(vec![button(origin, true)]);
    assert!(active && cuts.len() == 1);
    let first = native::active(owner.0).unwrap();
    assert_eq!(first.hwnd, preview.0);
    assert_eq!(first.phase, Phase::Handoff);
    assert!(first.fits(initial.size(), 1.0));
    assert!(!first.fits(initial.size(), 1.5));
    assert!(!first.fits(initial.size() + vec2(1., 0.), 1.0));
    assert!(native::active(preview.0).is_none());
    let style = unsafe { GetWindowLongPtrW(preview.0, GWL_EXSTYLE) } as u32;
    assert_eq!(
        style & (WS_EX_NOACTIVATE | WS_EX_LAYERED).0,
        WS_EX_NOACTIVATE.0
    );
    let hit = unsafe { SendMessageW(preview.0, WM_NCHITTEST, None, None) };
    assert_eq!(hit.0, HTTRANSPARENT as i32 as isize);

    // The previous cutout is removed with the preview still covering it.
    let (_, cuts, active) = draw(vec![Event::PointerMoved(origin - vec2(10., 0.))]);
    assert!(active && cuts.is_empty());
    let expected = native::position(owner.0, initial.min, ctx.pixels_per_point()).unwrap();
    let mut actual = RECT::default();
    unsafe { GetWindowRect(preview.0, &mut actual).unwrap() };
    assert_eq!((actual.left, actual.top), (expected.x, expected.y));
    assert!(matches!(
        native::active(owner.0).unwrap().phase,
        Phase::Moving { .. }
    ));

    let mut pos = origin;
    for dx in [20., 40., 60., 40., 20., 0., -20., -40., -20.] {
        pos = origin + vec2(dx, 0.);
        let (rect, cuts, active) = draw(vec![Event::PointerMoved(pos)]);
        assert!(active && cuts.is_empty());
        assert_eq!(rect.left(), initial.left() + dx);
        let expected = native::position(owner.0, rect.min, ctx.pixels_per_point()).unwrap();
        let mut actual = RECT::default();
        unsafe { GetWindowRect(preview.0, &mut actual).unwrap() };
        assert_eq!((actual.left, actual.top), (expected.x, expected.y));
    }
    let (rect, cuts, active) = draw(vec![button(pos, false)]);
    assert!(active);
    assert_eq!(native::active(owner.0).unwrap().phase, Phase::Released);
    assert_eq!(cuts[0].rect, rect);
    let (_, cuts, active) = draw(vec![]);
    assert!(active);
    assert!(matches!(
        native::active(owner.0).unwrap().phase,
        Phase::Restoring { .. }
    ));
    assert_eq!(cuts[0].rect, rect);
    let (_, cuts, active) = draw(vec![]);
    assert!(active);
    assert_eq!(native::active(owner.0).unwrap().phase, Phase::Cloaked);
    assert_eq!(cuts[0].rect, rect);
    draw(vec![button(pos, true)]);
    let reused = native::active(owner.0).unwrap();
    assert_eq!(reused.hwnd, preview.0);
    assert_eq!(reused.phase, Phase::Handoff);
    assert!(draw(vec![Event::PointerMoved(origin)]).1.is_empty());
    draw(vec![button(origin, false)]);
    // An immediate mouse exit must still leave the restored frame covered.
    assert!(draw(vec![Event::PointerMoved(pos2(1., 1.))]).2);
    assert!(!draw(vec![]).2);
    drop(preview);
    assert!(native::active(owner.0).is_none());
}

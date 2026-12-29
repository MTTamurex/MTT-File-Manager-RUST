use super::*;
use crate::ui::components::settings_window;
use crate::ui::video_overlay::{self, WindowOverlay};
use egui::{pos2, vec2, Color32, Event, Rect, Shape};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, SendMessageW, SetWindowPos,
    GWL_EXSTYLE, HTTRANSPARENT, NCCALCSIZE_PARAMS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, WM_NCCALCSIZE, WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_POPUP,
};

mod tooltips;
mod windows_over_video;

fn button(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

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

#[test]
fn redraw_keeps_the_outer_stroke_inside_the_original_pixel_bounds() {
    let ctx = egui::Context::default();
    // At 125%, moving a centered panel can change 650.47px into 650.55px.
    let size = vec2(650., 260.) / 1.25;
    let bounds = Rect::from_min_size(egui::Pos2::ZERO, size);
    let rect = Rect::from_min_size(pos2(477.59375, 100.), size + vec2(0.4375, 0.));
    let mut shapes = PaintList::default();
    shapes.add(
        rect.expand(12.),
        Shape::Vec(vec![
            Shape::rect_filled(rect.expand(12.), 8., Color32::BLACK),
            Shape::rect_filled(rect, 8., Color32::GRAY),
        ]),
    );
    let input = egui::RawInput {
        screen_rect: Some(bounds),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| paint(ui, &shapes, rect, Color32::BLACK));
    let Shape::Vec(parts) = &output.shapes[1].shape else {
        panic!("missing window frame");
    };
    assert!(matches!(&parts[1], Shape::Rect(frame) if frame.rect == bounds));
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
fn preview_covers_the_top_pixel_reserved_by_the_undecorated_shadow() {
    // Reproduce winit's undecorated shadow on the test window.
    unsafe extern "system" fn shadow(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_NCCALCSIZE && wp.0 != 0 {
            let rect = &mut (*(lp.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            rect.top += 1;
            rect.bottom += 1;
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
    let owner = OffscreenWindow::new("Owner");
    let preview = OffscreenWindow::new(native::TITLE);
    let inset = || {
        let mut outer = RECT::default();
        unsafe { GetWindowRect(preview.0, &mut outer).unwrap() };
        let client = native::position(preview.0, egui::Pos2::ZERO, 1.).unwrap();
        (client.x - outer.left, client.y - outer.top)
    };
    unsafe {
        assert!(SetWindowSubclass(preview.0, Some(shadow), 2, 0).as_bool());
        SetWindowPos(
            preview.0,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )
        .unwrap();
    }
    assert_eq!(inset(), (0, 1));
    let origin = native::position(owner.0, pos2(100., 100.), 1.).unwrap();
    native::prepare(owner.0, "move".into(), origin, vec2(640., 360.), 1., 8.).unwrap();
    assert_eq!(inset(), (0, 0));
}

fn install_renderer(ctx: &egui::Context) {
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
}

fn redraw(ctx: &egui::Context, child: &egui::ViewportOutput) -> egui::FullOutput {
    let mut input = egui::RawInput {
        viewport_id: viewport_id(),
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            child.builder.inner_size.unwrap(),
        )),
        ..Default::default()
    };
    input.viewports.insert(viewport_id(), Default::default());
    let paint = child.viewport_ui_cb.as_ref().unwrap();
    ctx.run_ui(input, |ui| paint(ui))
}

#[test]
#[ignore = "requires a Windows desktop with DWM cloaking"]
fn moving_preview_replaces_the_cutout_only_between_press_and_release() {
    let owner = OffscreenWindow::new("Owner");
    let preview = OffscreenWindow::new(native::TITLE);
    let ctx = egui::Context::default();
    install_renderer(&ctx);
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
            settings_window::render_settings_backdrop(&ctx);
            video_overlay::set_video_rect(ui, video);
            let mut overlay = None;
            let frame = egui::Frame::window(&ctx.global_style()).inner_margin(0.);
            let response = settings_window::window_for_test(&ctx, None)
                .frame(frame)
                .show(&ctx, |ui| {
                    ui.set_min_size(ui.available_size());
                    overlay = WindowOverlay::from_body(ui, frame, Color32::BLACK);
                })
                .unwrap()
                .response;
            rect = response.rect;
            cuts = video_overlay::current_rects(&ctx, overlay, Some(owner.0));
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
    assert!(!draw(vec![Event::PointerMoved(origin)]).2);
    let (_, cuts, active) = draw(vec![button(origin, true)]);
    assert!(active && cuts.len() == 1);
    let first = native::active(owner.0).unwrap();
    assert_eq!(first.hwnd, preview.0);
    assert_eq!(first.phase, Phase::Handoff);
    assert!(first.fits(initial.size(), 1.0));
    assert!(first.fits(initial.size() + vec2(0.55, -0.55), 1.0));
    assert!(!first.fits(initial.size(), 1.5));
    assert!(!first.fits(initial.size() + vec2(1., 0.), 1.0));
    assert!(native::active(preview.0).is_none());
    let style = unsafe { GetWindowLongPtrW(preview.0, GWL_EXSTYLE) } as u32;
    assert_eq!(
        style & (WS_EX_NOACTIVATE | WS_EX_LAYERED).0,
        WS_EX_NOACTIVATE.0
    );
    let hit = unsafe { SendMessageW(preview.0, WM_NCHITTEST, None, None) };
    assert_eq!(hit.0, HTTRANSPARENT as isize);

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

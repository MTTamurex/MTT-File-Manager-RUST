use super::*;
use crate::ui::components::settings_ui::{context_with_icon_font, SettingsIcon};
use crate::ui::views::file_tooltip::{self, HoverCard};

fn card<'a>(folder: bool) -> HoverCard<'a> {
    HoverCard {
        name: if folder { "Folder" } else { "file.png" }.into(),
        icon: None,
        fallback_icon: if folder {
            SettingsIcon::Folder
        } else {
            SettingsIcon::File
        },
        kind: if folder { "Folder" } else { "PNG" }.into(),
        size: (!folder).then(|| "10 KB".into()),
        thumbnail: None,
        location: None,
        rows: vec![],
        tags: vec![],
    }
}

fn draw(
    ctx: &egui::Context,
    owner: Option<HWND>,
    card: &HoverCard,
    pointer: Event,
) -> (Vec<VideoOverlay>, egui::FullOutput) {
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280., 760.))),
        predicted_dt: 0.25,
        events: vec![pointer],
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(1.25);
    let mut cuts = Vec::new();
    let output = ctx.run_ui(input, |ui| {
        video_overlay::begin_frame(ctx);
        file_tooltip::show(ui, "row".into(), card);
        // A different tooltip still needs its own cutout.
        egui::Tooltip::always_open(ctx.clone(), ui.layer_id(), "hint".into(), pos2(790., 220.))
            .show(|ui| ui.label("Hint"));
        video_overlay::set_video_rect(ui, Rect::from_min_max(pos2(540., 80.), pos2(980., 300.)));
        cuts = video_overlay::current_rects(ctx, None, owner);
    });
    (cuts, output)
}

fn has_label(output: &egui::FullOutput, label: &str) -> bool {
    output
        .shapes
        .iter()
        .any(|entry| matches!(&entry.shape, Shape::Text(text) if text.galley.text() == label))
}

#[test]
fn a_file_tooltip_without_video_stays_in_the_main_window() {
    let ctx = context_with_icon_font();
    install_renderer(&ctx);
    let file = card(false);
    let show = || {
        let input = egui::RawInput {
            events: vec![Event::PointerMoved(pos2(100., 120.))],
            predicted_dt: 0.25,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            video_overlay::begin_frame(&ctx);
            file_tooltip::show(ui, "row".into(), &file);
            let cuts = video_overlay::current_rects(&ctx, None, Some(HWND::default()));
            assert!(cuts.is_empty());
        })
    };
    show();
    let output = show();
    assert!(has_label(&output, &file.name));
    assert!(!output.viewport_output.contains_key(&viewport_id()));
}

#[test]
fn without_a_native_preview_the_card_and_other_tooltips_keep_their_cutouts() {
    let ctx = context_with_icon_font();
    let file = card(false);
    let paint = || draw(&ctx, None, &file, Event::PointerMoved(pos2(350., 120.)));
    paint();
    let (cuts, output) = paint();
    assert_eq!(cuts.len(), 2);
    assert!(has_label(&output, &file.name));
    assert!(has_label(&output, "Hint"));
    assert!(!output.viewport_output.contains_key(&viewport_id()));
}

#[test]
#[ignore = "requires a Windows desktop with DWM cloaking"]
fn hover_card_follows_the_pointer_without_a_video_cutout_and_refreshes_on_change() {
    for folder in [false, true] {
        let owner = OffscreenWindow::new("Owner");
        let preview = OffscreenWindow::new(native::TITLE);
        let ctx = context_with_icon_font();
        install_renderer(&ctx);
        let thumbnail = ctx.load_texture(
            "thumbnail",
            egui::ColorImage::filled([128, 64], Color32::BLUE),
            Default::default(),
        );
        let mut card = card(folder);
        let at = |card: &HoverCard, x| {
            draw(
                &ctx,
                Some(owner.0),
                card,
                Event::PointerMoved(pos2(x, 120.)),
            )
        };
        at(&card, 20.);
        let (cuts, output) = at(&card, 20.);
        assert_eq!(cuts.len(), 1);
        assert!(has_label(&output, &card.name));
        assert!(!output.viewport_output.contains_key(&viewport_id()));

        // Cover the last in-window frame during transfer, then keep a single
        // preview even when the same card crosses the video edge again.
        let layer = egui::Tooltip::tooltip_id("row".into(), 0);
        let initial = ctx.memory(|m| m.area_rect(layer)).unwrap();
        let mut phase = None;
        for x in [375., 335., 275., 40., 415., 375.] {
            let (cuts, output) = at(&card, x);
            assert_eq!(cuts.len(), 1);
            assert!(cuts[0].rect.left() > 750.);
            assert!(has_label(&output, "Hint"));
            assert!(!has_label(&output, &card.name));
            assert!(output.viewport_output.contains_key(&viewport_id()));
            let active = native::active(owner.0).unwrap();
            assert_eq!(active.hwnd, preview.0);
            assert_eq!(active.handle, layer);
            assert!(matches!(active.phase, Phase::Tooltip(_)));
            let rect = if phase.is_none() {
                initial
            } else {
                ctx.memory(|m| m.area_rect(layer)).unwrap()
            };
            assert_eq!(*phase.get_or_insert(active.phase), active.phase);
            let point = native::position(owner.0, rect.min, 1.25).unwrap();
            let mut bounds = RECT::default();
            unsafe { GetWindowRect(preview.0, &mut bounds).unwrap() };
            assert_eq!((bounds.left, bounds.top), (point.x, point.y));
        }

        let before = native::active(owner.0).unwrap();
        card.kind = "Changed".into();
        let (_, output) = at(&card, 375.);
        let changed = native::active(owner.0).unwrap();
        assert_ne!(changed.phase, before.phase);
        assert_eq!(changed.size_px, before.size_px);
        let image = redraw(&ctx, &output.viewport_output[&viewport_id()]);
        let subtitle = if folder {
            "Changed"
        } else {
            "Changed · 10 KB"
        };
        assert!(has_label(&image, subtitle));

        card.thumbnail = Some(&thumbnail);
        let (cuts, output) = at(&card, 375.);
        let updated = native::active(owner.0).unwrap();
        assert_eq!(cuts.len(), 1);
        assert_ne!(updated.phase, changed.phase);
        assert!(updated.size_px.y > before.size_px.y);
        let image = redraw(&ctx, &output.viewport_output[&viewport_id()]);
        assert!(image
            .shapes
            .iter()
            .any(|s| s.shape.texture_id() == thumbnail.id()));
        let (cuts, output) = draw(&ctx, Some(owner.0), &card, Event::PointerGone);
        assert_eq!(cuts.len(), 1);
        assert!(!output.viewport_output.contains_key(&viewport_id()));
    }
}

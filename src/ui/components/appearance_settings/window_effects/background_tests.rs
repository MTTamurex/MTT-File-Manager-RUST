use super::*;
use egui::{Event, Pos2};

fn click(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn choose(ctx: &egui::Context, prefs: &mut WindowAppearance, label: &str) {
    let mut frame = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                predicted_dt: 0.25,
                ..Default::default()
            },
            |ui| {
                controls(ui, &mut prefs.effect);
                background_controls(ui, prefs);
            },
        )
    };
    let _ = frame(vec![]);
    let output = frame(vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing option: {label}"));
    for pressed in [true, false] {
        let _ = frame(vec![Event::PointerMoved(pos), click(pos, pressed)]);
    }
}

#[test]
fn source_and_fit_preserve_the_file_and_independent_effect_controls() {
    let ctx = egui::Context::default();
    let mut prefs = WindowAppearance::default();
    prefs.effect.kind = Effect::MicaAlt;
    prefs.effect.intensity = 85;
    prefs.background.path = "image.png".into();
    prefs.background.blur = 36;
    let original = prefs.clone();
    for (current, next) in [
        (
            "settings.window_background_system",
            "settings.window_background_image",
        ),
        (
            "settings.window_background_fill",
            "settings.window_background_contain",
        ),
        (
            "settings.window_background_contain",
            "settings.window_background_stretch",
        ),
        (
            "settings.window_background_image",
            "settings.window_background_system",
        ),
    ] {
        choose(&ctx, &mut prefs, &t!(current));
        choose(&ctx, &mut prefs, &t!(next));
    }
    assert_eq!(prefs.background.fit, ImageFit::Stretch);
    prefs.background.fit = ImageFit::Fill;
    assert_eq!(prefs, original);
}

#[test]
fn blur_slider_is_live_and_reports_release_independently_of_intensity() {
    let ctx = egui::Context::default();
    let mut prefs = WindowAppearance::default();
    prefs.effect.kind = Effect::Transparent;
    prefs.background.source = BackgroundSource::Image;
    prefs.background.path = "image.png".into();
    let mut frame = |events| {
        let mut response = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                controls(ui, &mut prefs.effect);
                response = background_controls(ui, &mut prefs);
            },
        );
        (response.unwrap(), prefs.background.blur)
    };
    let start = frame(vec![]).0.rect.left_center() + egui::vec2(10., 0.);
    let end = start + egui::vec2(180., 0.);
    frame(vec![Event::PointerMoved(start), click(start, true)]);
    let (drag, blur) = frame(vec![Event::PointerMoved(end)]);
    assert!(drag.dragged() && blur > 50);
    let (release, final_blur) = frame(vec![click(end, false)]);
    assert!(release.drag_stopped());
    assert_eq!(blur, final_blur);
    assert_eq!(prefs.effect.intensity, WindowEffects::default().intensity);
}

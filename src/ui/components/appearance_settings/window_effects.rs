use crate::app::ImageViewerApp;
use crate::domain::window_effects::{Effect, WindowEffects};
use crate::ui::components::settings_ui::{self, Card, SettingRow, SettingsIcon};
use crate::ui::theme::effects::{self, Unavailable};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(card: &mut Card<'_>, app: &mut ImageViewerApp) {
    let previous = app.window_effects;
    card.row(|ui| {
        let slider = SettingRow::new(&t!("settings.window_effects"))
            .icon(SettingsIcon::Layers)
            .description(&t!("settings.window_effects_hint"))
            .stacked(ui, |ui| controls(ui, &mut app.window_effects));
        let released = slider.as_ref().is_some_and(egui::Response::drag_stopped);
        if previous != app.window_effects || (released && app.window_effects_dirty) {
            app.save_window_effects(slider.as_ref().is_some_and(egui::Response::dragged));
            ui.ctx().request_repaint();
        }
    });
}

fn controls(ui: &mut egui::Ui, prefs: &mut WindowEffects) -> Option<egui::Response> {
    let modes = [
        (Effect::Off, t!("settings.window_effect_off")),
        (
            Effect::Transparent,
            t!("settings.window_effect_transparent"),
        ),
        (Effect::Acrylic, "Acrylic".into()),
        (Effect::Mica, "Mica".into()),
        (Effect::MicaAlt, "Mica Alt".into()),
        (Effect::Glass, t!("settings.window_effect_glass")),
    ];
    let selected = modes
        .iter()
        .position(|(kind, _)| *kind == prefs.kind)
        .unwrap_or(0);
    egui::ComboBox::from_id_salt("window_effect")
        .width(ui.available_width().min(240.0))
        .selected_text(modes[selected].1.as_ref())
        .show_ui(ui, |ui| {
            for (kind, label) in &modes {
                ui.selectable_value(&mut prefs.kind, *kind, label.as_ref());
            }
        });
    if prefs.kind == Effect::Off {
        return None;
    }

    ui.add_space(8.0);
    settings_ui::hint(ui, &t!("settings.window_effect_strength"));
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(60.0, 240.0);
            ui.add(
                egui::Slider::new(&mut prefs.intensity, 0..=100)
                    .suffix("%")
                    .trailing_fill(true),
            )
        })
        .inner;
    if let Some(reason) = effects::issue(ui.ctx(), prefs.kind) {
        let message = match reason {
            Unavailable::Renderer => t!("settings.window_effect_renderer"),
            Unavailable::WindowsSettings => t!("settings.window_effect_system"),
            Unavailable::Material => t!("settings.window_effect_material"),
        };
        ui.add_space(4.0);
        settings_ui::warning_hint(ui, &message);
    }
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_slider_is_only_visible_for_active_choices() {
        let ctx = egui::Context::default();
        let mut prefs = WindowEffects::default();
        for kind in [
            Effect::Off,
            Effect::Transparent,
            Effect::Acrylic,
            Effect::Mica,
            Effect::MicaAlt,
            Effect::Glass,
            Effect::Off,
        ] {
            prefs.kind = kind;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(controls(ui, &mut prefs).is_some(), kind != Effect::Off);
            });
            assert_eq!(prefs.intensity, WindowEffects::default().intensity);
        }
    }

    #[test]
    fn switching_between_mica_variants_preserves_the_selected_intensity() {
        let ctx = egui::Context::default();
        let mut prefs = WindowEffects {
            kind: Effect::Mica,
            intensity: 100,
        };
        let click = |prefs: &mut WindowEffects, label: &str| {
            let mut frame = |events| {
                let input = egui::RawInput {
                    events,
                    predicted_dt: 0.25,
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    controls(ui, prefs);
                })
            };
            let _ = frame(vec![]);
            let pos = frame(vec![])
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing effect: {label}"));
            for pressed in [true, false] {
                let _ = frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        };
        for (current, next, expected) in [
            ("Mica", "Mica Alt", Effect::MicaAlt),
            ("Mica Alt", "Mica", Effect::Mica),
        ] {
            click(&mut prefs, current);
            click(&mut prefs, next);
            assert_eq!(prefs.kind, expected);
            assert_eq!(prefs.intensity, 100);
        }
    }
}

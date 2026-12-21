use crate::app::ImageViewerApp;
use crate::domain::window_effects::{
    BackgroundSource, Effect, ImageFit, WindowAppearance, WindowEffects,
};
use crate::ui::components::settings_ui::{self, Card, SettingRow, SettingsIcon};
use crate::ui::theme::effects::{self, Unavailable};
use eframe::egui;
use rust_i18n::t;
use std::borrow::Cow;
use std::path::Path;

pub(super) fn render(card: &mut Card<'_>, app: &mut ImageViewerApp) {
    let previous = app.window_effects.clone();
    card.row(|ui| {
        let sliders = SettingRow::new(&t!("settings.window_effects"))
            .icon(SettingsIcon::Layers)
            .description(&t!("settings.window_effects_hint"))
            .stacked(ui, |ui| {
                let intensity = controls(ui, &mut app.window_effects.effect);
                let blur = background_controls(ui, &mut app.window_effects);
                [intensity, blur]
            });
        let released = sliders.iter().flatten().any(egui::Response::drag_stopped);
        if previous != app.window_effects || (released && app.window_effects_dirty) {
            app.save_window_effects(sliders.iter().flatten().any(egui::Response::dragged));
            ui.ctx().request_repaint();
        }
    });
}

fn effect_selector(ui: &mut egui::Ui, selected: &mut Effect) {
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
    selector(ui, "window_effect", selected, &modes);
}

fn selector<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    salt: &'static str,
    selected: &mut T,
    modes: &[(T, Cow<'_, str>)],
) {
    let (_, label) = modes
        .iter()
        .find(|(kind, _)| kind == selected)
        .unwrap_or(&modes[0]);
    let id = ui.make_persistent_id(egui::IdSalt::new(salt));
    let button = settings_ui::combo_button(
        ui,
        id,
        label,
        egui::Popup::is_id_open(ui.ctx(), id.with("popup")),
        ui.available_width().min(240.0),
    );
    let popup = egui::Popup::menu(&button);
    let anchor = popup.get_anchor_rect().unwrap_or(button.rect);
    popup
        .width(button.rect.width())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(egui::style::StyleModifier::default())
        .show(|ui| {
            // An Area remembers its previous size. Give the list the space on
            // the larger side of the button so a stale height cannot force a
            // scrollbar after changing fonts, DPI or the window size.
            let screen = ui.ctx().content_rect();
            let room = (anchor.top() - screen.top()).max(screen.bottom() - anchor.bottom());
            let margin = egui::Frame::popup(ui.style()).total_margin().sum();
            ui.set_width((button.rect.width() - margin.x).max(1.0));
            ui.set_max_height((room - margin.y).max(1.0));
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating_allocated_width = scroll.bar_width + 4.0;
            egui::ScrollArea::vertical()
                .min_scrolled_height(0.0)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for (kind, label) in modes {
                        if ui
                            .selectable_value(selected, *kind, label.as_ref())
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                });
        });
}

fn percentage(ui: &mut egui::Ui, label: &str, value: &mut u8) -> egui::Response {
    ui.add_space(8.0);
    settings_ui::hint(ui, label);
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(60.0, 240.0);
        ui.add(
            egui::Slider::new(value, 0..=100)
                .suffix("%")
                .trailing_fill(true),
        )
    })
    .inner
}

fn controls(ui: &mut egui::Ui, prefs: &mut WindowEffects) -> Option<egui::Response> {
    effect_selector(ui, &mut prefs.kind);
    if prefs.kind == Effect::Off {
        return None;
    }
    let response = percentage(
        ui,
        &t!("settings.window_effect_strength"),
        &mut prefs.intensity,
    );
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

fn background_controls(ui: &mut egui::Ui, prefs: &mut WindowAppearance) -> Option<egui::Response> {
    let bg = &mut prefs.background;
    ui.add_space(8.0);
    settings_ui::hint(ui, &t!("settings.window_background_source"));
    selector(
        ui,
        "window_background_source",
        &mut bg.source,
        &[
            (
                BackgroundSource::System,
                t!("settings.window_background_system"),
            ),
            (
                BackgroundSource::Image,
                t!("settings.window_background_image"),
            ),
        ],
    );
    if bg.source != BackgroundSource::Image {
        return None;
    }

    ui.add_space(4.0);
    settings_ui::hint(ui, &t!("settings.window_background_hint"));
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("settings.window_background_choose")).clicked() {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter(
                    t!("settings.window_background_image"),
                    &["jpg", "jpeg", "png", "webp", "bmp"],
                )
                .pick_file()
            {
                bg.select_image(file.to_string_lossy().into_owned());
            }
        }
        if let Some(name) = Path::new(&bg.path).file_name() {
            ui.add(egui::Label::new(name.to_string_lossy()).truncate())
                .on_hover_text(&bg.path);
        }
    });
    if bg.path.is_empty() {
        return None;
    }

    ui.add_space(8.0);
    settings_ui::hint(ui, &t!("settings.window_background_fit"));
    selector(
        ui,
        "window_background_fit",
        &mut bg.fit,
        &[
            (ImageFit::Fill, t!("settings.window_background_fill")),
            (ImageFit::Fit, t!("settings.window_background_contain")),
            (ImageFit::Stretch, t!("settings.window_background_stretch")),
        ],
    );
    let response = percentage(ui, &t!("settings.window_background_blur"), &mut bg.blur);
    // Keep the controls in place when the load finishes during a drag.
    if !prefs.effect.active() {
        settings_ui::hint(ui, &t!("settings.window_background_inactive"));
    } else {
        match effects::image_status(ui.ctx()) {
            Some(effects::ImageStatus::Loading) => {
                settings_ui::hint(ui, &t!("settings.window_background_loading"));
            }
            Some(effects::ImageStatus::Failed) => {
                settings_ui::warning_hint(ui, &t!("settings.window_background_error"));
            }
            Some(effects::ImageStatus::TooLarge) => {
                settings_ui::warning_hint(ui, &t!("settings.window_background_too_large"));
            }
            _ => {}
        }
    }
    Some(response)
}

#[cfg(test)]
mod background_tests;
#[cfg(test)]
mod menu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_updates_during_the_drag_and_signals_release_without_another_edit() {
        let ctx = egui::Context::default();
        let mut prefs = WindowEffects {
            kind: Effect::MicaAlt,
            intensity: 60,
        };
        let mut frame = |events| {
            let mut slider = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    slider = controls(ui, &mut prefs);
                },
            );
            (slider.unwrap(), prefs)
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = frame(vec![]).0.rect.left_center() + egui::vec2(30., 0.);
        let end = start + egui::vec2(165., 0.);
        frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
        let (held, edited) = frame(vec![egui::Event::PointerMoved(end)]);
        assert!(held.dragged() && edited.intensity > 60);
        let (released, saved) = frame(vec![button(end, false)]);
        assert!(released.drag_stopped() && !released.dragged());
        assert_eq!(saved, edited);
        assert_eq!(saved.kind, Effect::MicaAlt);
    }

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

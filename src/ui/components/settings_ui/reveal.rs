//! A search destination belongs only to the page being laid out. Collect its
//! actual bounds, including wrapped text and controls, even when off screen.
use crate::ui::theme;
use eframe::egui;
use std::sync::OnceLock;

const TAG: &str = "settings_destination";

pub struct Target {
    key: &'static str,
    label: String,
    parent: Option<String>,
    jump: bool,
    rect: OnceLock<egui::Rect>,
    fallback: OnceLock<egui::Rect>,
}

impl Target {
    pub fn new(key: &'static str, parent: Option<&'static str>, jump: bool) -> Self {
        Self {
            key,
            label: rust_i18n::t!(key).into_owned(),
            parent: parent.map(|key| rust_i18n::t!(key).into_owned()),
            jump,
            rect: OnceLock::new(),
            fallback: OnceLock::new(),
        }
    }
}

pub fn scope(ui: &mut egui::Ui, destination: Option<Target>, render: impl FnOnce(&mut egui::Ui)) {
    let mut builder = egui::UiBuilder::new();
    if let Some(target) = destination {
        builder = builder.ui_stack_info(egui::UiStackInfo::default().with_tag_value(TAG, target));
    }
    // Keep the same widget IDs when the highlight disappears.
    ui.scope_builder(builder, render);
}

fn target(ui: &egui::Ui) -> Option<&Target> {
    ui.stack()
        .iter()
        .find_map(|node| node.tags().get_downcast(TAG))
}

pub fn jump_key(ui: &egui::Ui) -> Option<&'static str> {
    target(ui).filter(|t| t.jump).map(|t| t.key)
}

pub fn mark(ui: &egui::Ui, label: &str, rect: egui::Rect) {
    let Some(target) = target(ui) else { return };
    if label == target.label {
        let _ = target.rect.set(rect);
    } else if target.parent.as_deref() == Some(label) {
        let _ = target.fallback.set(rect);
    }
}

/// Resolve after layout: a parent can precede or follow a conditional control.
/// Keep highlighting after the jump, leaving manual scrolling alone.
pub fn highlight(ui: &egui::Ui) -> Option<egui::Rect> {
    let target = target(ui)?;
    let rect = *target.rect.get().or_else(|| target.fallback.get())?;
    ui.painter().rect_stroke(
        rect,
        6.0,
        egui::Stroke::new(2.0, theme::settings_colors(ui.ctx()).accent),
        egui::StrokeKind::Inside,
    );
    target.jump.then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::settings_ui::{self, SettingRow};
    use rust_i18n::t;

    #[test]
    fn nested_toggle_is_revealed_without_changing_its_value() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let parent = "settings.icon_pack";
            let child = "settings.icon_area_buttons";
            scope(ui, Some(Target::new(child, Some(parent), true)), |ui| {
                settings_ui::sub_header(ui, &t!(parent));
                ui.add_space(350.0);
                let mut enabled = false;
                settings_ui::toggle_row(ui, &t!(child), &mut enabled);
                assert!(!enabled);
                assert!(highlight(ui).unwrap().top() >= 350.0);
            });
        });
    }

    #[test]
    fn nested_destination_prefers_the_control_and_falls_back_to_its_parent_when_hidden() {
        let ctx = egui::Context::default();
        for visible in [false, true] {
            let _ = ctx.run_ui(Default::default(), |ui| {
                let parent = "settings.window_effects";
                let child = "settings.window_background_blur";
                let target = Target::new(child, Some(parent), true);
                scope(ui, Some(target), |ui| {
                    SettingRow::new(&t!(parent)).stacked(ui, |ui| {
                        ui.add_space(500.0);
                        if visible {
                            settings_ui::hint(ui, &t!(child));
                        }
                    });
                    let rect = highlight(ui).unwrap();
                    if visible {
                        assert!(rect.height() < 100.0);
                    } else {
                        assert!(rect.height() > 500.0);
                    }
                });
                assert!(highlight(ui).is_none());
            });
        }
    }
}

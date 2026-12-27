use crate::app::shortcuts::{
    capture_shortcut, ShortcutAction, ShortcutBindings, ShortcutCapture, ShortcutEditorState,
    ShortcutValidationError,
};
use crate::ui::components::settings_ui::{self, Group, SettingRow};
use crate::ui::held_keys;
use eframe::egui::{self, RichText};
use rust_i18n::t;

pub fn render_shortcut_settings_section(
    ui: &mut egui::Ui,
    shortcuts: &mut ShortcutBindings,
    editor_state: &mut ShortcutEditorState,
) -> bool {
    let mut changed = false;

    if let Some(action) = editor_state.capturing_action {
        let capture = capture_shortcut(ui.ctx());
        // A recorded key must not also activate a button or move focus.
        held_keys::consume_key_presses(ui.ctx(), |_, _, _| true);
        if let Some(capture) = capture {
            match capture {
                ShortcutCapture::Cancelled => editor_state.clear(),
                ShortcutCapture::Binding(binding) => {
                    match shortcuts.validate_candidate(action, binding) {
                        Ok(()) => {
                            shortcuts.set(action, binding);
                            editor_state.clear();
                            changed = true;
                        }
                        Err(err) => {
                            editor_state.message = Some(err);
                        }
                    }
                }
            }
        }
    }

    settings_ui::section_header(
        ui,
        &t!("settings.shortcuts"),
        &t!("settings.shortcuts_description"),
    );
    let title = t!("settings.shortcuts_reset_all");
    let reset = ui.add_enabled(
        shortcuts.any_customized(),
        egui::Button::new(title.as_ref()),
    );
    settings_ui::reveal::mark(ui, &title, reset.rect.expand(3.0));
    if reset.clicked() {
        shortcuts.reset_all();
        editor_state.clear();
        changed = true;
    }
    ui.add_space(settings_ui::SPACE_MD);
    Group::new(&t!("settings.group_shortcut_bindings"))
        .description(&t!("settings.shortcuts_reserved_note"))
        .show(ui, |card| {
            for action in ShortcutAction::CONFIGURABLE {
                changed |= card.row(|ui| render_action_row(ui, action, shortcuts, editor_state));
            }
        });
    changed
}

/// One action: its binding button (click to record a new one) and reset.
fn render_action_row(
    ui: &mut egui::Ui,
    action: ShortcutAction,
    shortcuts: &mut ShortcutBindings,
    editor_state: &mut ShortcutEditorState,
) -> bool {
    let is_capturing = editor_state.capturing_action == Some(action);
    let message = editor_state.message;
    let label = action_label(action);
    let (changed, ()) = SettingRow::new(&label).compact().show_with_body(
        ui,
        |ui| {
            let reset_error = shortcuts
                .validate_candidate(action, action.default_binding())
                .err();
            let reset_response = ui.add_enabled(
                !shortcuts.is_default(action) && reset_error.is_none(),
                egui::Button::new(t!("settings.shortcuts_reset")),
            );
            let reset_response = if let Some(error) = reset_error {
                reset_response.on_disabled_hover_text(validation_message(error))
            } else {
                reset_response
            };
            let mut changed = false;
            if reset_response.clicked() && shortcuts.reset(action).is_ok() {
                if is_capturing {
                    editor_state.clear();
                }
                changed = true;
            }
            let button_text = if is_capturing {
                RichText::new(t!("settings.shortcuts_press_binding")).strong()
            } else {
                RichText::new(shortcuts.label(action))
            };
            if ui
                .add_sized([220.0, 28.0], egui::Button::new(button_text))
                .clicked()
            {
                held_keys::reserve_activation_keys(ui.ctx());
                editor_state.begin_capture(action);
            }
            changed
        },
        |ui| {
            if !is_capturing {
                return;
            }
            settings_ui::hint(ui, &t!("settings.shortcuts_press_binding_hint"));
            if let Some(message) = message {
                ui.label(
                    RichText::new(validation_message(message)).color(ui.visuals().error_fg_color),
                );
            }
        },
    );
    changed
}

fn action_label(action: ShortcutAction) -> String {
    t!(action.translation_key()).to_string()
}

fn validation_message(message: ShortcutValidationError) -> String {
    match message {
        ShortcutValidationError::Conflict(action) => t!(
            "settings.shortcuts_error_conflict",
            action = action_label(action)
        )
        .to_string(),
        ShortcutValidationError::Reserved => t!("settings.shortcuts_error_reserved").to_string(),
        ShortcutValidationError::Unsupported => {
            t!("settings.shortcuts_error_unsupported").to_string()
        }
    }
}

#[cfg(test)]
mod tests;

use super::*;
use crate::app::command_palette::catalog::COMMANDS;

#[test]
fn every_command_has_distinct_translated_help_in_every_language() {
    let keys: std::collections::HashSet<_> =
        COMMANDS.iter().map(|command| command.help_key()).collect();
    assert_eq!(keys.len(), COMMANDS.len());
    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        for command in COMMANDS {
            let key = command.help_key();
            let text = t!(key, locale = locale);
            assert_ne!(text.as_ref(), key, "{locale}: {command:?}");
            assert!(!text.trim().is_empty());
            assert_ne!(text, t!(command.label_key(), locale = locale));
        }
    }
}

#[test]
fn keyboard_hints_follow_remappings_for_every_bindable_command() {
    let mut shortcuts = ShortcutBindings::default();
    for &command in COMMANDS {
        if let Some(action) = command.shortcut() {
            shortcuts.set(action, ShortcutBinding::ctrl_shift(eframe::egui::Key::K));
            let text = summary(command, &shortcuts);
            assert!(text.contains("Ctrl+Shift+K"), "{command:?}: {text}");
        }
    }
    assert_eq!(summary(Command::DualPanel, &shortcuts), "Ctrl+Shift+D");
    assert!(summary(Command::ClearSelection, &shortcuts).is_empty());
}

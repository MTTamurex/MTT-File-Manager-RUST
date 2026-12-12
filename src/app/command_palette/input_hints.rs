//! Discover existing input mappings without changing or inventing shortcuts.
use super::catalog::Command;
use crate::app::shortcuts::{ShortcutAction, ShortcutBinding, ShortcutBindings, ShortcutTrigger};
use rust_i18n::t;
use std::borrow::Cow;

pub(crate) fn binding_parts(
    binding: ShortcutBinding,
) -> ([Option<&'static str>; 3], Cow<'static, str>) {
    let trigger = match binding.trigger {
        ShortcutTrigger::ScrollUp => t!("command_palette.wheel_up"),
        ShortcutTrigger::ScrollDown => t!("command_palette.wheel_down"),
        ShortcutTrigger::Key(eframe::egui::Key::ArrowLeft) => "←".into(),
        ShortcutTrigger::Key(eframe::egui::Key::ArrowRight) => "→".into(),
        ShortcutTrigger::Key(eframe::egui::Key::ArrowUp) => "↑".into(),
        ShortcutTrigger::Key(eframe::egui::Key::ArrowDown) => "↓".into(),
        ShortcutTrigger::Key(eframe::egui::Key::Comma) => ",".into(),
        ShortcutTrigger::Key(key) => key.name().into(),
    };
    (
        [
            binding.ctrl.then_some("Ctrl"),
            binding.alt.then_some("Alt"),
            binding.shift.then_some("Shift"),
        ],
        trigger,
    )
}

fn binding_label(binding: ShortcutBinding) -> String {
    let (modifiers, trigger) = binding_parts(binding);
    let mut label = String::new();
    for modifier in modifiers.into_iter().flatten() {
        label.push_str(modifier);
        label.push('+');
    }
    label.push_str(&trigger);
    label
}

fn view_cycle(shortcuts: &ShortcutBindings) -> [ShortcutBinding; 2] {
    [
        shortcuts.get(ShortcutAction::NextViewMode),
        shortcuts.get(ShortcutAction::PreviousViewMode),
    ]
}

fn cycle_label([next, previous]: [ShortcutBinding; 2]) -> String {
    if next.is_scroll()
        && previous.is_scroll()
        && next.trigger != previous.trigger
        && (next.ctrl, next.alt, next.shift) == (previous.ctrl, previous.alt, previous.shift)
    {
        format!(
            "{}{}{}{}",
            if next.ctrl { "Ctrl+" } else { "" },
            if next.alt { "Alt+" } else { "" },
            if next.shift { "Shift+" } else { "" },
            t!("command_palette.wheel_both"),
        )
    } else {
        format!("{} / {}", binding_label(next), binding_label(previous))
    }
}

pub(crate) fn summary(command: Command, shortcuts: &ShortcutBindings) -> String {
    let direct = command.binding(shortcuts).map(binding_label);
    let extra = extra_input(command, shortcuts).map(|input| input.label().into_owned());
    match (direct, extra) {
        (Some(direct), Some(extra)) => format!("{direct}  ·  {extra}"),
        (direct, extra) => direct.or(extra).unwrap_or_default(),
    }
}

pub(crate) enum ExtraInput {
    Mouse(Cow<'static, str>),
    ViewCycle([ShortcutBinding; 2]),
}

impl ExtraInput {
    pub fn label(&self) -> Cow<'static, str> {
        match self {
            Self::Mouse(label) => label.clone(),
            Self::ViewCycle(bindings) => t!(
                "command_palette.cycle_binding",
                binding = cycle_label(*bindings)
            ),
        }
    }
}

pub(crate) fn extra_input(command: Command, shortcuts: &ShortcutBindings) -> Option<ExtraInput> {
    let label = match command {
        Command::Back => t!("command_palette.mouse_back"),
        Command::Forward => t!("command_palette.mouse_forward"),
        Command::NewTab => t!("command_palette.middle_folder"),
        Command::CloseTab => t!("command_palette.middle_tab"),
        Command::Grid | Command::Details | Command::Columns | Command::Miller => {
            return Some(ExtraInput::ViewCycle(view_cycle(shortcuts)));
        }
        _ => return None,
    };
    Some(ExtraInput::Mouse(label))
}

pub(crate) fn usage_help(command: Command, shortcuts: &ShortcutBindings) -> Option<String> {
    Some(match command {
        Command::Back => t!("command_palette.mouse_back_help").to_string(),
        Command::Forward => t!("command_palette.mouse_forward_help").to_string(),
        Command::NewTab => t!(
            "command_palette.middle_folder_help",
            binding = binding_label(shortcuts.get(ShortcutAction::NewTab)),
        )
        .to_string(),
        Command::CloseTab => t!("command_palette.middle_tab_help").to_string(),
        Command::Grid | Command::Details | Command::Columns | Command::Miller => {
            t!("command_palette.view_cycle_note").to_string()
        }
        Command::NextView | Command::PreviousView => {
            let [next, previous] = view_cycle(shortcuts);
            t!(
                "command_palette.view_cycle_help",
                next = binding_label(next),
                previous = binding_label(previous),
            )
            .to_string()
        }
        _ => return None,
    })
}

#[cfg(test)]
mod help_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_hints_remain_visible_when_keyboard_is_remapped() {
        let mut shortcuts = ShortcutBindings::default();
        shortcuts.set(
            ShortcutAction::GoBack,
            ShortcutBinding::ctrl(eframe::egui::Key::B),
        );
        let hint = summary(Command::Back, &shortcuts);
        assert!(hint.contains("Ctrl+B"));
        assert!(hint.contains(t!("command_palette.mouse_back").as_ref()));
        for command in [
            Command::Back,
            Command::Forward,
            Command::NewTab,
            Command::CloseTab,
        ] {
            assert!(usage_help(command, &shortcuts).is_some_and(|usage| !usage.is_empty()));
        }
        shortcuts.set(
            ShortcutAction::NewTab,
            ShortcutBinding::ctrl(eframe::egui::Key::N),
        );
        assert!(usage_help(Command::NewTab, &shortcuts)
            .unwrap()
            .contains("Ctrl+N"));
    }

    #[test]
    fn view_hints_reflect_current_cycle_bindings_not_direct_view_shortcuts() {
        let mut shortcuts = ShortcutBindings::default();
        assert!(
            summary(Command::Grid, &shortcuts).contains(t!("command_palette.wheel_both").as_ref())
        );
        shortcuts.set(
            ShortcutAction::NextViewMode,
            ShortcutBinding::ctrl_shift(eframe::egui::Key::G),
        );
        shortcuts.set(
            ShortcutAction::PreviousViewMode,
            ShortcutBinding::ctrl_shift(eframe::egui::Key::H),
        );
        for command in [
            Command::Grid,
            Command::Details,
            Command::Columns,
            Command::Miller,
        ] {
            let summary = summary(command, &shortcuts);
            assert!(summary.contains("Ctrl+Shift+G"));
            assert!(summary.contains("Ctrl+Shift+H"));
            assert!(command.binding(&shortcuts).is_none());
        }
        assert_eq!(
            Command::NextView.binding(&shortcuts),
            Some(shortcuts.get(ShortcutAction::NextViewMode))
        );
        assert_eq!(
            Command::PreviousView.binding(&shortcuts),
            Some(shortcuts.get(ShortcutAction::PreviousViewMode))
        );
    }
}

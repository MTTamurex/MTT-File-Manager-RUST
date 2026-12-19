use crate::application::context_menu::ContextMenuItem;
use rust_i18n::t;

pub(super) fn append_for_selection(items: &mut Vec<ContextMenuItem>, single_drive: bool) {
    items.extend(terminal(true));
    if single_drive {
        items.extend(command_prompt());
    }
}

pub(super) fn terminal(enabled: bool) -> [ContextMenuItem; 2] {
    let label = t!("context_menu.open_terminal");
    [
        ContextMenuItem::new(-80, label.as_ref())
            .with_svg_icon("terminal")
            .enabled(enabled),
        ContextMenuItem::new(-81, label)
            .with_svg_icon("terminal")
            .with_elevation_label(t!("context_menu.open_terminal_admin"))
            .enabled(enabled),
    ]
}

pub(super) fn command_prompt() -> [ContextMenuItem; 2] {
    let label = t!("context_menu.open_cmd");
    [
        ContextMenuItem::new(-405, label.as_ref())
            .with_command("open_cmd")
            .with_svg_icon("terminal"),
        ContextMenuItem::new(-406, label)
            .with_command("open_cmd_admin")
            .with_svg_icon("terminal")
            .with_elevation_label(t!("context_menu.open_cmd_admin")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_drive_adds_both_cmd_actions_after_terminal() {
        let mut items = Vec::new();
        append_for_selection(&mut items, true);
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [-80, -81, -405, -406]
        );
        assert!(items
            .iter()
            .all(|item| item.is_enabled && !item.show_in_overflow));

        let mut other = Vec::new();
        append_for_selection(&mut other, false);
        assert_eq!(other.len(), 2);
    }

    #[test]
    fn only_elevated_commands_mark_the_shared_label_with_a_shield() {
        for [regular, elevated] in [terminal(true), command_prompt()] {
            assert_eq!(regular.text, elevated.text);
            assert_eq!(regular.svg_icon_name, elevated.svg_icon_name);
            assert!(regular.elevation_label.is_none());
            assert_ne!(elevated.elevation_label.as_ref().unwrap(), &regular.text);
        }
        assert_eq!(terminal(true).map(|item| item.id), [-80, -81]);
        assert!(terminal(false).iter().all(|item| !item.is_enabled));
        let [cmd, admin] = command_prompt();
        assert_eq!(cmd.command_string.as_deref(), Some("open_cmd"));
        assert_eq!(admin.command_string.as_deref(), Some("open_cmd_admin"));
    }
}

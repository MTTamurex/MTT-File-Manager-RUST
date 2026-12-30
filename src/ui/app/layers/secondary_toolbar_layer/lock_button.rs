use crate::app::operations::folder_lock_ops::is_lockable_view_path;
use crate::app::ImageViewerApp;
use crate::domain::folder_lock::FolderLockScope;
use crate::domain::special_paths::is_virtual_path;
use crate::ui::widgets;
use eframe::egui;
use rust_i18n::t;

#[derive(Debug, PartialEq)]
enum Action {
    Lock(FolderLockScope),
    Unlock,
    Reset,
}

pub(super) fn show(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let path = &app.navigation_state.current_path;
    if !is_lockable_view_path(path) {
        ui.scope(|ui| {
            ui.disable();
            let _ = widgets::toggle_icon_button(
                ui,
                &mut app.svg_icon_manager,
                "lock_open",
                false,
                &t!("secondary_toolbar.lock_unavailable"),
            );
        });
        return;
    }

    let local = app.folder_locks.get(path).map(|view| view.scope);
    let locked = app.current_folder_locked;
    let tooltip = match local {
        Some(FolderLockScope::Editable) => t!("secondary_toolbar.editable_folder"),
        Some(_) => t!("secondary_toolbar.locked"),
        None => match app.inherited_lock_source() {
            Some(source) => t!("secondary_toolbar.lock_inherited_from", path = source),
            None => t!("secondary_toolbar.lock_folder"),
        },
    };
    let response = widgets::toggle_icon_button(
        ui,
        &mut app.svg_icon_manager,
        if locked { "lock" } else { "lock_open" },
        locked,
        &tooltip,
    );
    let action = egui::Popup::menu(&response)
        .id(ui.make_persistent_id("folder_lock_menu"))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            menu(
                ui,
                !is_virtual_path(path),
                local,
                app.inherited_lock_source(),
            )
        })
        .and_then(|response| response.inner);
    let changed = match action {
        Some(Action::Lock(scope)) => app.set_current_folder_lock(scope),
        Some(Action::Unlock) => app.remove_current_folder_lock(),
        Some(Action::Reset) => app.reset_current_folder_view(),
        None => false,
    };
    if changed {
        app.filter_items();
        app.sort_items();
    }
}

fn menu(
    ui: &mut egui::Ui,
    allow_tree: bool,
    local: Option<FolderLockScope>,
    parent: Option<&str>,
) -> Option<Action> {
    ui.set_min_width(260.0);
    if let (None, Some(source)) = (local, parent) {
        ui.set_max_width(420.0);
        ui.add(egui::Label::new(t!("secondary_toolbar.lock_inherited_from", path = source)).wrap());
        ui.separator();
        return ui
            .button(t!("secondary_toolbar.unlock_current_folder"))
            .clicked()
            .then_some(Action::Unlock);
    }

    if local == Some(FolderLockScope::Editable) {
        ui.small(t!("secondary_toolbar.editable_folder"));
        ui.separator();
    }
    let mut action = None;
    if ui
        .selectable_label(
            local == Some(FolderLockScope::CurrentFolder),
            t!("secondary_toolbar.lock_current_folder"),
        )
        .clicked()
    {
        action = Some(Action::Lock(FolderLockScope::CurrentFolder));
    }
    if allow_tree
        && ui
            .selectable_label(
                local == Some(FolderLockScope::Descendants),
                t!("secondary_toolbar.lock_with_descendants"),
            )
            .clicked()
    {
        action = Some(Action::Lock(FolderLockScope::Descendants));
    }
    if let Some(scope) = local {
        ui.separator();
        if scope.is_locked() && ui.button(t!("secondary_toolbar.unlock_folder")).clicked() {
            action = Some(Action::Unlock);
        }
        if let Some(source) = parent {
            if ui
                .button(t!("secondary_toolbar.inherit_lock"))
                .on_hover_text(t!("secondary_toolbar.lock_inherited_from", path = source))
                .clicked()
            {
                action = Some(Action::Reset);
            }
        } else if scope == FolderLockScope::Editable
            && ui.button(t!("secondary_toolbar.default_view")).clicked()
        {
            action = Some(Action::Reset);
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(local: Option<FolderLockScope>, parent: Option<&str>, label: &str) -> Option<Action> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |events| {
            let mut action = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = menu(ui, true, local, parent);
                },
            );
            (output, action)
        };
        let tree = frame(vec![]).0.platform_output.accesskit_update.unwrap();
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing control: {label}"))
            .1
            .bounds()
            .unwrap();
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        let events = |pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        assert_eq!(frame(events(true)).1, None);
        frame(events(false)).1
    }

    #[test]
    fn folder_lock_menu_unlocks_one_folder_and_allows_relocking_or_inheriting_again() {
        let parent = Some(r"C:\Folder");
        let editable = Some(FolderLockScope::Editable);
        assert_eq!(
            click(None, parent, &t!("secondary_toolbar.unlock_current_folder")),
            Some(Action::Unlock)
        );
        assert_eq!(
            click(
                editable,
                parent,
                &t!("secondary_toolbar.lock_current_folder")
            ),
            Some(Action::Lock(FolderLockScope::CurrentFolder))
        );
        assert_eq!(
            click(editable, parent, &t!("secondary_toolbar.inherit_lock")),
            Some(Action::Reset)
        );
        assert_eq!(
            click(editable, None, &t!("secondary_toolbar.default_view")),
            Some(Action::Reset)
        );
    }
}

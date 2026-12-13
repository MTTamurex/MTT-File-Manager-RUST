//! Tab commands act on the active main tab, like the tab strip menu. Folder-tree commands
//! act on the tree the sidebar shows: the active pane's, a panel tab in dual panel mode.
use crate::app::command_palette::catalog::Command;
use crate::app::ImageViewerApp;
use crate::tabs::TabAction;

pub(super) fn execute(app: &mut ImageViewerApp, command: Command) {
    let active = app.tab_manager.active_tab;
    let action = match command {
        Command::NextTab => return app.switch_main_tab(false),
        Command::PreviousTab => return app.switch_main_tab(true),
        Command::MoveTabLeft => return app.move_active_main_tab(true),
        Command::MoveTabRight => return app.move_active_main_tab(false),
        Command::DetachTab => return app.detach_main_tab(active),
        // The sidebar shows the active pane's tree; in dual panel mode that is a panel tab.
        Command::ExpandFolderTree | Command::CollapseFolderTree => {
            let action = if command == Command::ExpandFolderTree {
                TabAction::ExpandFolderTree
            } else {
                TabAction::CollapseFolderTree
            };
            let owner = app.active_tree_reveal_owner();
            let path = app.navigation_state.current_path.clone();
            return app.apply_tab_tree_action(owner, &path, action);
        }
        Command::DuplicateTab => TabAction::Duplicate,
        Command::CloseTabsLeft => TabAction::CloseLeft,
        Command::CloseTabsRight => TabAction::CloseRight,
        Command::TogglePinTab => TabAction::TogglePin,
        Command::SaveTabGroup => TabAction::SaveTabsAsGroup,
        Command::SyncFolderTree => TabAction::ToggleAutoExpandFolderTree,
        Command::PinQuickAccess => TabAction::PinQuickAccess,
        Command::UnpinQuickAccess => TabAction::UnpinQuickAccess,
        _ => unreachable!("only tab and folder-tree commands are dispatched here"),
    };
    app.main_tab_action(active, action);
}

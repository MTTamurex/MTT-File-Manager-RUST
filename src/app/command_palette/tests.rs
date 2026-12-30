use super::{
    availability::{disabled_reason, CommandContext},
    catalog::{Command, COMMANDS},
    CommandPaletteState,
};
use std::collections::HashSet;

#[test]
fn cleanup_requires_the_cached_drive_to_still_be_the_current_target() {
    use crate::domain::special_paths::COMPUTER_VIEW_ID;
    use std::path::{Path, PathBuf};

    let state = CommandPaletteState {
        cleanup_drive: Some(PathBuf::from(r"D:\")),
        ..Default::default()
    };
    let current = Path::new(COMPUTER_VIEW_ID);
    let mut selection = [PathBuf::from(r"D:\")].into_iter().collect();
    let target = super::disk_analysis::target_drive_root(current, &selection);
    assert!(state.cleanup_available_for(target.as_deref()));

    selection.clear();
    let target = super::disk_analysis::target_drive_root(current, &selection);
    assert!(!state.cleanup_available_for(target.as_deref()));

    selection.insert(PathBuf::from(r"E:\"));
    let target = super::disk_analysis::target_drive_root(current, &selection);
    assert!(!state.cleanup_available_for(target.as_deref()));
}

#[test]
fn catalog_has_unique_ids_and_translation_keys() {
    assert_eq!(
        COMMANDS.iter().collect::<HashSet<_>>().len(),
        COMMANDS.len()
    );
    assert_eq!(
        COMMANDS
            .iter()
            .map(|command| command.label_key())
            .collect::<HashSet<_>>()
            .len(),
        COMMANDS.len()
    );
}

#[test]
fn commands_show_current_bindings_including_the_fixed_panel_shortcut() {
    use crate::app::shortcuts::{ShortcutAction, ShortcutBinding, ShortcutBindings};
    let mut bindings = ShortcutBindings::default();
    let custom = ShortcutBinding::ctrl_shift(eframe::egui::Key::K);
    bindings.set(ShortcutAction::GlobalSearch, custom);
    assert_eq!(Command::GlobalSearch.binding(&bindings), Some(custom));
    assert_eq!(
        Command::DualPanel.binding(&bindings),
        Some(ShortcutBinding::ctrl_shift(eframe::egui::Key::D))
    );
    for (command, action) in [
        (Command::Settings, ShortcutAction::OpenSettings),
        (Command::InvertSelection, ShortcutAction::InvertSelection),
        (Command::Preview, ShortcutAction::TogglePreviewPanel),
        (Command::Sidebar, ShortcutAction::ToggleLeftSidebar),
        (Command::ToggleCommandBar, ShortcutAction::ToggleCommandBar),
        (Command::PreviewSelected, ShortcutAction::PreviewSelected),
        (Command::Copy, ShortcutAction::Copy),
        (Command::Cut, ShortcutAction::Cut),
        (Command::Paste, ShortcutAction::Paste),
        (Command::Delete, ShortcutAction::Delete),
    ] {
        assert_eq!(command.binding(&bindings), Some(action.default_binding()));
        bindings.set(action, custom);
        assert_eq!(command.binding(&bindings), Some(custom));
    }
}

#[test]
fn catalog_is_translated_in_every_supported_language() {
    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        for command in COMMANDS.iter() {
            for key in [command.label_key(), command.category_key()] {
                assert_ne!(
                    rust_i18n::t!(key, locale = locale).as_ref(),
                    key,
                    "{locale}: {key}"
                );
            }
        }
    }
}

#[test]
fn selection_navigation_and_locked_views_respect_context() {
    let mut context = CommandContext::default();
    for command in [
        Command::Rename,
        Command::Properties,
        Command::ClearSelection,
        Command::SelectAll,
        Command::Back,
        Command::Up,
    ] {
        assert!(disabled_reason(command, &context).is_some(), "{command:?}");
    }
    context.has_selection = true;
    context.has_items = true;
    context.can_rename = true;
    context.can_properties = true;
    context.can_back = true;
    context.can_up = true;
    for command in [
        Command::Rename,
        Command::Properties,
        Command::ClearSelection,
        Command::SelectAll,
        Command::Back,
        Command::Up,
    ] {
        assert!(disabled_reason(command, &context).is_none(), "{command:?}");
    }
    context.view_locked = true;
    for command in [
        Command::Grid,
        Command::Details,
        Command::Columns,
        Command::Miller,
        Command::NextView,
        Command::PreviousView,
    ] {
        assert_eq!(
            disabled_reason(command, &context),
            Some("command_palette.view_locked")
        );
    }
}

#[test]
fn tabs_and_virtual_locations_are_guarded() {
    let mut context = CommandContext {
        can_add_tab: true,
        tab_pinned: true,
        ..Default::default()
    };
    assert!(disabled_reason(Command::CloseTab, &context).is_some());
    assert!(disabled_reason(Command::ReopenTab, &context).is_some());
    assert!(disabled_reason(Command::CreateFolder, &context).is_some());
    context.has_closed_tabs = true;
    assert!(disabled_reason(Command::ReopenTab, &context).is_none());
    context.can_add_tab = false;
    assert!(disabled_reason(Command::ReopenTab, &context).is_some());
    assert!(disabled_reason(Command::NewTab, &context).is_some());
}

#[test]
fn transient_state_resets_and_keyboard_selection_is_bounded() {
    let mut state = CommandPaletteState::default();
    state.open(None);
    state.query = "settings".into();
    state.move_selection(3, true);
    assert_eq!(state.selected, 2);
    state.move_selection(3, false);
    assert_eq!(state.selected, 0);
    state.move_selection(0, true);
    assert_eq!(state.selected, 0);
    state.close(&eframe::egui::Context::default());
    assert!(!state.active);
    assert!(state.query.is_empty());
    state.open(None);
    assert!(state.request_focus);
    assert!(state.query.is_empty());
}

#[test]
fn file_commands_require_selection_and_operation_capabilities() {
    let mut context = CommandContext::default();
    for command in [
        Command::PreviewSelected,
        Command::Copy,
        Command::Cut,
        Command::Delete,
    ] {
        assert_eq!(
            disabled_reason(command, &context),
            Some("command_palette.no_selection")
        );
    }
    context.has_selection = true;
    assert_eq!(
        disabled_reason(Command::PreviewSelected, &context),
        Some("command_palette.preview_unavailable")
    );
    for command in [Command::Copy, Command::Cut, Command::Delete] {
        assert_eq!(
            disabled_reason(command, &context),
            Some("command_palette.unavailable")
        );
    }
    context.can_preview_selected = true;
    context.can_copy = true;
    context.can_cut = true;
    context.can_delete = true;
    for command in [
        Command::PreviewSelected,
        Command::Copy,
        Command::Cut,
        Command::Delete,
    ] {
        assert_eq!(disabled_reason(command, &context), None);
    }
    context.can_cut = false;
    context.can_delete = false;
    assert_eq!(disabled_reason(Command::Copy, &context), None);
    assert!(disabled_reason(Command::Cut, &context).is_some());
    assert!(disabled_reason(Command::Delete, &context).is_some());
}

#[test]
fn paste_requires_clipboard_files_and_a_supported_current_destination_not_selection() {
    let mut context = CommandContext::default();
    assert_eq!(
        disabled_reason(Command::Paste, &context),
        Some("command_palette.clipboard_empty")
    );
    context.has_clipboard_files = true;
    assert_eq!(
        disabled_reason(Command::Paste, &context),
        Some("command_palette.unavailable")
    );
    context.can_paste = true;
    assert_eq!(disabled_reason(Command::Paste, &context), None);
    context.has_selection = true;
    assert_eq!(disabled_reason(Command::Paste, &context), None);
    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        for key in [
            "command_palette.preview_unavailable",
            "command_palette.clipboard_empty",
        ] {
            assert_ne!(rust_i18n::t!(key, locale = locale).as_ref(), key);
        }
    }
}

#[test]
fn disk_analysis_requires_an_eligible_drive_and_has_no_shortcut() {
    use crate::app::shortcuts::ShortcutBindings;
    let mut context = CommandContext::default();
    assert_eq!(
        disabled_reason(Command::DiskAnalysis, &context),
        Some("command_palette.disk_analysis_unavailable")
    );
    context.disk_analysis_drive = Some('D');
    assert_eq!(disabled_reason(Command::DiskAnalysis, &context), None);
    context.is_computer_view = true;
    context.has_selection = true;
    assert_eq!(disabled_reason(Command::DiskAnalysis, &context), None);
    context.disk_analysis_drive = None;
    assert!(disabled_reason(Command::DiskAnalysis, &context).is_some());
    assert_eq!(Command::DiskAnalysis.shortcut(), None);
    assert_eq!(
        Command::DiskAnalysis.binding(&ShortcutBindings::default()),
        None
    );
    assert!(
        super::input_hints::summary(Command::DiskAnalysis, &ShortcutBindings::default()).is_empty()
    );
    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        assert_ne!(
            rust_i18n::t!("command_palette.disk_analysis_unavailable", locale = locale).as_ref(),
            "command_palette.disk_analysis_unavailable"
        );
    }
}

#[test]
fn recycle_bin_detach_and_tab_moves_report_their_own_reasons() {
    let mut context = CommandContext {
        has_selection: true,
        has_other_tabs: true,
        ..Default::default()
    };
    // Recycled items: move, copy path and open location stay blocked.
    for command in [
        Command::MoveTo,
        Command::CopyPath,
        Command::OpenItemLocation,
    ] {
        assert_eq!(
            disabled_reason(command, &context),
            Some("command_palette.unavailable"),
            "{command:?}"
        );
    }
    context.can_copy_path = true;
    assert_eq!(disabled_reason(Command::CopyPath, &context), None);

    assert_eq!(
        disabled_reason(Command::DetachTab, &context),
        Some("command_palette.multiple_instances_required")
    );
    context.can_detach_tab = true;
    assert_eq!(disabled_reason(Command::DetachTab, &context), None);

    assert!(disabled_reason(Command::MoveTabLeft, &context).is_some());
    context.can_move_tab_left = true;
    assert_eq!(disabled_reason(Command::MoveTabLeft, &context), None);
}

#[test]
fn recycle_bin_and_existing_locks_disable_redundant_commands() {
    use crate::domain::folder_lock::FolderLockScope;
    let mut context = CommandContext {
        has_selection: true,
        can_delete: true,
        is_recycle_bin_view: true,
        can_lock: true,
        can_lock_tree: true,
        ..Default::default()
    };
    assert!(disabled_reason(Command::Delete, &context).is_some());
    assert_eq!(disabled_reason(Command::DeletePermanently, &context), None);

    assert!(disabled_reason(Command::UnlockFolder, &context).is_some());
    context.view_locked = true;
    assert_eq!(disabled_reason(Command::UnlockFolder, &context), None);
    context.local_lock = Some(FolderLockScope::CurrentFolder);
    assert!(disabled_reason(Command::LockFolder, &context).is_some());
    assert_eq!(disabled_reason(Command::LockFolderTree, &context), None);
    assert_eq!(disabled_reason(Command::UnlockFolder, &context), None);
    context.local_lock = Some(FolderLockScope::Descendants);
    assert_eq!(disabled_reason(Command::LockFolder, &context), None);
    assert!(disabled_reason(Command::LockFolderTree, &context).is_some());
}

#[test]
fn maintenance_and_navigation_commands_follow_their_context() {
    let mut context = CommandContext {
        is_computer_view: true,
        ..Default::default()
    };
    assert!(disabled_reason(Command::GoComputer, &context).is_some());
    assert_eq!(disabled_reason(Command::GoRecycleBin, &context), None);
    assert_eq!(
        disabled_reason(Command::RepairRecycleBin, &context),
        Some("command_palette.recycle_bin_only")
    );
    for command in [Command::FileHash, Command::FolderSize] {
        assert_eq!(
            disabled_reason(command, &context),
            Some("command_palette.no_selection")
        );
    }
    for command in [
        Command::ClearTagFilter,
        Command::CleanupDrive,
        Command::BulkThumbnails,
        Command::DisconnectNetworkDrive,
        #[cfg(feature = "online-updates")]
        Command::CheckUpdates,
    ] {
        assert!(disabled_reason(command, &context).is_some(), "{command:?}");
    }
    assert_eq!(disabled_reason(Command::MapNetworkDrive, &context), None);
    context.network_drive_dialog_open = true;
    context.can_disconnect_network_drive = true;
    assert!(disabled_reason(Command::MapNetworkDrive, &context).is_some());
    assert!(disabled_reason(Command::DisconnectNetworkDrive, &context).is_some());
    assert_eq!(disabled_reason(Command::ManageTags, &context), None);
}

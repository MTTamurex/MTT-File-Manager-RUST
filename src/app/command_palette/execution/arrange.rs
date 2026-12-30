//! View options, sorting and grouping reuse the toolbar's own operations.
use crate::app::command_palette::catalog::Command;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{GroupMode, SortMode};
use crate::domain::folder_lock::FolderLockScope;
use eframe::egui;

pub(super) fn execute(app: &mut ImageViewerApp, command: Command, ctx: &egui::Context) {
    match command {
        Command::HiddenFiles => {
            app.show_hidden_files = !app.show_hidden_files;
            app.apply_show_hidden_change();
        }
        Command::LockFolder => lock(app, Some(FolderLockScope::CurrentFolder)),
        Command::LockFolderTree => lock(app, Some(FolderLockScope::Descendants)),
        Command::UnlockFolder => lock(app, None),
        Command::SortName => app.change_sort_mode(SortMode::Name),
        Command::SortDate => app.change_sort_mode(SortMode::Date),
        Command::SortSize => app.change_sort_mode(SortMode::Size),
        Command::SortType => app.change_sort_mode(SortMode::Type),
        Command::ReverseSort => app.change_sort_direction(!app.effective_sort().1),
        Command::GroupNone => app.change_group_mode(GroupMode::None),
        Command::GroupName => app.change_group_mode(GroupMode::Name),
        Command::GroupDate => app.change_group_mode(GroupMode::Date),
        Command::GroupType => app.change_group_mode(GroupMode::Type),
        Command::GroupSize => app.change_group_mode(GroupMode::Size),
        Command::ReverseGroups => app.change_group_direction(!app.group_descending),
        Command::ExpandGroups => crate::ui::views::group_header::request_bulk_collapse(ctx, false),
        Command::CollapseGroups => crate::ui::views::group_header::request_bulk_collapse(ctx, true),
        _ => unreachable!("only view option, sort and group commands are dispatched here"),
    }
}

fn lock(app: &mut ImageViewerApp, scope: Option<FolderLockScope>) {
    let changed = match scope {
        Some(scope) => app.set_current_folder_lock(scope),
        None => app.remove_current_folder_lock(),
    };
    if changed {
        app.filter_items();
        app.sort_items();
    }
}

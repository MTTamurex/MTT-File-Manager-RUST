use super::super::actions::{Availability, SecAction};
use super::popup::{icon_button, Menu, Page};
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use crate::domain::file_entry::ViewMode;
use crate::domain::grid_preferences::ThumbnailLayout;
use crate::ui::components::appearance_settings::grid_layout_choices;
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::{theme, toolbar};
use eframe::egui;
use rust_i18n::t;

pub(super) fn actions(
    menu: &mut Menu<'_>,
    icons: &mut SvgIconManager,
    shortcuts: &ShortcutBindings,
    can: Availability,
    media: bool,
) -> SecAction {
    let shift = menu.ui.input(|i| i.modifiers.shift);
    let permanent = shift || can.empty_recycle_bin.is_some();
    let mut result = SecAction::None;
    let mut row = |menu: &mut Menu<'_>, icon: &str, label: &str, key, enabled, action| {
        let mut button = icon_button(menu.ui, icons, icon, label);
        if let Some(key) = key {
            button = button.shortcut_text(shortcuts.label(key));
        }
        if menu.item(button, enabled) {
            result = action;
        }
    };
    row(
        menu,
        "folder_new",
        &t!("context_menu.create_folder"),
        Some(ShortcutAction::CreateFolder),
        can.create_folder,
        SecAction::CreateFolder,
    );
    menu.separator();
    row(
        menu,
        "cut",
        &t!("context_menu.cut"),
        Some(ShortcutAction::Cut),
        can.cut,
        SecAction::Cut,
    );
    row(
        menu,
        "copy",
        &t!("context_menu.copy"),
        Some(ShortcutAction::Copy),
        can.copy,
        SecAction::Copy,
    );
    row(
        menu,
        "paste",
        &t!("context_menu.paste"),
        Some(ShortcutAction::Paste),
        can.paste,
        SecAction::Paste,
    );
    row(
        menu,
        "rename",
        &t!("context_menu.rename"),
        Some(ShortcutAction::Rename),
        can.rename,
        SecAction::Rename,
    );
    menu.separator();
    row(
        menu,
        "export_listing",
        &t!("export_listing.title"),
        None,
        can.export,
        SecAction::ExportListing,
    );
    if media {
        row(
            menu,
            "play",
            &t!("secondary_toolbar.open_selected_media_window"),
            None,
            true,
            SecAction::PlayMedia,
        );
    }
    menu.separator();
    let label = if permanent {
        t!("context_menu.delete_permanent")
    } else {
        t!("context_menu.delete")
    };
    let key = if shift {
        ShortcutAction::DeletePermanently
    } else {
        ShortcutAction::Delete
    };
    row(
        menu,
        "delete",
        &label,
        Some(key),
        can.delete,
        SecAction::Delete {
            permanently: permanent,
        },
    );
    if let Some(enabled) = can.empty_recycle_bin {
        row(
            menu,
            "broom",
            &t!("secondary_toolbar.empty_recycle_bin"),
            None,
            enabled,
            SecAction::EmptyRecycleBin,
        );
    }
    result
}

pub(super) fn view_icon(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::List => theme::ICON_VIEW_DETAILS,
        ViewMode::ColumnList => theme::ICON_VIEW_COLUMNS,
        ViewMode::Grid => "view_grid",
        ViewMode::Miller => theme::ICON_VIEW_MILLER,
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum ViewChange {
    Mode(ViewMode),
    Grid(ThumbnailLayout),
}

pub(super) fn view(
    menu: &mut Menu<'_>,
    icons: &mut SvgIconManager,
    current: ViewMode,
    layout: ThumbnailLayout,
    computer: bool,
    locked: bool,
) -> Option<ViewChange> {
    let mut result = None;
    if menu.page == Page::Grid {
        for (choice, label) in grid_layout_choices() {
            if menu.choice(&label, layout == choice, !computer && !locked) {
                result = Some(ViewChange::Grid(choice));
            }
        }
    } else {
        for (mode, label) in [
            (ViewMode::List, t!("secondary_toolbar.details")),
            (ViewMode::ColumnList, t!("secondary_toolbar.column_list")),
            (ViewMode::Grid, t!("secondary_toolbar.grid")),
            (ViewMode::Miller, t!("secondary_toolbar.miller_columns")),
        ] {
            let row = icon_button(menu.ui, icons, view_icon(mode), &label);
            if menu.selectable(row, mode == current, !locked) {
                result = Some(ViewChange::Mode(mode));
            }
        }
        menu.separator();
        menu.branch(
            Page::Grid,
            egui::Button::new(Page::Grid.label()),
            "",
            !computer && !locked,
        );
    }
    result
}

pub(super) fn navigation(
    menu: &mut Menu<'_>,
    icons: &mut SvgIconManager,
    shortcuts: &ShortcutBindings,
    available: [bool; 3],
    renaming: bool,
) -> Option<toolbar::ToolbarAction> {
    let mut action = None;
    let reload = (
        true,
        theme::ICON_REFRESH,
        t!("toolbar.reload"),
        toolbar::ToolbarAction::Refresh,
        ShortcutAction::Refresh,
    );
    for (enabled, icon, label, command, shortcut) in toolbar::navigation_commands(available)
        .into_iter()
        .chain([reload])
    {
        let row = icon_button(menu.ui, icons, crate::ui::widgets::icon_name(icon), &label)
            .shortcut_text(shortcuts.label(shortcut));
        if menu.item(row, enabled && !renaming) {
            action = Some(command);
        }
    }
    action
}

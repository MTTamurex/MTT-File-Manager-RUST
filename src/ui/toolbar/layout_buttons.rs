//! Sidebar and dual panel buttons. They sit on the command bar, and move to the
//! navigation bar while the command bar is hidden.

use super::{theme, widgets, SvgIconManager, ToolbarAction};
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use crate::app::sidebar_mode::SidebarMode;
use crate::ui::sidebar::{COMPACT_ICON_SIZE, ICON_CENTER_X};
use eframe::egui;
use rust_i18n::t;

/// What the buttons show while they are on the navigation bar.
#[derive(Clone, Copy, Debug)]
pub struct LayoutButtons {
    pub sidebar_mode: SidebarMode,
    pub dual_panel: bool,
}

#[derive(Clone, Copy)]
pub enum ToolbarLayout {
    Classic(Option<LayoutButtons>),
    /// The navigation row has already reserved space for its other controls.
    Integrated {
        navigation: bool,
        gap: f32,
        search_width: f32,
    },
}

/// With the command bar hidden, keep both toggles on the navigation row.
/// Below this width the compact row can move navigation into its overflow menu.
pub(crate) fn needs_compact_navigation(ui: &egui::Ui, hidden: bool) -> bool {
    hidden && ui.available_width() < 500.0
}

/// Same size and column as the compact sidebar's icons, in every mode, so the
/// button never moves under the pointer.
pub(crate) fn sidebar_button(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    mode: SidebarMode,
    shortcuts: &ShortcutBindings,
) -> egui::Response {
    const PADDING: f32 = 1.0;
    let tooltip = format!(
        "{} ({})",
        t!(
            "secondary_toolbar.sidebar_mode",
            current = mode.label(),
            next = mode.next().label()
        ),
        shortcuts.label(ShortcutAction::ToggleLeftSidebar)
    );
    ui.add_space(ICON_CENTER_X - ui.max_rect().left() - COMPACT_ICON_SIZE / 2.0 - PADDING);
    widgets::toggle_icon_button_sized(
        ui,
        svg_manager,
        "sidebar_left_panel",
        mode.is_docked(),
        &tooltip,
        COMPACT_ICON_SIZE,
        PADDING,
        1.0,
    )
}

pub(crate) fn dual_panel_button(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    enabled: bool,
    shortcuts: &ShortcutBindings,
) -> egui::Response {
    let tooltip = format!(
        "{} ({})",
        if enabled {
            t!("secondary_toolbar.dual_panel_disable")
        } else {
            t!("secondary_toolbar.dual_panel_enable")
        },
        shortcuts.label(ShortcutAction::ToggleDualPanel)
    );
    widgets::toggle_icon_button(ui, svg_manager, "dual_panel", enabled, &tooltip)
}

/// Sidebar button at the start of the navigation bar.
pub(super) fn render_sidebar(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    buttons: Option<LayoutButtons>,
    shortcuts: &ShortcutBindings,
) -> Option<ToolbarAction> {
    let Some(buttons) = buttons else {
        // Match the slot below so the search field keeps its ID and focus.
        ui.skip_ahead_auto_ids(1);
        return None;
    };
    // The row only grows to its full height with the navigation buttons that
    // follow, so centre this smaller one in a slot as tall as them.
    let height = theme::ICON_SIZE_MD + theme::PADDING_SM * 2.0;
    let clicked = ui
        .allocate_ui_with_layout(
            egui::vec2(0.0, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| sidebar_button(ui, svg_manager, buttons.sidebar_mode, shortcuts),
        )
        .inner
        .clicked();
    ui.add_space(theme::PADDING_SM);
    clicked.then_some(ToolbarAction::CycleSidebarMode)
}

/// Dual panel button when the command bar is hidden.
pub(super) fn render_dual_panel(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    buttons: Option<LayoutButtons>,
    shortcuts: &ShortcutBindings,
) -> Option<ToolbarAction> {
    let Some(buttons) = buttons else {
        // Match the button below so the search field keeps its ID and focus.
        ui.skip_ahead_auto_ids(1);
        return None;
    };
    dual_panel_button(ui, svg_manager, buttons.dual_panel, shortcuts)
        .clicked()
        .then_some(ToolbarAction::ToggleDualPanel)
}

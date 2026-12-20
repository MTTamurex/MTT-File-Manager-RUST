//! Tab bar UI component for MTT File Manager
//!
//! Renders a Windows 11/Files-style tab bar with:
//! - Tab icons and titles
//! - Close buttons
//! - New tab button (+)
//! - Window controls (minimize, maximize, close)
//! - Custom title bar with drag area
//! - Auto-resizing tabs

use crate::tabs::TabManager;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui::{self, Color32};

mod appearance;
pub(crate) mod context_menu;
#[cfg(test)]
mod context_menu_tests;
pub(crate) mod detach;
mod drag_dwell;
mod icon_style;
mod new_tab_area;
mod reorder;
mod strip;
#[cfg(test)]
mod strip_tests;
mod tabs_renderer;
mod window_controls;

pub(crate) use drag_dwell::should_activate_tab_on_drag_hover;
pub(crate) use icon_style::tab_icon_style;

/// Result of tab bar interaction
pub enum TabBarAction {
    None,
    SwitchTab(usize),
    CloseTab(usize),
    Context(usize, crate::tabs::TabAction),
    MoveTab {
        from: usize,
        gap: usize,
    },
    DetachTab(usize),
    NewTab,
    CloseApp,
    ToggleMaximize,
    Minimize,
    ToggleMute(usize), // Tab index
    /// Dragged items released on a tab: drop them into its folder.
    DropItemsTo(String),
    /// Dragged items released on the empty part of the strip: open the
    /// folders among them as new tabs.
    OpenDraggedFolders,
}

/// Render the tab bar with custom title bar (Windows 11 style)
#[allow(clippy::too_many_arguments)]
pub fn render_tab_bar(
    ui: &mut egui::Ui,
    tab_manager: &TabManager,
    tag_definitions: &rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
    pinned_folders: &[crate::domain::pinned_folder::PinnedFolder],
    live_path: &str,
    tree_state: &crate::app::state::sidebar_tree_state::SidebarTreeState,
    auto_expand_tree: bool,
    svg_icons: &mut SvgIconManager,
    _frame: &mut eframe::Frame,
    computer_icon: Option<&egui::TextureHandle>,
    icon_loader: &mut IconLoader,
    media_owner_id: Option<usize>,
    is_playing: bool,
    is_muted: bool,
    is_item_dragging: bool,
) -> TabBarAction {
    let ctx = ui.ctx().clone();
    let mut action = TabBarAction::None;

    let tab_height = 36.0; // Slightly taller for integrated title bar
    let tab_padding = 8.0;
    let close_btn_size = 16.0;

    // Colors based on theme (Windows Explorer style - gray tones)
    let is_dark = ui.visuals().dark_mode;
    let active_bg = crate::ui::theme::palette::surface(
        ui.ctx(),
        if is_dark {
            Color32::from_rgb(45, 45, 45)
        } else {
            Color32::from_rgb(243, 243, 243) // Light gray for active tab (Windows Explorer style)
        },
    );
    let inactive_bg = crate::ui::theme::palette::tab_strip(
        ui.ctx(),
        if is_dark {
            Color32::from_rgb(30, 30, 30)
        } else {
            Color32::from_rgb(230, 230, 230) // Darker gray for inactive tabs
        },
    );
    // Use opaque hover colors in tab bar to avoid tone mismatch with rounded-tab dual-pass paint.
    let hover_bg = crate::ui::theme::palette::hover(
        ui.ctx(),
        if is_dark {
            Color32::from_rgb(52, 52, 52)
        } else {
            Color32::from_rgb(216, 216, 216)
        },
    );
    let text_color = if is_dark {
        crate::ui::theme::text_color(ui.ctx())
    } else {
        crate::ui::theme::palette::text(ui.ctx(), Color32::from_rgb(30, 30, 30))
    };
    let inactive_text = if is_dark {
        crate::ui::theme::secondary_text_color(ui.ctx())
    } else {
        crate::ui::theme::palette::secondary(ui.ctx(), Color32::from_rgb(100, 100, 100))
    };

    let num_tabs = tab_manager.tabs.len();
    let (bar_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), tab_height),
        egui::Sense::hover(),
    );
    let layout = strip::StripLayout::new(bar_rect, num_tabs);
    let tab_reorder_active = ctx
        .data(|data| data.get_temp::<usize>(egui::Id::new("tab_reorder_drag")))
        .is_some();

    let tabs_action = strip::show(
        ui,
        &layout,
        tab_manager.active().id,
        tab_manager.active_tab,
        num_tabs,
        |ui, reveal_active| {
            tabs_renderer::render_tabs(
                ui,
                tab_manager,
                tag_definitions,
                pinned_folders,
                live_path,
                tree_state,
                auto_expand_tree,
                svg_icons,
                computer_icon,
                icon_loader,
                media_owner_id,
                is_playing,
                is_muted,
                is_item_dragging,
                layout.tab_width,
                reveal_active,
                tab_height,
                tab_padding,
                close_btn_size,
                active_bg,
                inactive_bg,
                hover_bg,
                text_color,
                inactive_text,
                is_dark,
            )
        },
    );
    if !matches!(tabs_action, TabBarAction::None) {
        action = tabs_action;
    }

    if is_item_dragging {
        let (over_empty_strip, released) = ui.input(|input| {
            (
                input
                    .pointer
                    .hover_pos()
                    .is_some_and(|position| layout.new_tab_and_drag.contains(position)),
                input.pointer.primary_released(),
            )
        });
        if over_empty_strip {
            ui.painter().rect_filled(
                layout.new_tab_and_drag,
                0.0,
                Color32::from_rgba_unmultiplied(60, 130, 220, 60),
            );
            if released {
                action = TabBarAction::OpenDraggedFolders;
            }
        }
    }

    ui.scope_builder(
        egui::UiBuilder::new().max_rect(layout.new_tab_and_drag),
        |ui| {
            ui.shrink_clip_rect(layout.new_tab_and_drag);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if new_tab_area::render_new_tab_and_drag_area(
                    ui,
                    &ctx,
                    tab_height,
                    0.0,
                    inactive_bg,
                    hover_bg,
                    text_color,
                    tab_reorder_active,
                ) && !tab_reorder_active
                {
                    action = TabBarAction::NewTab;
                }
            });
        },
    );

    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.controls), |ui| {
        ui.shrink_clip_rect(layout.controls);
        ui.horizontal(|ui| {
            window_controls::render_window_controls(
                ui,
                _frame,
                strip::WINDOW_BUTTON_WIDTH,
                tab_height,
                &mut action,
            )
        });
    });

    action
}

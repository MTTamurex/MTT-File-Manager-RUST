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
mod background;
mod caption;
pub(crate) mod context_menu;
#[cfg(test)]
mod context_menu_tests;
pub(crate) mod detach;
pub(crate) mod dialogs;
mod drag_dwell;
mod icon_style;
mod new_tab_area;
mod reorder;
mod strip;
#[cfg(test)]
mod strip_tests;
mod tab_content;
mod tabs_renderer;
mod vertical;
mod window_controls;

pub(crate) use appearance::paint_accent;
pub(crate) use background::TabBackgrounds;
pub(crate) use caption::navigation_caption;
pub(crate) use drag_dwell::should_activate_tab_on_drag_hover;
pub(crate) use icon_style::tab_icon_style;
pub(crate) use vertical::render_vertical_tabs;

// Both renderers publish their drag rectangle to the same Win32 subclass.
#[cfg(test)]
pub(crate) static CAPTION_TEST: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Result of tab bar interaction
#[derive(Debug)]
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
    FindTab,
    ToggleCompact,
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

/// Both presentations borrow the same live workspace and icon caches.
pub(crate) struct MainTabs<'a> {
    pub manager: &'a TabManager,
    pub tags: &'a rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
    pub pinned_folders: &'a [crate::domain::pinned_folder::PinnedFolder],
    pub live_path: &'a str,
    pub tree: &'a crate::app::state::sidebar_tree_state::SidebarTreeState,
    pub auto_expand_tree: bool,
    pub svg_icons: &'a mut SvgIconManager,
    pub computer_icon: Option<&'a egui::TextureHandle>,
    pub icon_loader: &'a mut IconLoader,
    pub playing_tab: Option<usize>,
    pub muted: bool,
    pub dragging_items: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Presentation {
    Horizontal,
    Expanded,
    Compact,
}

pub(crate) fn render_tab_bar(ui: &mut egui::Ui, tabs: &mut MainTabs<'_>) -> TabBarAction {
    let ctx = ui.ctx().clone();
    let mut action = TabBarAction::None;
    let tab_height = 36.0;
    let is_dark = ui.visuals().dark_mode;
    let backgrounds = TabBackgrounds::main(ui);
    let text_color = if is_dark {
        crate::ui::theme::text_color(ui.ctx())
    } else {
        crate::ui::theme::palette::text(ui.ctx(), Color32::from_rgb(30, 30, 30))
    };
    let num_tabs = tabs.manager.tabs.len();
    let is_item_dragging = tabs.dragging_items;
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
        tabs.manager.active().id,
        tabs.manager.active_tab,
        num_tabs,
        |ui, reveal_active| {
            tabs_renderer::render_tabs(
                ui,
                tabs,
                Presentation::Horizontal,
                egui::vec2(layout.tab_width, tab_height),
                reveal_active,
                &backgrounds,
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
                let button = new_tab_area::render_new_tab_and_drag_area(
                    ui,
                    &ctx,
                    tab_height,
                    0.0,
                    backgrounds.inactive,
                    backgrounds.hover,
                    text_color,
                    tab_reorder_active,
                );
                if !tab_reorder_active && !is_item_dragging && !matches!(button, TabBarAction::None)
                {
                    action = button;
                }
            });
        },
    );

    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.controls), |ui| {
        ui.shrink_clip_rect(layout.controls);
        ui.horizontal(|ui| {
            window_controls::render_window_controls(
                ui,
                strip::WINDOW_BUTTON_WIDTH,
                tab_height,
                backgrounds.inactive,
                &mut action,
            )
        });
    });

    action
}

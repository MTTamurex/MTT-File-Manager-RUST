// UI components and rendering logic

pub(crate) mod address_bar;
pub mod app; // NEW - Modular sub-apps
pub mod app_impl; // NEW - eframe::App implementation
pub mod cache;
pub(crate) mod clipboard_feedback;
pub(crate) mod command_palette;
pub mod components;
pub mod context_menu;
mod dialog_input;
pub(crate) mod disclosure;
pub(crate) mod disk_analysis;
pub(crate) mod drive_health_badge;
pub(crate) mod floating_scrollbar;
pub(crate) mod folder_appearance;
pub(crate) mod folder_group_tooltip;
pub mod fonts;
pub(crate) mod frame_timing;
pub mod global_search_overlay;
pub(crate) mod held_keys;
pub(crate) mod icon_pack;

pub(crate) mod always_on_top;
pub(crate) mod date_age_colors;
pub(crate) mod drive_usage_colors;
pub(crate) mod file_type_colors;
pub mod icon_loader;
pub(crate) mod interface_scale;
pub(crate) mod item_border_colors;
pub(crate) mod list_stripes;
pub(crate) mod media_previews;
pub mod navigation;
pub(crate) mod new_tab_request;
pub(crate) mod performance_diagnostics;
pub mod preview_panel;
pub(crate) mod repaint_diagnostics;
pub mod sidebar;
pub mod sidebar_cloud_roots;
pub(crate) mod sidebar_network_locations;
pub mod sidebar_selection;
pub mod sidebar_tree;
pub mod status_bar;
pub mod svg_icons;
pub mod tab_bar;
pub(crate) mod tab_drag_preview;
pub(crate) mod tag_icon;
pub mod theme;
pub mod toolbar;
pub(crate) mod video_overlay;
pub mod views;
mod wheel;
pub mod widgets;

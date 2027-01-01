use super::{Group, Row};

pub(super) const GENERAL: &[Group] = &[
    (
        "settings.group_language_region",
        &[
            (
                "settings.language",
                &[
                    "settings.language_description",
                    "settings.language_apply_immediately",
                ],
            ),
            (
                "settings.date_format",
                &["settings.date_format_description"],
            ),
        ],
    ),
    (
        "settings.group_startup_tabs",
        &[
            (
                "settings.startup_location",
                &[
                    "settings.startup_location_description",
                    "settings.startup_previous_session",
                    "settings.startup_computer",
                    "settings.startup_documents",
                    "settings.startup_user_profile",
                    "settings.startup_custom",
                    "settings.startup_choose_folder",
                ],
            ),
            (
                "settings.new_tab_location",
                &[
                    "settings.new_tab_current",
                    "settings.startup_computer",
                    "settings.startup_documents",
                    "settings.startup_user_profile",
                    "settings.startup_custom",
                    "settings.startup_choose_folder",
                ],
            ),
            (
                "settings.activate_new_tabs",
                &[
                    "settings.activate_new_tabs_description",
                    "settings.activate_new_tabs_ctrl_hint",
                ],
            ),
            (
                "settings.reuse_open_tabs",
                &["settings.reuse_open_tabs_description"],
            ),
            (
                "settings.tab_orientation",
                &[
                    "settings.tab_orientation_description",
                    "settings.tabs_horizontal",
                    "settings.tabs_vertical",
                    "settings.vertical_tabs_placement",
                    "settings.vertical_tabs_placement_description",
                    "settings.tabs_left",
                    "settings.tabs_right",
                    "settings.vertical_tabs_mode",
                    "settings.vertical_tabs_mode_description",
                    "settings.tabs_expanded",
                    "settings.tabs_compact",
                    "settings.tabs_expand_on_hover",
                    "settings.tabs_expand_on_hover_description",
                ],
            ),
        ],
    ),
    (
        "settings.group_window",
        &[
            ("settings.show_quick_access_sidebar", &[]),
            ("settings.show_recycle_bin", &[]),
            (
                "settings.command_bar_layout",
                &[
                    "settings.command_bar_layout_description",
                    "settings.command_bar_traditional",
                    "settings.command_bar_integrated",
                ],
            ),
            ("settings.hide_command_bar", &[]),
            (
                "settings.quick_sort",
                &[
                    "settings.quick_sort_description",
                    "settings.quick_sort_customize",
                    "settings.quick_sort_hint",
                    "settings.quick_sort_add",
                    "settings.quick_sort_choose",
                    "settings.quick_sort_search",
                ],
            ),
            ("settings.minimize_to_tray", &[]),
            ("settings.always_on_top", &[]),
            (
                "settings.allow_multiple_instances",
                &[
                    "settings.existing_instances_remain_open",
                    "command_palette.detach_tab",
                    "command_palette.multiple_instances_required",
                ],
            ),
        ],
    ),
    (
        "settings.group_default_file_manager",
        &[
            (
                "settings.default_file_manager_description",
                &["settings.default_file_manager_experimental_note"],
            ),
            (
                "settings.win_e_open_mtt_description",
                &["settings.win_e_open_mtt_experimental_note"],
            ),
        ],
    ),
];

pub(super) const APPEARANCE: &[Group] = &[
    (
        "settings.group_theme_text",
        &[
            (
                "settings.themes",
                &[
                    "settings.theme_apply_immediately",
                    "settings.theme_light",
                    "settings.theme_dark",
                    "settings.theme_dark_deep",
                    "settings.theme_github_dark",
                    "settings.theme_soft_graphite",
                    "settings.theme_warm_ivory",
                    "settings.theme_system",
                ],
            ),
            (
                "settings.window_effects",
                &[
                    "settings.window_effects_hint",
                    "settings.window_effect_off",
                    "settings.window_effect_transparent",
                    "settings.window_effect_glass",
                    "settings.window_effect_material",
                ],
            ),
            (
                "settings.ui_font",
                &["settings.ui_font_hint", "settings.ui_font_default"],
            ),
        ],
    ),
    (
        "settings.group_interface_scale",
        &[("settings.interface_scale", &[])],
    ),
    (
        "settings.file_lists",
        &[
            ("settings.alternating_row_colors", &[]),
            ("settings.show_thumbnails", &[]),
            ("settings.show_folder_previews", &[]),
        ],
    ),
    (
        "settings.grid_thumbnails",
        &[
            (
                "settings.grid_media_badge",
                &[
                    "settings.grid_badge_off",
                    "settings.grid_badge_icon",
                    "settings.grid_badge_extension",
                ],
            ),
            (
                "settings.folder_preview_style",
                &[
                    "settings.folder_style_classic",
                    "settings.folder_style_open",
                ],
            ),
            (
                "settings.grid_layout",
                &[
                    "settings.grid_layout_hint",
                    "settings.grid_density",
                    "settings.grid_density_normal",
                    "settings.grid_density_compact",
                    "settings.grid_gallery",
                    "settings.grid_square",
                ],
            ),
            (
                "settings.grid_folder_sizes",
                &["settings.grid_folder_sizes_hint"],
            ),
            ("settings.grid_file_sizes", &[]),
        ],
    ),
    (
        "settings.group_colors",
        &[
            (
                "settings.item_border_colors",
                &["settings.file_type_restore_default"],
            ),
            (
                "settings.highlight_copied_cut_items",
                &["settings.clipboard_highlights"],
            ),
            ("settings.date_age_colors", &[]),
            (
                "settings.file_type_colors",
                &[
                    "settings.file_type_restore_default",
                    "settings.file_type_restore_all_defaults",
                ],
            ),
            (
                "settings.folder_colors",
                &[
                    "settings.folder_original",
                    "settings.folder_pastel_yellow",
                    "settings.folder_blue_gray",
                    "settings.folder_dark_slate_blue",
                    "settings.folder_lavender",
                    "settings.folder_custom",
                ],
            ),
            (
                "settings.drive_usage_colors",
                &["settings.file_type_restore_default"],
            ),
        ],
    ),
    (
        "settings.group_icons",
        &[(
            "settings.icon_pack",
            &[
                "settings.icon_pack_windows",
                "settings.icon_pack_lucide",
                "settings.icon_pack_phosphor",
                "settings.icon_pack_fluent",
                "settings.icon_pack_tabler",
                "settings.icon_pack_solar",
            ],
        )],
    ),
];

/// Nested controls and their fallback rows when hidden.
pub(in super::super) fn children(parent: &str) -> &'static [Row] {
    match parent {
        "settings.show_quick_access_sidebar" => &[(
            "settings.quick_access_position",
            &[
                "settings.quick_access_position_sidebar",
                "settings.quick_access_position_horizontal",
            ],
        )],
        "settings.window_effects" => &[
            ("settings.window_effect_strength", &[]),
            (
                "settings.window_background_source",
                &[
                    "settings.window_background_system",
                    "settings.window_background_image",
                    "settings.window_background_choose",
                    "settings.window_background_hint",
                ],
            ),
            (
                "settings.window_background_fit",
                &[
                    "settings.window_background_fill",
                    "settings.window_background_contain",
                    "settings.window_background_stretch",
                ],
            ),
            ("settings.window_background_blur", &[]),
        ],
        "settings.ui_font" => &[("settings.ui_font_scale", &["settings.ui_font_scale_reset"])],
        "settings.show_thumbnails" => &[(
            "settings.clear_thumbnail_cache",
            &["settings.thumbnail_cache_hint"],
        )],
        "settings.show_folder_previews" => &[(
            "settings.clear_folder_preview_cache",
            &["settings.folder_preview_cache_hint"],
        )],
        "settings.item_border_colors" => &[
            (
                "settings.item_border_selected",
                &["command_palette.selection"],
            ),
            ("settings.item_border_hover", &[]),
        ],
        "settings.highlight_copied_cut_items" => &[
            ("settings.copied_items_color", &[]),
            ("settings.cut_items_color", &[]),
        ],
        "settings.date_age_colors" => &[
            ("settings.date_age_last_hour_color", &[]),
            ("settings.date_age_last_day_color", &[]),
            ("settings.date_age_last_week_color", &[]),
        ],
        "settings.file_type_colors" => &[
            ("disk_analysis.category_video", &[]),
            ("disk_analysis.category_images", &[]),
            ("disk_analysis.category_audio", &[]),
            ("disk_analysis.category_archives", &[]),
            ("disk_analysis.category_code", &[]),
            ("disk_analysis.category_documents", &[]),
            ("disk_analysis.category_system", &[]),
        ],
        "settings.drive_usage_colors" => &[
            ("settings.drive_usage_normal_color", &[]),
            ("settings.drive_usage_critical_color", &[]),
        ],
        "settings.icon_pack" => &[
            (
                "settings.icon_weight",
                &[
                    "settings.icon_weight_thin",
                    "settings.icon_weight_medium",
                    "settings.icon_weight_regular",
                ],
            ),
            ("settings.icon_areas", &[]),
            ("settings.icon_area_files", &[]),
            ("settings.icon_area_folders", &[]),
            ("settings.icon_area_list_places", &[]),
            ("settings.icon_area_buttons", &[]),
            ("settings.icon_area_symbols", &[]),
            ("settings.icon_area_tray", &[]),
        ],
        "organizer.conflict_policy" => &[(
            "organizer.conflict_folder",
            &["organizer.conflict_folder_hint", "organizer.choose_folder"],
        )],
        _ => &[],
    }
}

//! Searchable settings in page order. Each row names its visible title and
//! related translations (descriptions, choices or conditional controls).
//! Searching must never render inactive pages or enumerate user data.
use crate::app::navigation_state::SettingsSection;

mod preferences;
pub(super) use preferences::children;

type Key = &'static str;
type Row = (Key, &'static [Key]);
type Group = (Key, &'static [Row]);

pub(super) fn groups(section: SettingsSection) -> &'static [Group] {
    match section {
        SettingsSection::General => preferences::GENERAL,
        SettingsSection::FileBrowsing => &[
            (
                "settings.group_column_sizing",
                &[
                    (
                        "settings.auto_resize_columns",
                        &["settings.auto_resize_columns_description"],
                    ),
                    (
                        "settings.fit_columns_to_panel",
                        &["settings.fit_columns_to_panel_description"],
                    ),
                    (
                        "settings.remember_column_widths",
                        &["settings.remember_column_widths_description"],
                    ),
                ],
            ),
            (
                "settings.group_lists_sidebar",
                &[
                    (
                        "settings.folder_typing",
                        &[
                            "settings.folder_typing_select",
                            "settings.folder_typing_select_description",
                            "settings.folder_typing_search",
                            "settings.folder_typing_search_description",
                        ],
                    ),
                    (
                        "settings.hover_preview",
                        &["settings.hover_preview_description"],
                    ),
                    (
                        "settings.sidebar_unified_scroll",
                        &["settings.sidebar_unified_scroll_description"],
                    ),
                    (
                        "settings.sidebar_mode",
                        &[
                            "settings.sidebar_mode_description",
                            "sidebar.mode_normal",
                            "sidebar.mode_compact",
                            "sidebar.mode_autohide",
                        ],
                    ),
                ],
            ),
            (
                "settings.group_autohide",
                &[(
                    "settings.autohide_preview_panel",
                    &["settings.autohide_description"],
                )],
            ),
            (
                "settings.group_archives",
                &[(
                    "settings.archive_open_mode",
                    &[
                        "settings.archive_open_mode_description",
                        "settings.archive_open_current_tab",
                        "settings.archive_open_new_tab",
                        "settings.archive_open_default_app",
                    ],
                )],
            ),
        ],
        SettingsSection::FileOperations => &[
            (
                "copy_engine.settings_title",
                &[(
                    "copy_engine.enable",
                    &[
                        "copy_engine.engine_summary",
                        "copy_engine.engine_warning",
                        "copy_engine.description",
                        "copy_engine.limitations",
                    ],
                )],
            ),
            (
                "copy_engine.group_copy_move",
                &[
                    (
                        "copy_engine.verify_copies",
                        &[
                            "copy_engine.verify_copies_summary",
                            "copy_engine.verify_copies_description",
                        ],
                    ),
                    (
                        "copy_engine.auto_dismiss_successful_transfers",
                        &["copy_engine.auto_dismiss_successful_transfers_description"],
                    ),
                ],
            ),
            (
                "copy_engine.group_deletion",
                &[
                    (
                        "copy_engine.confirm_recycle_delete",
                        &["copy_engine.confirm_recycle_delete_description"],
                    ),
                    (
                        "copy_engine.direct_recycle",
                        &[
                            "copy_engine.direct_recycle_summary",
                            "copy_engine.direct_recycle_warning",
                            "copy_engine.direct_recycle_description",
                        ],
                    ),
                    (
                        "copy_engine.auto_dismiss_successful_deletions",
                        &["copy_engine.auto_dismiss_successful_deletions_description"],
                    ),
                ],
            ),
            (
                "settings.group_copy_path",
                &[
                    (
                        "settings.copy_path_quotes",
                        &["settings.copy_path_description"],
                    ),
                    (
                        "settings.copy_path_forward_slashes",
                        &["settings.copy_path_description"],
                    ),
                ],
            ),
        ],
        SettingsSection::Appearance => preferences::APPEARANCE,
        SettingsSection::Diagnostics => &[(
            "settings.group_diagnostic_log",
            &[
                (
                    "settings.diagnostics_enable",
                    &["settings.diagnostics_note"],
                ),
                (
                    "settings.diagnostics_log_folder",
                    &["settings.diagnostics_open_folder"],
                ),
                (
                    "settings.diagnostics_privacy_title",
                    &[
                        "settings.diagnostics_privacy_scope",
                        "settings.diagnostics_privacy_excludes",
                        "settings.diagnostics_privacy_transmission",
                    ],
                ),
            ],
        )],
        SettingsSection::Graphics => &[
            (
                "settings.group_rendering",
                &[
                    (
                        "settings.backend_title",
                        &[
                            "settings.backend_description",
                            "settings.backend_automatic",
                            "settings.backend_active",
                            "settings.gpu_active",
                        ],
                    ),
                    (
                        "settings.graphics_interpolation",
                        &[
                            "settings.graphics_interpolation_description",
                            "settings.graphics_interpolation_opengl_warning",
                        ],
                    ),
                ],
            ),
            (
                "settings.group_video",
                &[(
                    "settings.video_gpu_title",
                    &[
                        "settings.video_gpu_description",
                        "settings.video_gpu_single_adapter",
                        "settings.gpu_automatic",
                        "settings.gpu_high_performance",
                        "settings.gpu_low_power",
                    ],
                )],
            ),
        ],
        // The action rows come from ShortcutAction::CONFIGURABLE.
        SettingsSection::Shortcuts => &[("", &[("settings.shortcuts_reset_all", &[])])],
        SettingsSection::Tags => &[
            (
                "settings.group_tag_display",
                &[("settings.show_tags_sidebar", &[])],
            ),
            (
                "",
                &[
                    (
                        "tags.section",
                        &[
                            "settings.tags_description",
                            "tags.add",
                            "tags.manager_title",
                            "tags.browser_search",
                        ],
                    ),
                    (
                        "tags.auto_section",
                        &[
                            "tags.auto_section_description",
                            "tags.auto_add",
                            "tags.auto_include_subfolders",
                            "tags.auto_pick_folder",
                            "tags.auto_apply_now",
                            "tags.auto_enabled_tooltip",
                        ],
                    ),
                ],
            ),
        ],
        SettingsSection::Organizer => &[
            (
                "organizer.group_automation",
                &[(
                    "organizer.enable_disable_all",
                    &["organizer.global_toggle_hint"],
                )],
            ),
            (
                "organizer.new_rule",
                &[
                    ("organizer.source", &["organizer.choose_folder"]),
                    ("organizer.destination", &["organizer.choose_folder"]),
                    ("organizer.extensions", &["organizer.extensions_hint"]),
                    (
                        "organizer.presets",
                        &[
                            "organizer.preset_documents",
                            "organizer.preset_images",
                            "organizer.preset_videos",
                            "organizer.preset_audio",
                            "organizer.preset_archives",
                            "organizer.preset_executables",
                        ],
                    ),
                    (
                        "organizer.conflict_policy",
                        &[
                            "organizer.conflict_policy_ask",
                            "organizer.conflict_policy_skip",
                            "organizer.conflict_policy_auto_rename",
                            "organizer.conflict_policy_folder",
                            "organizer.conflict_policy_manual_hint",
                            "organizer.conflict_policy_hint",
                        ],
                    ),
                ],
            ),
            (
                "",
                &[
                    (
                        "organizer.conflicts_title",
                        &["organizer.conflicts_description"],
                    ),
                    (
                        "organizer.history_title",
                        &["organizer.history_description"],
                    ),
                ],
            ),
            (
                "organizer.history_title",
                &[(
                    "organizer.history_retention",
                    &["organizer.history_retention_custom"],
                )],
            ),
        ],
        SettingsSection::Indexing => &[
            (
                "settings.group_all_drives",
                &[
                    (
                        "settings.indexing_all_drives",
                        &[
                            "settings.indexing_all_drives_description",
                            "settings.indexing_effects",
                        ],
                    ),
                    (
                        "settings.indexing_all_folder_sizes",
                        &["settings.indexing_folder_sizes_description"],
                    ),
                ],
            ),
            (
                "",
                &[(
                    "settings.group_drives",
                    &[
                        "settings.indexing_drive_folder_sizes",
                        "settings.indexing_description",
                    ],
                )],
            ),
        ],
        SettingsSection::VirtualDrives => &[(
            "",
            &[(
                "settings.group_drives",
                &[
                    "vdrive_settings.description",
                    "vdrive_settings.config_info",
                    "vdrive_settings.ssd_desc",
                    "vdrive_settings.hdd_desc",
                    "vdrive_settings.remove",
                ],
            )],
        )],
        SettingsSection::About => &[
            (
                "settings.group_application",
                &[
                    ("settings.about_version", &["settings.about_notice"]),
                    (
                        "settings.about_repository",
                        &["settings.about_open_repository"],
                    ),
                    ("settings.about_license", &["settings.about_license_value"]),
                    (
                        "settings.about_third_party",
                        &["settings.about_third_party_value"],
                    ),
                ],
            ),
            #[cfg(feature = "online-updates")]
            (
                "updates.title",
                &[
                    ("updates.check_startup", &["updates.description"]),
                    ("updates.check", &["updates.permission_notice"]),
                ],
            ),
        ],
    }
}

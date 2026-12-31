use crate::app::{
    address_suggestions::SuggestionSource, explorer_preferences::CommandBarLayout, ImageViewerApp,
};
use crate::ui::address_bar;
use eframe::egui;
use rust_i18n::t;

#[cfg(debug_assertions)]
macro_rules! debug_log {
    ($($arg:tt)*) => { log::debug!($($arg)*) }
}

#[cfg(not(debug_assertions))]
macro_rules! debug_log {
    ($($arg:tt)*) => {};
}

pub(crate) fn render_toolbar_layer(app: &mut ImageViewerApp, root_ui: &mut egui::Ui) {
    filter_address_enter_repeats(
        root_ui.ctx(),
        app.is_address_editing,
        &mut app.suppress_next_enter_open,
    );
    // When the horizontal Quick Access bar sits right below, it paints its own
    // light separator on this boundary; the native (darker) separator is off.
    let quick_access_bar_visible = crate::ui::app::layers::quick_access_bar_visible(app);
    egui::Panel::top("nav_bar")
        .show_separator_line(!quick_access_bar_visible)
        .exact_size(46.0)
        .frame(egui::Frame {
            fill: crate::ui::theme::effects::navigation_bar(root_ui),
            inner_margin: egui::Margin {
                left: 8,
                right: 8,
                top: 7,
                bottom: 7,
            },
            ..Default::default()
        })
        .show(root_ui, |ui| {
            use crate::domain::file_entry::{is_archive_extension, ViewMode};
            use crate::domain::special_paths::{
                is_search_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID, TAG_VIEW_PREFIX,
            };
            use crate::ui::toolbar::{
                layout_buttons, render_toolbar, AddressBar, ToolbarAction, ToolbarLayout,
            };
            // A debounced subfolder search navigates and replaces path_input.
            // Keep it pending until the address editor releases the field.
            if !app.is_address_editing {
                app.poll_subtree_search();
            }
            // The tab orientation determines which row owns the window controls.
            // The command layout only uses the space left in the navigation row.
            let mut caption;
            let ui = if app.tab_preferences.layout.vertical {
                let (window, inner) =
                    crate::ui::tab_bar::navigation_caption(ui, app.global_search.active);
                super::tab_bar_layer::dispatch(app, ui.ctx(), window);
                caption = inner;
                &mut caption
            } else {
                ui
            };
            let mut navigation;
            let prefs = &app.explorer_preferences;
            let integrated = prefs.command_bar_layout == CommandBarLayout::Integrated;
            let compact = layout_buttons::needs_compact_navigation(ui, prefs.hide_command_bar);
            let (ui, layout, overflow_action) = if integrated || compact {
                let (fields, layout, action) =
                    super::secondary_toolbar_layer::integrated::show(ui, app);
                navigation = fields;
                (&mut navigation, layout, action)
            } else {
                let buttons = prefs.hide_command_bar.then_some(layout_buttons::LayoutButtons {
                    sidebar_mode: prefs.sidebar_mode,
                    dual_panel: app.dual_panel_enabled,
                });
                (ui, ToolbarLayout::Classic(buttons), None)
            };
            let current_path_display_override =
                app.virtual_view_display_name_for_path(&app.navigation_state.current_path);

            let recent_paths_displayed: Vec<(String, String)> = app
                .navigation_state
                .navigation
                .recent_paths(5)
                .into_iter()
                .filter(|path| !path.is_empty())
                .map(|path| {
                    let display = if path == COMPUTER_VIEW_ID {
                        t!("nav.computer").to_string()
                    } else if path == RECYCLE_BIN_VIEW_ID {
                        t!("nav.recycle_bin").to_string()
                    } else if path.starts_with(TAG_VIEW_PREFIX) {
                        app.virtual_view_display_name_for_path(&path)
                            .unwrap_or_else(|| t!("nav.tag").to_string())
                    } else if let Some(title) = app.search_view_display_name(&path) {
                        title
                    } else {
                        path.clone()
                    };
                    (display, path)
                })
                .collect();

            let can_go_back = app.can_go_back();
            let can_go_forward = app.can_go_forward();
            let can_go_up = app.can_go_up();
            let had_local_filter = !app.search_query.trim().is_empty()
                && !is_search_view_path(&app.navigation_state.current_path);
            let computer_icon =
                app.computer_icon_in(ui.ctx(), crate::domain::icon_area::IconArea::Buttons);
            let tab = app.tab_manager.active();
            let panel = app.dual_panel_enabled.then(|| {
                let inner = tab
                    .dual_panel_tabs
                    .as_ref()
                    .and_then(|tabs| tabs.panel(app.dual_panel_active).active());
                (app.dual_panel_active, inner.map(|tab| tab.id))
            });
            let (sort_mode, sort_descending) = app.effective_sort();
            let action = render_toolbar(
                ui,
                &app.navigation_state.current_path,
                &app.drive_state.cloud_roots,
                &app.drive_state.disks,
                current_path_display_override.as_deref(),
                AddressBar {
                    owner: egui::Id::new((tab.id, panel)),
                    input: &mut app.navigation_state.path_input,
                    editing: app.is_address_editing,
                    show_history: &mut app.show_address_history_menu,
                    focus_request: &mut app.address_bar_focus_request,
                    recent_paths: &recent_paths_displayed,
                    suggestions: &mut app.address_suggestions,
                    source: SuggestionSource {
                        current_items: (!app.is_loading_folder && app.folder_load_error.is_none())
                            .then_some(&app.all_items),
                        items_revision: app.items_revision,
                        directory_changes: &app.directory_dirty_registry,
                        show_hidden: app.show_hidden_files,
                    },
                },
                &mut app.search_query,
                app.local_search_include_subfolders,
                app.is_item_dragging,
                can_go_back,
                can_go_forward,
                can_go_up,
                app.view_mode,
                sort_mode,
                sort_descending,
                &mut app.thumbnail_size,
                layout,
                app.renaming_state.is_some(),
                computer_icon.as_ref(),
                &mut app.svg_icon_manager,
                &app.shortcuts,
            );

            if let Some(act) = overflow_action.or(action) {
                // An address action already owns its destination. End the edit
                // before dispatch so an outside button can act on the same click.
                let suggestions = std::mem::take(&mut app.address_suggestions);
                if app.is_address_editing {
                    app.is_address_editing = false;
                    app.show_address_history_menu = false;
                    app.navigation_state.path_input = app.navigation_state.current_path.clone();
                }

                match act {
                    ToolbarAction::GoBack => app.go_back(),
                    ToolbarAction::GoForward => app.go_forward(),
                    ToolbarAction::GoUp => app.go_up_one_level(),
                    ToolbarAction::Refresh => app.trigger_manual_refresh(),
                    ToolbarAction::CreateFolder => app.create_new_folder(),
                    ToolbarAction::NavigateToComputer => app.navigate_to_computer(),
                    ToolbarAction::NavigateToRecycleBin => app.navigate_to_recycle_bin(),
                    ToolbarAction::ToggleViewMode => {
                        let mode = match app.view_mode {
                            ViewMode::Grid => ViewMode::ColumnList,
                            ViewMode::ColumnList => ViewMode::List,
                            ViewMode::List => ViewMode::Miller,
                            ViewMode::Miller => ViewMode::Grid,
                        };
                        app.change_view_mode(mode);
                        debug_log!(
                            "[VIEW-MODE] Toolbar toggle -> {:?} (tab={})",
                            app.view_mode,
                            app.tab_manager.active_tab
                        );
                    }
                    ToolbarAction::CycleSidebarMode => app.cycle_sidebar_mode(),
                    ToolbarAction::ToggleDualPanel => app.dual_panel_toggle(),
                    ToolbarAction::ChangeSortMode(mode) => {
                        app.change_sort_mode(mode);
                    }
                    ToolbarAction::ToggleSortDescending => {
                        app.change_sort_direction(!sort_descending);
                    }
                    ToolbarAction::SubmitSearch => app.submit_local_search(),
                    ToolbarAction::DropItemsTo(folder) => app.drop_dragged_items_into(&folder),
                    ToolbarAction::ToggleSearchSubfolders => {
                        app.toggle_local_search_subfolders();
                    }
                    ToolbarAction::Search(query) => {
                        app.on_local_search_changed();
                        // Resolve the selection in the restored listing before asking
                        // the view to reveal it at its new position.
                        if should_reveal_search_selection(
                            had_local_filter,
                            &query,
                            app.selected_item,
                        ) {
                            app.reveal_local_search_selection();
                        }
                    }
                    ToolbarAction::Navigate(path) => app.navigate_to(&path),
                    ToolbarAction::StartAddressEdit => {
                        app.navigation_state.path_input = address_bar::editable_path(
                            &app.navigation_state.current_path,
                            current_path_display_override.as_deref(),
                        );
                        app.is_address_editing = true;
                        app.show_address_history_menu = false;
                    }
                    ToolbarAction::StartAddressEditWithHistory => {
                        app.navigation_state.path_input = address_bar::editable_path(
                            &app.navigation_state.current_path,
                            current_path_display_override.as_deref(),
                        );
                        app.is_address_editing = true;
                        app.show_address_history_menu = true;
                    }
                    ToolbarAction::CommitPathInput(path) => {
                        let expanded_path = suggestions.expand_input(&path);

                        // A mounted but locked BitLocker drive is not "existing" for the
                        // filesystem probe, yet it is listed as a logical drive.
                        let is_mounted_drive =
                            crate::infrastructure::windows::drives::normalize_drive_root_path(
                                std::path::Path::new(&expanded_path),
                            )
                            .is_some_and(|root| {
                                app.drive_state.disks.iter().any(|(disk, _)| {
                                    crate::infrastructure::windows::drives::normalize_drive_root_path(
                                        std::path::Path::new(disk),
                                    )
                                    .is_some_and(|d| d.eq_ignore_ascii_case(&root))
                                })
                            });

                        if is_mounted_drive
                            || crate::domain::network_path::unc_server_name(&expanded_path).is_some()
                            || crate::infrastructure::onedrive::fast_path_exists(
                                std::path::Path::new(&expanded_path),
                            )
                        {
                            app.navigate_to(&expanded_path);
                        } else {
                            app.notifications
                                .error(format!("{}", t!("operations.path_not_found", path = path)));
                        }
                    }
                    ToolbarAction::SelectAddressHistoryPath(path) => app.navigate_to(&path),
                    ToolbarAction::OpenAddressSuggestion { path, is_dir } => {
                        // Archives complete as files but remain navigable in this tab.
                        let destination = path.to_string_lossy();
                        if is_dir || is_archive_extension(&destination) {
                            app.navigate_to(&destination);
                        } else {
                            app.open_with_shell_guarded(&path);
                        }
                    }
                    _ => {}
                }
            }
        });
}

fn filter_address_enter_repeats(ctx: &egui::Context, editing: bool, held: &mut bool) {
    if !editing && !*held {
        return;
    }
    // The editor consumes the confirmation itself. Only suppress repeats
    // of that same press, even if the file view has since gained focus.
    ctx.input_mut(|input| {
        if *held {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                )
            });
        }
        *held =
            input.key_down(egui::Key::Enter) && (editing || !input.key_pressed(egui::Key::Enter));
    });
}

fn should_reveal_search_selection(
    had_local_filter: bool,
    query: &str,
    selected_item: Option<usize>,
) -> bool {
    had_local_filter && query.trim().is_empty() && selected_item.is_some()
}

#[cfg(test)]
mod tests {
    use super::{egui, filter_address_enter_repeats, should_reveal_search_selection};

    #[test]
    fn releasing_address_enter_allows_the_next_file_view_press() {
        let ctx = egui::Context::default();
        let mut held = false;
        let mut frame = |editing, pressed| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                filter_address_enter_repeats(ui.ctx(), editing, &mut held);
            });
            ctx.input(|input| input.key_pressed(egui::Key::Enter))
        };
        assert!(frame(true, true));
        assert!(!frame(true, true));
        assert!(!frame(false, true));
        assert!(!frame(false, false));
        assert!(frame(false, true));
        assert!(frame(false, true));
    }

    #[test]
    fn clearing_local_search_reveals_selection_at_its_restored_index() {
        for index in [0, 80, 999] {
            assert!(should_reveal_search_selection(true, "", Some(index)));
            assert!(should_reveal_search_selection(true, "  ", Some(index)));
        }
    }

    #[test]
    fn editing_local_search_or_clearing_without_selection_does_not_request_scroll() {
        assert!(!should_reveal_search_selection(true, "file", Some(80)));
        assert!(!should_reveal_search_selection(false, "file", Some(80)));
        assert!(!should_reveal_search_selection(false, "", Some(80)));
        assert!(!should_reveal_search_selection(true, "", None));
    }
}

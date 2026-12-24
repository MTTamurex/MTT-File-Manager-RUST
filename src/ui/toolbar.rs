use crate::domain::file_entry::{SortMode, ViewMode};
use crate::domain::special_paths::{tag_id_from_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;
use crate::ui::widgets;
use eframe::egui;
use rust_i18n::t;
mod address_bar;
mod address_popup;
mod breadcrumb_view;
mod breadcrumbs;
pub(crate) mod layout_buttons;
mod navigation_buttons;
mod search_input;
pub use address_bar::AddressBar;
use breadcrumbs::breadcrumb_segments;
use layout_buttons::LayoutButtons;

#[derive(Debug, Clone)]
pub enum ToolbarAction {
    Navigate(String),
    GoBack,
    GoForward,
    GoUp,
    Refresh,
    CreateFolder,
    NavigateToComputer,
    NavigateToRecycleBin,
    ToggleViewMode,
    TogglePreviewPanel,
    TogglePreviewPanelAutoHide,
    CycleSidebarMode,
    ToggleDualPanel,
    ChangeSortMode(SortMode),
    ToggleSortDescending,
    ChangeZoom(f32),
    Search(String),
    /// Enter in the search box.
    SubmitSearch,
    ToggleSearchSubfolders,
    /// Dragged items released on a path segment: drop them into its folder.
    DropItemsTo(String),
    OpenSettings,
    StartAddressEdit,
    StartAddressEditWithHistory,
    OpenAddressSuggestion {
        path: std::path::PathBuf,
        is_dir: bool,
    },
    CommitPathInput(String),
    CancelPathInput,
    SelectAddressHistoryPath(String),
}

#[allow(clippy::too_many_arguments)]
pub fn render_toolbar(
    ui: &mut egui::Ui,
    current_path: &str,
    cloud_roots: &[crate::domain::cloud_root::CloudRoot],
    disks: &[(String, String)],
    current_path_display_override: Option<&str>,
    mut address: AddressBar<'_>,
    search_query: &mut String,
    search_includes_subfolders: bool,
    is_item_dragging: bool,
    can_go_back: bool,
    can_go_forward: bool,
    can_go_up: bool,
    _view_mode: ViewMode,
    _sort_mode: SortMode,
    _sort_descending: bool,
    _thumbnail_size: &mut f32,
    show_preview_panel: bool,
    preview_panel_autohide: bool,
    layout_buttons: Option<LayoutButtons>,
    _is_renaming: bool,
    computer_icon: Option<&egui::TextureHandle>,
    svg_manager: &mut SvgIconManager,
    shortcuts: &crate::app::shortcuts::ShortcutBindings,
) -> Option<ToolbarAction> {
    let mut action = None;
    let address_id = ui.make_persistent_id("address_edit");
    if address.editing {
        address.prepare_focus(ui, address_id, shortcuts);
    }

    let layout_buttons = layout_buttons::fitting(ui, layout_buttons);
    ui.horizontal(|ui| {
        ui.style_mut().spacing.item_spacing.x = 8.0;

        let sidebar_action =
            layout_buttons::render_sidebar(ui, svg_manager, layout_buttons, shortcuts);
        action = navigation_buttons::render(
            ui,
            svg_manager,
            [can_go_back, can_go_forward, can_go_up],
            _is_renaming,
            shortcuts,
        )
        .or(sidebar_action);

        if widgets::icon_button(
            ui,
            svg_manager,
            theme::ICON_REFRESH,
            &t!("toolbar.reload"),
            None,
        )
        .clicked()
            && !_is_renaming
        {
            action = Some(ToolbarAction::Refresh);
        }

        ui.separator();

        // The computer root breadcrumb carries this icon; fall back to the
        // pack's "home" glyph when the shell icon is unavailable.
        let computer_icon = computer_icon.map(|texture| texture.id()).or_else(|| {
            let color = if ui.visuals().dark_mode {
                [220, 220, 220, 255]
            } else {
                [60, 60, 60, 255]
            };
            svg_manager
                .get_icon(
                    ui.ctx(),
                    "home",
                    breadcrumb_view::ROOT_ICON_SIZE as u32,
                    color,
                )
                .map(|texture| texture.id())
        });

        // 2. RIGHT-SIDE ELEMENTS (RIGHT -> LEFT)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(4.0);

            // Detalhes (Preview Panel Toggle)
            let details_button = widgets::toggle_icon_button(
                ui,
                svg_manager,
                theme::ICON_DETAILS,
                show_preview_panel,
                &format!(
                    "{} ({})",
                    if show_preview_panel {
                        t!("toolbar.hide_details_panel")
                    } else {
                        t!("toolbar.show_details_panel")
                    },
                    shortcuts.label(crate::app::shortcuts::ShortcutAction::TogglePreviewPanel)
                ),
            );
            if details_button.clicked() {
                action = Some(ToolbarAction::TogglePreviewPanel);
            }
            details_button.context_menu(|ui| {
                let mut autohide = preview_panel_autohide;
                if ui
                    .checkbox(&mut autohide, t!("toolbar.auto_hide"))
                    .clicked()
                {
                    action = Some(ToolbarAction::TogglePreviewPanelAutoHide);
                    ui.close();
                }
            });
            if let Some(toggle) =
                layout_buttons::render_dual_panel(ui, svg_manager, layout_buttons, shortcuts)
            {
                action = Some(toggle);
            }

            ui.separator();

            if widgets::toggle_icon_button(
                ui,
                svg_manager,
                "folder",
                search_includes_subfolders,
                &t!("toolbar.include_subfolders"),
            )
            .clicked()
            {
                action = Some(ToolbarAction::ToggleSearchSubfolders);
            }

            // Search
            let input_height = 26.0;
            let search_width = (ui.available_width() * 0.45).clamp(120.0, 250.0);
            // Creates a container visually similar to an input, but manual to contain the button
            let (search_rect, search_resp) = ui.allocate_exact_size(
                egui::vec2(search_width, input_height),
                egui::Sense::click_and_drag(),
            );

            // Draw background for search field
            let visuals = ui.style().interact(&search_resp);
            ui.painter().rect_filled(
                search_rect,
                visuals.corner_radius,
                theme::input_bg_color(ui.ctx()),
            );
            ui.painter().rect_stroke(
                search_rect,
                visuals.corner_radius,
                ui.visuals().widgets.inactive.bg_stroke,
                egui::StrokeKind::Inside,
            );

            let mut search_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(search_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );

            // Left padding
            search_ui.add_space(6.0);

            // Search icon (now inside the bar, on the left, premium style)
            crate::ui::svg_icons::icon_image(&mut search_ui, svg_manager, "search", 14.0);
            search_ui.add_space(4.0);

            let has_text = !search_query.is_empty();
            // The text field leaves room for the clear button, the item spacing
            // egui inserts before it, and a right padding matching the left one.
            const CLEAR_BUTTON_WIDTH: f32 = 22.0;
            const RIGHT_PADDING: f32 = 6.0;
            let clear_reserve = if has_text {
                search_ui.spacing().item_spacing.x + CLEAR_BUTTON_WIDTH
            } else {
                0.0
            };
            let text_available_w = search_ui.available_width() - clear_reserve - RIGHT_PADDING;

            let hint = egui::RichText::new(t!("toolbar.search_placeholder"))
                .color(egui::Color32::from_gray(120));
            let address_first = address.editing
                && search_input::address_finishes_first(ui, address_id, search_rect);
            let text_resp = search_ui.add_sized(
                egui::vec2(text_available_w, input_height - 2.0),
                egui::TextEdit::singleline(search_query)
                    .interactive(!address_first)
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
                    .hint_text(hint)
                    .text_color(theme::text_color(ui.ctx()))
                    .vertical_align(egui::Align::Center),
            );
            if let Some(search_action) = search_input::action(
                &mut search_ui,
                &text_resp,
                search_query,
                *address.focus_request || address_first,
            ) {
                action = Some(search_action);
            }

            // Clear Button (X)
            if has_text {
                let (clear_rect, _) = search_ui.allocate_exact_size(
                    egui::vec2(CLEAR_BUTTON_WIDTH, search_rect.height() - 2.0),
                    egui::Sense::hover(),
                );
                if address_bar::render_centered_clear_button(
                    &mut search_ui,
                    clear_rect,
                    "clear_search",
                    &t!("toolbar.clear_search"),
                )
                .clicked()
                    && !address_first
                {
                    search_query.clear();
                    action = Some(ToolbarAction::Search(String::new()));
                }
            }

            // Focus input when clicking empty container
            if search_resp.clicked() && !address_first {
                text_resp.request_focus();
            }

            ui.separator();

            // 3. ADDRESS BAR (Breadcrumbs or Editing)
            // Same technique as search bar: allocate + new_child
            let addr_width = (ui.available_width() - 4.0).max(100.0);
            let (addr_rect, addr_resp) =
                ui.allocate_exact_size(egui::vec2(addr_width, input_height), egui::Sense::click());

            // Draw background
            ui.painter()
                .rect_filled(addr_rect, 4.0, theme::input_bg_color(ui.ctx()));
            ui.painter().rect_stroke(
                addr_rect,
                4.0,
                ui.visuals().widgets.inactive.bg_stroke,
                egui::StrokeKind::Inside,
            );

            // Create child UI inside the rectangle (same as search)
            let mut addr_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(addr_rect.shrink2(egui::vec2(4.0, 1.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            addr_ui.set_clip_rect(addr_rect);

            if address.editing {
                if let Some(edit_action) =
                    address.render(&mut addr_ui, addr_rect, current_path, address_id)
                {
                    // Clicking another toolbar control also dismisses the editor.
                    if action.is_none() || !matches!(edit_action, ToolbarAction::CancelPathInput) {
                        action = Some(edit_action);
                    }
                }
            } else {
                addr_ui.spacing_mut().item_spacing.x = 2.0;

                if let Some(display) = current_path_display_override
                    .filter(|_| tag_id_from_view_path(current_path).is_some())
                {
                    let segments = [
                        (t!("nav.computer").to_string(), COMPUTER_VIEW_ID.to_owned()),
                        (display.to_owned(), current_path.to_owned()),
                    ];
                    if let Some(navigation) = breadcrumb_view::render(
                        &mut addr_ui,
                        &segments,
                        is_item_dragging,
                        computer_icon,
                    ) {
                        action = Some(navigation);
                    }
                } else if let Some(display) = current_path_display_override {
                    addr_ui.label(
                        egui::RichText::new(display)
                            .size(13.0)
                            .color(theme::text_color(addr_ui.ctx())),
                    );
                } else if current_path == COMPUTER_VIEW_ID {
                    // Same widget as the computer root inside longer trails,
                    // so icon spacing and font match.
                    let segments = [(t!("nav.computer").to_string(), COMPUTER_VIEW_ID.to_owned())];
                    if let Some(navigation) = breadcrumb_view::render(
                        &mut addr_ui,
                        &segments,
                        is_item_dragging,
                        computer_icon,
                    ) {
                        action = Some(navigation);
                    }
                } else if current_path == RECYCLE_BIN_VIEW_ID {
                    addr_ui.label(
                        egui::RichText::new(t!("nav.recycle_bin"))
                            .size(13.0)
                            .color(theme::text_color(addr_ui.ctx())),
                    );
                } else {
                    // Cache also tracks locale and discovered cloud metadata.
                    let mut segments = breadcrumb_segments(current_path, cloud_roots);
                    breadcrumbs::decorate_drive_segments(
                        current_path,
                        &mut segments,
                        cloud_roots,
                        disks,
                    );
                    if let Some(navigation) = breadcrumb_view::render(
                        &mut addr_ui,
                        &segments,
                        is_item_dragging,
                        computer_icon,
                    ) {
                        action = Some(navigation);
                    }
                }

                // Click on empty area opens editing
                if addr_resp.clicked() && action.is_none() {
                    action = Some(ToolbarAction::StartAddressEditWithHistory);
                }
            }

            if matches!(
                action,
                Some(ToolbarAction::StartAddressEdit)
                    | Some(ToolbarAction::StartAddressEditWithHistory)
            ) {
                *address.focus_request = true;
            }
        });
    });

    action
}

#[cfg(test)]
mod tests;

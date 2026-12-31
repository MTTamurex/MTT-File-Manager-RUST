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
#[cfg(test)]
use layout_buttons::LayoutButtons;
pub use layout_buttons::ToolbarLayout;
pub(crate) use navigation_buttons::commands as navigation_commands;
pub(super) use search_input::focus_local_search;

const INPUT_HEIGHT: f32 = 26.0;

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
    layout: ToolbarLayout,
    _is_renaming: bool,
    computer_icon: Option<&egui::TextureHandle>,
    svg_manager: &mut SvgIconManager,
    shortcuts: &crate::app::shortcuts::ShortcutBindings,
) -> Option<ToolbarAction> {
    let mut action = None;
    // The integrated caption and the standalone toolbar have different parent UIs.
    let address_id = egui::Id::new("address_edit");
    if address.editing {
        address.prepare_focus(ui, address_id, shortcuts);
    }

    let (layout_buttons, show_navigation, search_size) = match layout {
        ToolbarLayout::Classic(buttons) => (layout_buttons::fitting(ui, buttons), true, None),
        ToolbarLayout::Integrated {
            navigation,
            search_width,
            ..
        } => {
            // Both single-line editors need six points for their inset and margins.
            let height = (ui.text_style_height(&egui::TextStyle::Body) + 6.0)
                .ceil()
                .clamp(INPUT_HEIGHT, 32.0);
            (None, navigation, Some(egui::vec2(search_width, height)))
        }
    };
    let classic = search_size.is_none();
    ui.horizontal(|ui| {
        let narrow = classic && ui.available_width() < 390.0;
        ui.spacing_mut().item_spacing.x = match layout {
            ToolbarLayout::Integrated { gap, .. } => gap,
            ToolbarLayout::Classic(_) if narrow => 3.0,
            ToolbarLayout::Classic(_) => 8.0,
        };

        let sidebar_action =
            layout_buttons::render_sidebar(ui, svg_manager, layout_buttons, shortcuts);
        let mut navigation = |ui: &mut egui::Ui| {
            let mut command = navigation_buttons::render(
                ui,
                svg_manager,
                [can_go_back, can_go_forward, can_go_up],
                _is_renaming,
                shortcuts,
            );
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
                command = Some(ToolbarAction::Refresh);
            }
            command
        };
        if narrow {
            ui.menu_button("…", |ui| {
                action = ui.horizontal(&mut navigation).inner;
                if action.is_some() {
                    ui.close();
                }
            })
            .response
            .on_hover_text(t!("command_palette.navigation"));
        } else if show_navigation {
            action = navigation(ui).or(sidebar_action);
        }

        if classic {
            ui.separator();
        }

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
            if classic {
                ui.add_space(4.0);
            }

            if let Some(toggle) =
                layout_buttons::render_dual_panel(ui, svg_manager, layout_buttons, shortcuts)
            {
                action = Some(toggle);
            }

            if layout_buttons.is_some() {
                ui.separator();
            }

            if let Some(search_action) = search_input::render(
                ui,
                svg_manager,
                search_query,
                search_includes_subfolders,
                &address,
                address_id,
                search_size,
            ) {
                action = Some(search_action);
            }

            if classic {
                ui.separator();
            }

            // 3. ADDRESS BAR (Breadcrumbs or Editing)
            let inset = if classic { 4.0 } else { 0.0 };
            let addr_width = (ui.available_width() - inset).max(0.0);
            let height = search_size.map_or(INPUT_HEIGHT, |size| size.y);
            let (addr_rect, addr_resp) =
                ui.allocate_exact_size(egui::vec2(addr_width, height), egui::Sense::click());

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
                if !classic && addr_width < 100.0 {
                    // Keep space for the current folder beside the ancestor menu.
                    addr_ui.spacing_mut().button_padding.x = 1.0;
                    addr_ui.spacing_mut().item_spacing.x = 1.0;
                }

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

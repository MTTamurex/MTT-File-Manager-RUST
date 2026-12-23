use crate::app::navigation_state::SettingsSection;
use crate::app::ImageViewerApp;
use crate::ui::theme;
use crate::ui::video_overlay::WindowOverlay;
use eframe::egui::{self, Color32, Margin, Stroke};

const BACKDROP_ALPHA: u8 = 72;
const SIDEBAR_WIDTH: f32 = 220.0;
const WINDOW_RADIUS: f32 = 10.0;

mod background;
mod body_scroll;
mod content_scroll;
#[cfg(target_os = "windows")]
mod drag_preview;
mod geometry;
mod keyboard;
mod sidebar;
mod title_bar;
pub(crate) use background::{cancel_pending_scroll, disable_background, finish_input};
#[cfg(test)]
use keyboard::settings_escape_closes_window;
use sidebar::render_settings_sidebar;
use title_bar::render_settings_title_bar;
#[cfg(test)]
mod tests;

pub struct SettingsWindowOutput {
    pub keep_open: bool,
    pub(crate) video_overlay: Option<WindowOverlay>,
    pub language_changed: bool,
    pub theme_changed: bool,
    pub startup_date_changed: bool,
    pub backend_changed: bool,
    pub interpolation_changed: bool,
    pub video_gpu_changed: bool,
    pub shortcuts_changed: bool,
    pub quick_access_changed: bool,
    pub recycle_bin_changed: bool,
    pub minimize_to_tray_changed: bool,
    pub tags_changed: bool,
    pub diagnostic_mode_changed: bool,
    pub open_diagnostic_folder: bool,
    pub default_file_manager_action: Option<bool>,
    pub win_e_action: Option<bool>,
}

fn backdrop_layer() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("settings_window_backdrop"),
    )
}

fn dismiss_popup(ctx: &egui::Context) {
    if !egui::Popup::is_any_open(ctx) {
        return;
    }
    // Popup::close_all would also dismiss menus in other native windows.
    let window = geometry::window_layer();
    let layers = ctx.memory(|memory| {
        memory
            .layer_ids()
            .skip_while(|layer| *layer != window)
            .skip(1)
            .filter(|layer| layer.order == window.order && memory.areas().is_visible(layer))
            .map(|layer| layer.id)
            .collect::<Vec<_>>()
    });
    if let Some(id) = layers
        .into_iter()
        .find(|&id| egui::Popup::is_id_open(ctx, id))
    {
        egui::Popup::close_id(ctx, id);
    }
}

pub(super) fn backdrop_visible(ctx: &egui::Context) -> bool {
    // egui renders the backdrop now but applies its modal focus limit next pass.
    ctx.memory(|memory| memory.areas().is_visible(&backdrop_layer()))
}

/// Render the modal backdrop BEFORE panels to block their input.
/// Returns true if the backdrop was clicked (should close the window).
pub fn render_settings_backdrop(ctx: &egui::Context) -> bool {
    let screen_rect = ctx.viewport_rect();
    let mut close_from_backdrop = false;
    let layer = backdrop_layer();
    ctx.memory_mut(|memory| memory.set_modal_layer(layer));
    egui::Area::new(layer.id)
        .fixed_pos(screen_rect.min)
        .order(layer.order)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());
            let backdrop_rect = ui.max_rect();
            let backdrop_resp = ui.interact(
                backdrop_rect,
                ui.id().with("settings_window_backdrop_interact"),
                egui::Sense::CLICK | egui::Sense::DRAG,
            );
            ui.painter().rect_filled(
                backdrop_rect,
                0.0,
                Color32::from_black_alpha(BACKDROP_ALPHA),
            );
            if backdrop_resp.clicked() {
                close_from_backdrop = true;
            }
        });
    close_from_backdrop
}

fn show_body<R>(ui: &mut egui::Ui, keep_open: bool, contents: impl FnOnce(&mut egui::Ui) -> R) {
    geometry::block_content_drag(ui);
    // egui hit-tests before we trim the event list. Hide a discarded click
    // while the body and its popups process edits made before dismissal.
    let pointer = ui.input_mut(|input| {
        (!keep_open
            && input.pointer.primary_clicked()
            && keyboard::primary_release(&input.events).is_none())
        .then(|| std::mem::take(&mut input.pointer))
    });
    body_scroll::show(ui, contents);
    if let Some(pointer) = pointer {
        ui.input_mut(|input| input.pointer = pointer);
    }
}

fn window_frame(ctx: &egui::Context, colors: &theme::SettingsColors) -> egui::Frame {
    egui::Frame::new()
        .inner_margin(Margin::same(0))
        .corner_radius(WINDOW_RADIUS)
        .fill(theme::effects::overlay(ctx, colors.sidebar))
        .stroke(Stroke::new(1.0, colors.card_border))
        .shadow(egui::epaint::Shadow {
            spread: 8,
            blur: 24,
            color: Color32::from_black_alpha(70),
            offset: [0, 8],
        })
}

pub fn render_settings_window(
    ctx: &egui::Context,
    app: &mut ImageViewerApp,
    close_from_backdrop: bool,
) -> SettingsWindowOutput {
    let mut keep_open = app.navigation_state.show_settings_window;
    let mut language_changed = false;
    let mut theme_changed = false;
    let mut startup_date_changed = false;
    let mut backend_changed = false;
    let mut video_gpu_changed = false;
    let mut interpolation_changed = false;
    let mut shortcuts_changed = false;
    let mut quick_access_changed = false;
    let mut recycle_bin_changed = false;
    let mut minimize_to_tray_changed = false;
    let mut tags_changed = false;
    let mut diagnostic_mode_changed = false;
    let mut open_diagnostic_folder = false;
    let mut default_file_manager_action = None;
    let mut win_e_action = None;

    if keyboard::dismissal_requested(ctx, &mut app.shortcut_editor, close_from_backdrop) {
        keep_open = false;
    }

    let dark_mode = ctx.global_style().visuals.dark_mode;
    let colors = theme::settings_colors(ctx);
    let frame = window_frame(ctx, &colors);
    let mut video_overlay = None;

    // Keep resize cursors and interaction without egui's highlighted edge.
    let original_style = ctx.global_style();
    let mut window_style = (*original_style).clone();
    window_style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    window_style.visuals.widgets.active.bg_stroke = Stroke::NONE;
    ctx.set_global_style(window_style);

    let window_response = geometry::window(ctx, app.layout.settings_window_geometry)
        .frame(frame)
        .show(ctx, |ui| {
            ui.visuals_mut().widgets.hovered.bg_stroke =
                original_style.visuals.widgets.hovered.bg_stroke;
            ui.visuals_mut().widgets.active.bg_stroke =
                original_style.visuals.widgets.active.bg_stroke;
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);

            render_settings_title_bar(ui, &mut app.svg_icon_manager, dark_mode, &mut keep_open);
            let (divider, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter()
                .hline(divider.x_range(), divider.center().y, (1.0, colors.card_border));
            show_body(ui, keep_open, |ui| ui.horizontal_top(|ui| {
                let panel_height = ui.available_height();
                ui.allocate_ui_with_layout(
                    egui::vec2(SIDEBAR_WIDTH, panel_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin {
                                left: 12,
                                right: 12,
                                top: 4,
                                bottom: 8,
                            })
                            .show(ui, |ui| {
                                render_settings_sidebar(
                                    ui,
                                    &mut app.navigation_state.active_settings_section,
                                )
                            });
                    },
                );

                if app.navigation_state.active_settings_section != SettingsSection::Shortcuts
                    && app.shortcut_editor.is_capturing()
                {
                    app.shortcut_editor.clear();
                }

                let (sep_rect, _) =
                    ui.allocate_exact_size(egui::vec2(1.0, panel_height), egui::Sense::hover());
                ui.painter().rect_filled(sep_rect, 0.0, colors.card_border);

                let content_size = egui::vec2(ui.available_width(), panel_height);
                ui.allocate_ui_with_layout(
                    content_size,
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            egui::CornerRadius {
                                se: WINDOW_RADIUS as u8,
                                ..Default::default()
                            },
                            theme::effects::content(ctx, colors.content),
                        );
                        egui::Frame::new()
                            .inner_margin(Margin {
                                left: 28,
                                right: 24,
                                top: 20,
                                bottom: 16,
                            })
                            .show(ui, |ui| {
                                let current_section = app.navigation_state.active_settings_section;
                                let mut render_content = |ui: &mut egui::Ui| {
                                        match current_section {
                                        SettingsSection::General => {
                                            let general = crate::ui::components::general_settings::render_general_settings_section(ui, app);
                                            language_changed |= general.language_changed;
                                            startup_date_changed |= general.startup_date_changed;
                                            quick_access_changed |= general.quick_access_changed;
                                            recycle_bin_changed |= general.recycle_bin_changed;
                                            minimize_to_tray_changed |= general.minimize_to_tray_changed;
                                            default_file_manager_action = general.default_file_manager_action;
                                            win_e_action = general.win_e_action;
                                        }
                                        SettingsSection::FileBrowsing => {
                                            crate::ui::components::explorer_settings::render(ui, app);
                                        }
                                        SettingsSection::FileOperations => {
                                            crate::ui::components::copy_engine_settings::render(ui, app);
                                        }
                                        SettingsSection::Appearance => {
                                            theme_changed |= crate::ui::components::appearance_settings::render_appearance_page(ui, app);
                                        }
                                        SettingsSection::Diagnostics => {
                                            let diagnostics = crate::ui::components::diagnostics_settings::render(ui, &mut app.diagnostic_mode);
                                            diagnostic_mode_changed |= diagnostics.mode_changed;
                                            open_diagnostic_folder |= diagnostics.open_folder;
                                        }
                                        SettingsSection::Graphics => {
                                            let (backend, interpolation) = crate::ui::components::backend_settings::render_backend_settings_section(
                                                ui,
                                                crate::ui::components::backend_settings::ActiveGraphics {
                                                    backend: &app.active_gpu_backend,
                                                    device: &app.active_gpu_device,
                                                },
                                                &mut app.gpu_backend_preference,
                                                &mut app.scroll_interpolation_enabled,
                                            );
                                            backend_changed |= backend;
                                            interpolation_changed |= interpolation;
                                            video_gpu_changed |= crate::ui::components::video_gpu_settings::render_video_gpu_section(
                                                ui,
                                                &mut app.video_gpu_preference,
                                                app.gpu_single_adapter,
                                            );
                                        }
                                        SettingsSection::Shortcuts => {
                                            shortcuts_changed |= crate::ui::components::shortcut_settings::render_shortcut_settings_section(
                                                ui,
                                                &mut app.shortcuts,
                                                &mut app.shortcut_editor,
                                            );
                                        }
                                        SettingsSection::Tags => {
                                            let tag_output = crate::ui::components::tag_settings::render_tag_settings_section(ui, app);
                                            tags_changed |= tag_output.show_tags_changed;
                                        }
                                        SettingsSection::Organizer => {
                                            crate::ui::components::organizer_settings::render_organizer_settings_section(ui, app);
                                        }
                                        SettingsSection::Indexing => {
                                            crate::ui::components::indexing_settings::render_indexing_settings_section(ui, app);
                                        }
                                        SettingsSection::VirtualDrives => {
                                            crate::ui::components::virtual_drive_settings::render_virtual_drive_settings_section(ui);
                                        }
                                        SettingsSection::About => {
                                            crate::ui::components::about_settings::render_about_settings_section(ui, app);
                                        }
                                        }
                                    };
                                // Tags owns separate list/detail scroll areas;
                                // an outer scroll would move its search toolbar.
                                if current_section == SettingsSection::Tags {
                                    render_content(ui);
                                } else {
                                    content_scroll::show(ui, render_content);
                                }
                            });
                    },
                );
            }));
            video_overlay = WindowOverlay::from_body(ui, frame);
        });

    ctx.set_global_style(original_style);

    if let Some(response) = window_response {
        let response = response.response;
        #[cfg(target_os = "windows")]
        if keep_open
            && video_overlay.is_some()
            && app.media_preview.as_ref().is_some_and(|preview| {
                preview.is_visible() && !preview.is_detached() && preview.get_hwnd().is_some()
            })
            && app
                .native_hwnd
                .is_some_and(|owner| drag_preview::show(ctx, &response, owner, colors.sidebar))
        {
            video_overlay = None;
        }
        let geometry =
            crate::app::settings_window_geometry::SettingsWindowGeometry::from_rect(response.rect);
        if geometry.is_some() && app.layout.settings_window_geometry != geometry {
            app.layout.settings_window_geometry = geometry;
            app.save_preferences();
        }
    }

    SettingsWindowOutput {
        keep_open,
        video_overlay,
        language_changed,
        theme_changed,
        startup_date_changed,
        backend_changed,
        interpolation_changed,
        video_gpu_changed,
        shortcuts_changed,
        quick_access_changed,
        recycle_bin_changed,
        minimize_to_tray_changed,
        tags_changed,
        diagnostic_mode_changed,
        open_diagnostic_folder,
        default_file_manager_action,
        win_e_action,
    }
}

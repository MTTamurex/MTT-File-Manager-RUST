use crate::app::layout_state::LayoutState;
use crate::app::sidebar_mode::SidebarMode;
use crate::app::ImageViewerApp;
use eframe::egui;

mod autohide;
mod content;
mod docks;
mod folder_error;
mod panel_tab_bar;
mod sidebar_actions;
mod sidebar_layout;
mod sidebar_panel;
pub(crate) mod vertical_tabs;

// Sidebar width constraints
const LEFT_SIDEBAR_MIN: f32 = 150.0;
const LEFT_SIDEBAR_MAX: f32 = 500.0;
const RIGHT_SIDEBAR_MIN: f32 = 250.0;
const RIGHT_SIDEBAR_MAX: f32 = 500.0;
const RESIZE_HANDLE_WIDTH: f32 = 6.0;

pub(crate) use sidebar_layout::restore_drives_height as restore_sidebar_drives_height;

fn window_docks(app: &ImageViewerApp, width: f32) -> docks::Docks {
    docks::Docks::measure(
        width,
        app.explorer_preferences.sidebar_mode,
        app.show_preview_panel,
        &app.layout,
        app.tab_preferences.layout,
        app.dual_panel_enabled,
    )
}

pub(crate) fn file_area_width(app: &ImageViewerApp, width: f32) -> f32 {
    let docks = window_docks(app, width);
    width - docks.sidebar - docks.tabs - docks.preview
}

/// Reserve the focus outline on both sides. Changing a pane's width on focus
/// would reflow Gallery rows and move the scroll anchor on every switch.
pub(in crate::ui) fn dual_panel_viewports(
    active: egui::Rect,
    inactive: egui::Rect,
    border: f32,
) -> (egui::Rect, egui::Rect) {
    let inset = |rect: egui::Rect| {
        let x = border.min(rect.width() * 0.5);
        egui::Rect::from_min_max(
            rect.min + egui::vec2(x, 0.0),
            rect.max - egui::vec2(x, border.min(rect.height())),
        )
    };
    (inset(active), inset(inactive))
}

pub fn render_panels(app: &mut ImageViewerApp, root_ui: &mut egui::Ui, frame: &mut eframe::Frame) {
    let ctx = root_ui.ctx().clone();
    let t_panels_start = std::time::Instant::now();
    let panel_region = root_ui.available_rect_before_wrap();
    let measure = |app: &ImageViewerApp| window_docks(app, panel_region.width());
    let mut docks = measure(app);

    // Apply resizing before laying out the docked panels.
    let t_resize = std::time::Instant::now();
    if root_ui.is_enabled() && !app.navigation_state.show_settings_window {
        let original = app.tab_preferences.layout;
        docks.resize(
            &ctx,
            panel_region,
            app.explorer_preferences.sidebar_mode,
            &mut app.layout,
            &mut app.tab_preferences.layout,
        );
        if original != app.tab_preferences.layout
            || (app.tab_preferences.layout_dirty && ctx.input(|i| i.pointer.primary_released()))
        {
            app.save_tab_layout(ctx.input(|i| i.pointer.primary_down()));
        }
        docks = measure(app);
    }
    let overlays = autohide::update(app, &ctx, panel_region, docks.sidebar_offset());
    let tab_overlay = vertical_tabs::overlay(
        root_ui,
        docks,
        app.tab_preferences.layout,
        overlays.left.is_some() || app.global_search.active,
        app.tab_dialog.is_some(),
    );
    let resize_ms = t_resize.elapsed().as_millis();

    let t_sidebar = std::time::Instant::now();
    if docks.tabs_first {
        vertical_tabs::render(app, root_ui, docks.tabs, tab_overlay);
    } else {
        root_ui.skip_ahead_auto_ids(1);
    }
    let sidebar_action = sidebar_panel::render(app, root_ui, overlays.left, docks.sidebar);
    if !docks.tabs_first {
        vertical_tabs::render(app, root_ui, docks.tabs, tab_overlay);
    } else {
        root_ui.skip_ahead_auto_ids(1);
    }
    let sidebar_ms = t_sidebar.elapsed().as_millis();
    // Navigation I/O is deliberately excluded from sidebar render timing.
    if let Some(action) = sidebar_action {
        let _diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "sidebar_action",
            );
        sidebar_actions::handle(app, action);
    }

    let t_preview = std::time::Instant::now();
    let mut diagnostic_stage =
        crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new("panel_preview");
    content::render_preview_panel_layout(app, root_ui, frame, overlays.right, measure(app).preview);
    // Include requests just dispatched by the preview's action handler, and
    // keep their timeout armed after the selection changes or the overlay closes.
    if let Some(delay) = app
        .folder_size_state
        .next_request_timeout(std::time::Instant::now())
    {
        ctx.request_repaint_after(delay);
    }
    let preview_ms = t_preview.elapsed().as_millis();

    let t_central = std::time::Instant::now();
    diagnostic_stage.lap("panel_central");
    content::render_central_panel_layout(app, root_ui);
    if let Some(request) = crate::ui::new_tab_request::take(&ctx) {
        if !app.tab_navigation_blocked() {
            app.open_locations_in_new_tabs(request.panel, &request.paths, request.ctrl);
        }
    }
    app.process_pending_pinned_navigation();
    app.process_pending_archive_activations();
    app.process_pending_extracted_folders();
    let central_ms = t_central.elapsed().as_millis();
    diagnostic_stage.lap("panel_focus_release");

    // Release focus back to the main window when clicking outside the player.
    #[cfg(target_os = "windows")]
    {
        use crate::ui::components::MediaPreview;
        if ctx.input(|i| i.pointer.any_pressed()) {
            if let Some(MediaPreview::Video(ref player)) = app.media_preview {
                player.release_focus_auto();
            }
        }
    }

    let total_ms = t_panels_start.elapsed().as_millis();
    if total_ms > 120 {
        let items_len = app.items.len();
        let all_items_len = app.all_items.len();
        let pending_thumbs = app.pending_thumbnails.len();
        let loading_icons = app.loading_icons.len();
        log::warn!(
            "[PERF] Slow render_panels breakdown: resize={}ms sidebar={}ms preview={}ms central={}ms total={}ms | view={:?} items={} all_items={} loading_folder={} pending_thumbs={} loading_icons={}",
            resize_ms,
            sidebar_ms,
            preview_ms,
            central_ms,
            total_ms,
            app.view_mode,
            items_len,
            all_items_len,
            app.is_loading_folder,
            pending_thumbs,
            loading_icons,
        );
    }
}

fn dragged_edge(ctx: &egui::Context, id: &str, region: egui::Rect, edge: f32) -> Option<f32> {
    let response = resize_handle(ctx, id, region, edge)?;
    // egui hit-tests the last pointer position. The first movement can cross
    // the entire strip, in either direction, before the next frame.
    let press = ctx.input(|input| {
        if input.pointer.primary_down() {
            primary_button_position(input, true)
        } else {
            None
        }
    });
    if press.is_none() && !response.dragged() && !response.drag_stopped() {
        return None;
    }

    // egui can retain a dragged widget while settings hides its divider.
    // Carry the grab offset only across consecutive passes with this handle.
    let grab = response.id.with("grab_offset");
    let pass = ctx.cumulative_pass_nr();
    let previous = ctx.data_mut(|data| data.remove_temp::<(u64, f32)>(grab));
    let offset = if ctx.input(resize_interrupted) {
        None
    } else if let Some(origin) = press {
        // An overlay above the divider owns any press that started on it.
        (response.enabled()
            && response.interact_rect.contains(origin)
            && ctx.layer_id_at(origin) == Some(response.layer_id))
        .then_some(origin.x - edge)
    } else {
        previous.and_then(|(due, offset)| (due == pass).then_some(offset))
    };
    let Some(offset) = offset else {
        if response.dragged() {
            ctx.stop_dragging();
        }
        return None;
    };
    let x = if press.is_some() || response.dragged_by(egui::PointerButton::Primary) {
        if !response.dragged() {
            // Claim a fast drag before the file view handles it.
            ctx.set_dragged_id(response.id);
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        ctx.data_mut(|data| data.insert_temp(grab, (pass + 1, offset)));
        ctx.pointer_interact_pos()?.x - offset
    } else {
        // The pointer may have moved again after release in the same frame.
        ctx.input(|input| primary_button_position(input, false))?.x - offset
    };
    (x != edge).then_some(x)
}

fn primary_button_position(input: &egui::InputState, pressed: bool) -> Option<egui::Pos2> {
    input.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: state,
            ..
        } if *state == pressed => Some(*pos),
        _ => None,
    })
}

fn resize_interrupted(input: &egui::InputState) -> bool {
    !input.focused
        || input.raw.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::WindowFocused(false)
                    | egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
            )
        })
}

fn resize_handle(
    ctx: &egui::Context,
    id: &str,
    region: egui::Rect,
    edge: f32,
) -> Option<egui::Response> {
    let rect = egui::Rect::from_min_size(
        egui::pos2(edge - RESIZE_HANDLE_WIDTH / 2.0, region.top()),
        egui::vec2(RESIZE_HANDLE_WIDTH, region.height()),
    )
    .intersect(region);
    // An offscreen divider would otherwise move onto the panel when egui constrains the Area.
    if !rect.is_positive() {
        return None;
    }
    let response = egui::Area::new(egui::Id::new(id))
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain_to(region)
        // Above the root panel, below auto-hidden sidebars and popups.
        .order(egui::Order::Background)
        // This invisible strip only supports pointer input.
        .show(ctx, |ui| ui.allocate_rect(rect, egui::Sense::DRAG))
        .inner
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
    Some(response)
}

#[cfg(test)]
mod tests;

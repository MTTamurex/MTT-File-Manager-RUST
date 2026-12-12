use crate::app::global_search_state::{GlobalSearchInteractionTarget, RowOrder};
use crate::app::state::ImageViewerApp;
use crate::ui::views::common::should_start_item_drag;
use eframe::egui;

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_selection_and_context_menu(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    response: &egui::Response,
    source_index: usize,
    ordered_indices: &RowOrder,
    row_rect: egui::Rect,
    full_path: &str,
    is_directory: bool,
) {
    if response.clicked() {
        let modifiers = ctx.input(|input| input.modifiers);
        if modifiers.shift {
            app.global_search
                .select_result_range(ordered_indices, source_index);
        } else if modifiers.ctrl {
            app.global_search.toggle_result_selection(source_index);
        } else {
            app.global_search.select_single_result(source_index);
        }
        return;
    }

    if !response.secondary_clicked() {
        return;
    }

    if !app.global_search.selected_indices.contains(&source_index) {
        app.global_search.select_single_result(source_index);
    } else {
        app.global_search.selected_index = Some(source_index);
        app.global_search.interaction_target = GlobalSearchInteractionTarget::Results;
    }
    // The menu acts on the whole selection, which may still be loading.
    if !app.global_search.selection_loaded() {
        return;
    }

    let primary_path = std::path::PathBuf::from(full_path);
    let mut selected_paths = vec![primary_path.clone()];
    selected_paths.extend(
        ordered_indices
            .in_order(&app.global_search.selected_indices)
            .into_iter()
            .filter_map(|idx| app.global_search.result(idx))
            .map(|result| std::path::PathBuf::from(&result.full_path))
            .filter(|path| path != &primary_path),
    );
    let pointer_pos = ctx.pointer_latest_pos().unwrap_or(row_rect.center());
    app.context_menu
        .open_for_global_search(pointer_pos, selected_paths.clone(), is_directory);
    // Virtual Everything lists only know their loaded rows.
    let folder_targets: Vec<std::path::PathBuf> = if app.global_search.everything_view.is_active() {
        app.global_search
            .everything_view
            .loaded_rows()
            .filter(|(_, row)| row.item.is_dir)
            .map(|(_, row)| std::path::PathBuf::from(&row.item.full_path))
            .collect()
    } else {
        app.global_search
            .results
            .iter()
            .filter(|result| result.is_dir)
            .map(|result| std::path::PathBuf::from(&result.full_path))
            .collect()
    };
    app.context_menu
        .capture_folder_targets(folder_targets.iter().map(std::path::PathBuf::as_path));
    app.populate_context_menu(ctx, &selected_paths, false, None);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn maybe_start_drag(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    response: &egui::Response,
    source_index: usize,
    ordered_indices: &RowOrder,
    is_directory: bool,
    is_renaming: bool,
    actions_rect: egui::Rect,
    icon: Option<egui::TextureHandle>,
) {
    let (press_origin, pointer_pos, primary_down) = ctx.input(|input| {
        (
            input.pointer.press_origin(),
            input.pointer.interact_pos(),
            input.pointer.button_down(egui::PointerButton::Primary),
        )
    });
    let pressed_action_button = press_origin.is_some_and(|origin| actions_rect.contains(origin));
    if is_renaming
        || pressed_action_button
        || !should_start_item_drag(
            response.drag_started_by(egui::PointerButton::Primary),
            response.dragged_by(egui::PointerButton::Primary),
            primary_down,
            response.is_pointer_button_down_on() && primary_down,
            press_origin,
            pointer_pos,
        )
    {
        return;
    }

    if !app.global_search.selected_indices.contains(&source_index) {
        app.global_search.select_single_result(source_index);
    }
    if !app.global_search.selection_loaded() {
        return;
    }
    let paths = ordered_indices
        .in_order(&app.global_search.selected_indices)
        .into_iter()
        .filter_map(|idx| app.global_search.result(idx))
        .map(|result| std::path::PathBuf::from(&result.full_path))
        .collect();
    app.begin_global_search_drag(paths, is_directory, icon);
}

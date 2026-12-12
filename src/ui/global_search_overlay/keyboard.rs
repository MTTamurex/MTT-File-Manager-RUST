//! File shortcuts apply only to the explicit, visible search selection.
use super::actions::ResultAction;
use crate::app::global_search_state::{GlobalSearchState, RowOrder};
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use eframe::egui;
use std::path::PathBuf;

const SEARCH_INPUT_KEY: &str = "global_search_input_widget";

pub(super) fn remember_search_input(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(SEARCH_INPUT_KEY), id));
}

/// Enter and the preview key act on results unless another control has
/// keyboard focus: that control handles the key itself.
pub(super) fn result_keys_allowed(ctx: &egui::Context) -> bool {
    match ctx.memory(|memory| memory.focused()) {
        None => true,
        Some(focused) => {
            ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::new(SEARCH_INPUT_KEY)))
                == Some(focused)
        }
    }
}

pub(super) fn selection_action(
    state: &mut GlobalSearchState,
    shortcuts: &ShortcutBindings,
    ctx: &egui::Context,
    ordered_indices: &RowOrder,
) -> Option<ResultAction> {
    // Filter text fields can retain focus even when the result selection is active.
    if ctx.egui_wants_keyboard_input() {
        return None;
    }
    if shortcuts.is_triggered(ShortcutAction::SelectAll, ctx) {
        state.selected_indices.clear();
        match ordered_indices {
            RowOrder::Indices(indices) => state.selected_indices.extend(indices.iter().copied()),
            // Select-all over a virtual list takes the rows it has loaded:
            // only those have paths to act on.
            RowOrder::Rows(_) => state.selected_indices.extend(
                state
                    .everything_view
                    .loaded_rows()
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>(),
            ),
        }
        state.selected_index = ordered_indices
            .in_order(&state.selected_indices)
            .first()
            .copied();
        state.selection_anchor = state.selected_index;
        return None;
    }
    // Act only on the whole selection; a virtual list may still be reading
    // some rows. Delete keys are still consumed, so they never reach the
    // main window.
    let loaded = state.selection_loaded();
    let paths = || {
        ordered_indices
            .in_order(&state.selected_indices)
            .into_iter()
            .filter_map(|idx| state.result(idx))
            .map(|result| PathBuf::from(&result.full_path))
            .collect::<Vec<_>>()
    };
    // Permanent delete must take precedence, including customized shortcut bindings.
    if shortcuts.consume_triggered(ShortcutAction::DeletePermanently, ctx) {
        if !loaded {
            return None;
        }
        let paths = paths();
        return (!paths.is_empty()).then_some(ResultAction::Delete(paths, true));
    }
    if shortcuts.consume_triggered(ShortcutAction::Delete, ctx) {
        if !loaded {
            return None;
        }
        let paths = paths();
        return (!paths.is_empty()).then_some(ResultAction::Delete(paths, false));
    }
    if !loaded {
        return None;
    }
    if shortcuts.is_triggered(ShortcutAction::Copy, ctx) {
        return Some(ResultAction::Copy(paths()));
    }
    if shortcuts.is_triggered(ShortcutAction::Cut, ctx) {
        return Some(ResultAction::Cut(paths()));
    }
    if shortcuts.is_triggered(ShortcutAction::Rename, ctx) && state.selected_indices.len() == 1 {
        return state.selected_index.map(ResultAction::BeginRename);
    }
    None
}

#[cfg(test)]
#[path = "keyboard_tests.rs"]
mod tests;

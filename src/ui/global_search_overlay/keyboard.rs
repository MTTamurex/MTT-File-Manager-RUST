//! File shortcuts apply only to the explicit, visible search selection.
use super::actions::ResultAction;
use crate::app::global_search_state::{
    GlobalSearchInteractionTarget, GlobalSearchState, RenameFocus, RowOrder,
};
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use eframe::egui;
use std::path::PathBuf;

const SEARCH_INPUT_KEY: &str = "global_search_input_widget";
const FILTER_INPUT_KEY: &str = "global_search_filter_input";
const INTERRUPTED_FILTER_KEY: &str = "global_search_interrupted_filter";

// A filter can own the keyboard while the selected files remain the search
// interaction target. Remember the actual editor, not just the selection.
pub(super) fn track_filter_focus(input: &egui::Response) {
    let interrupted = egui::Id::new(INTERRUPTED_FILTER_KEY);
    if input.ctx.data(|d| d.get_temp(interrupted)) == Some(input.id) {
        // The previous modal layer can clear focus during widget registration.
        input.request_focus();
        input.ctx.data_mut(|d| d.remove::<egui::Id>(interrupted));
    }
    if input.has_focus() {
        input
            .ctx
            .data_mut(|data| data.insert_temp(egui::Id::new(FILTER_INPUT_KEY), input.id));
    }
}

pub(super) fn clear_filter_focus(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<egui::Id>(egui::Id::new(FILTER_INPUT_KEY));
        d.remove::<egui::Id>(egui::Id::new(INTERRUPTED_FILTER_KEY));
    });
}

pub(super) fn track_query_focus(search: &mut GlobalSearchState, input: &egui::Response) {
    if std::mem::take(&mut search.focus_request) {
        input.request_focus();
        search.interaction_target = GlobalSearchInteractionTarget::SearchInput;
    }
    input
        .ctx
        .data_mut(|data| data.insert_temp(egui::Id::new(SEARCH_INPUT_KEY), input.id));
}

fn search_input(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp(egui::Id::new(SEARCH_INPUT_KEY)))
}

pub(super) fn sync_input_focus(
    ctx: &egui::Context,
    search: &mut GlobalSearchState,
    operations_over_search: bool,
) {
    let interrupted = egui::Id::new(INTERRUPTED_FILTER_KEY);
    if search.focus_request || search.rename_state.is_some() {
        clear_filter_focus(ctx);
    } else if operations_over_search {
        let filter = ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::new(FILTER_INPUT_KEY)));
        if let Some(id) = filter.filter(|id| ctx.memory(|m| m.had_focus_last_frame(*id))) {
            ctx.data_mut(|d| d.insert_temp(interrupted, id));
        }
    } else if let Some(id) = ctx.data(|d| d.get_temp::<egui::Id>(interrupted)) {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    match search.interaction_target {
        GlobalSearchInteractionTarget::RenameInput => {
            if let Some(rename) = &mut search.rename_state {
                if operations_over_search && rename.focus == RenameFocus::Editing {
                    rename.focus = RenameFocus::Resume;
                }
            }
            return;
        }
        GlobalSearchInteractionTarget::Results => return,
        GlobalSearchInteractionTarget::SearchInput => {}
    }
    let Some(id) = search_input(ctx) else {
        return;
    };
    if operations_over_search {
        // Cancel may have already claimed focus in this frame.
        search.focus_request |= ctx.memory(|m| m.had_focus_last_frame(id));
    } else if search.focus_request {
        // TextEdit consumes events during rendering, before returning its response.
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// Enter and the preview key act on results unless another control has
/// keyboard focus: that control handles the key itself.
pub(super) fn result_keys_allowed(ctx: &egui::Context) -> bool {
    match ctx.memory(|memory| memory.focused()) {
        None => true,
        Some(focused) => search_input(ctx) == Some(focused),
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

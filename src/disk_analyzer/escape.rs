//! What Escape closes in the analyzer window: the innermost open thing
//! first, and the window itself only when nothing else is open (plan
//! section 5).

use crate::app::disk_analysis_state::DiskAnalysisState;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeAction {
    CancelDeletion,
    CloseContextMenu,
    /// A drop-down list is open; egui closes it on Escape by itself.
    LeaveToPopup,
    CloseComparison,
    ClearSearch,
    CloseWindow,
}

fn escape_action(state: &DiskAnalysisState, popup_open: bool) -> EscapeAction {
    if state.duplicates.deletion.is_open() {
        EscapeAction::CancelDeletion
    } else if state.context_menu.is_some() {
        EscapeAction::CloseContextMenu
    } else if popup_open {
        EscapeAction::LeaveToPopup
    } else if state.duplicates.review.active_group.is_some() {
        EscapeAction::CloseComparison
    } else if state.search_open || !state.search_text.is_empty() {
        EscapeAction::ClearSearch
    } else {
        EscapeAction::CloseWindow
    }
}

/// Handles an Escape press of this frame, if any. Call before rendering:
/// popups are read as they were left by the previous frame.
pub(super) fn handle(state: &mut DiskAnalysisState, ctx: &egui::Context) {
    if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return;
    }
    match escape_action(state, egui::Popup::is_any_open(ctx)) {
        EscapeAction::CancelDeletion => state.duplicates.deletion.cancel(),
        EscapeAction::CloseContextMenu => {
            state.context_menu = None;
            egui::Popup::close_all(ctx);
        }
        EscapeAction::LeaveToPopup => {}
        EscapeAction::CloseComparison => state.duplicates.review.close(),
        EscapeAction::ClearSearch => {
            state.search_text.clear();
            state.mark_search_changed();
            state.search_results = std::sync::Arc::new(Vec::new());
            state.search_selected = 0;
            state.search_open = false;
        }
        EscapeAction::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_innermost_open_thing_before_the_window() {
        let mut state = DiskAnalysisState::new();
        assert_eq!(escape_action(&state, false), EscapeAction::CloseWindow);

        state.search_text = "report".to_string();
        assert_eq!(escape_action(&state, false), EscapeAction::ClearSearch);

        state.duplicates.review.active_group = Some(0);
        assert_eq!(escape_action(&state, false), EscapeAction::CloseComparison);

        // An open drop-down list wins over the comparison and the search.
        assert_eq!(escape_action(&state, true), EscapeAction::LeaveToPopup);

        state.context_menu = Some(3);
        assert_eq!(escape_action(&state, true), EscapeAction::CloseContextMenu);
    }
}

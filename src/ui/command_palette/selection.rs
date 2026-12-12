use crate::app::command_palette::CommandPaletteState;
use eframe::egui;

pub(super) fn pointer_moved(state: &mut CommandPaletteState, ctx: &egui::Context) -> bool {
    let position = ctx.input(|input| input.pointer.hover_pos());
    let moved = position.is_some() && position != state.pointer_position;
    state.pointer_position = position;
    moved
}

pub(super) fn select_row(state: &mut CommandPaletteState, index: usize, ctx: &egui::Context) {
    if state.selected != index {
        state.selected = index;
        state.reveal_selected = false;
        // Earlier rows may already have painted the previous selection.
        ctx.request_discard("command palette selection changed");
    }
}

pub(super) fn activated(response: &egui::Response) -> bool {
    // egui resolves pointer clicks from the previous frame's hit targets.
    response.clicked()
        && (!response.clicked_by(egui::PointerButton::Primary)
            || response
                .interact_pointer_pos()
                .is_some_and(|pos| response.interact_rect.contains(pos)))
}

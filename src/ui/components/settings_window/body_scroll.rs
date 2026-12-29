use eframe::egui;

#[derive(Clone, Copy, Default)]
struct ScrollFocus {
    last: (Option<egui::Id>, egui::Vec2),
    stop_wheel: bool,
}

// Controls may already have consumed their navigation keys. Use the original
// event order so a wheel gesture following the key still scrolls manually.
fn wheel_takes_priority(input: &egui::InputState, revealing: bool) -> bool {
    for event in input.raw.events.iter().rev() {
        match event {
            egui::Event::MouseWheel { .. } => return true,
            egui::Event::Key { pressed: true, .. } | egui::Event::AccessKitActionRequest(_)
                if revealing =>
            {
                return false;
            }
            _ => {}
        }
    }
    false
}

/// Arrow keys change focus at the end of the egui pass, so `gained_focus`
/// alone misses them. Track the last rendered focus and the outer viewport
/// per section, leaving subsequent manual scrolling alone.
pub(super) fn clipped_focus_target(ui: &egui::Ui, body_size: egui::Vec2) -> Option<egui::Rect> {
    let focused = ui.memory(|memory| memory.focused());
    let key = ui.unique_id().with("settings_scroll_focus");
    let previous = ui
        .data(|data| data.get_temp::<ScrollFocus>(key))
        .unwrap_or_default();
    let last = (focused, body_size);
    let target = focused
        .and_then(|id| ui.ctx().read_response(id))
        .filter(|control| {
            control.layer_id == ui.layer_id()
                && ui.min_rect().contains(control.rect.center())
                && !control.interact_rect.contains_rect(control.rect)
                && (previous.last != last || control.clicked())
        })
        .map(|control| control.rect.expand(8.0));

    // Both panes share the outer scroll area. The pointer can be in either
    // pane when ScrollArea applies wheel motion after scroll_to_rect.
    let stop_wheel = (target.is_some() || previous.stop_wheel)
        && ui.input(|input| input.is_scrolling() && !wheel_takes_priority(input, target.is_some()));
    if stop_wheel
        && ui
            .ctx()
            .rect_contains_pointer(ui.layer_id(), egui::Rect::EVERYTHING)
    {
        ui.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
        super::background::request_scroll_cancel(ui.ctx());
    }
    if previous.last != last || previous.stop_wheel != stop_wheel {
        ui.data_mut(|data| data.insert_temp(key, ScrollFocus { last, stop_wheel }));
    }
    target
}

/// Keep the settings layout usable without imposing its size on the window.
pub(super) fn show<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    egui::ScrollArea::both()
        .id_salt("settings_window_body")
        .wheel_scroll_multiplier(super::WHEEL_SCROLL_MULTIPLIER)
        .animated(false)
        .auto_shrink([false, false])
        .min_scrolled_width(0.0)
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            ui.set_min_size(egui::vec2(700.0, 420.0));
            add_contents(ui)
        })
}

#[cfg(test)]
mod tests;

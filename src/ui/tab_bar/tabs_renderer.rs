use super::{
    context_menu, detach, drag_dwell, reorder, tab_content, MainTabs, Presentation, TabBackgrounds,
    TabBarAction,
};
use crate::ui::tab_drag_preview::TabDragPreview;
use eframe::egui;

fn menu(
    tabs: &MainTabs<'_>,
    index: usize,
    response: &egui::Response,
    mode: Presentation,
) -> Option<TabBarAction> {
    let manager = tabs.manager;
    let tab = &manager.tabs[index];
    let path = if index == manager.active_tab {
        tabs.live_path
    } else {
        &tab.path
    };
    let options = context_menu::TabContextMenuOptions {
        pinned: tab.pinned,
        can_duplicate: manager.can_add_tab(),
        can_close_left: manager.tabs[..index].iter().any(|t| !t.pinned),
        can_close_right: manager.tabs[index + 1..].iter().any(|t| !t.pinned),
        quick_access_action: crate::tabs::quick_access::tab_quick_access_action(
            path,
            tabs.pinned_folders,
        ),
        tree_actions_available: tabs.tree.tree_actions_available(path),
        can_reopen: Some(manager.can_reopen_closed_tab()),
        can_save_group: true,
        auto_expand_tree: tabs.auto_expand_tree,
    };
    let mut extra = None;
    let command = context_menu::show(response, options, mode != Presentation::Horizontal, |ui| {
        if mode == Presentation::Compact
            && tabs.playing_tab == Some(tab.id)
            && ui.button(tab_content::mute_label(tabs.muted)).clicked()
        {
            extra = Some(TabBarAction::ToggleMute(index));
            ui.close();
        }
    });
    command
        .map(|cmd| TabBarAction::Context(index, cmd))
        .or(extra)
}

pub(super) fn render_tabs(
    ui: &mut egui::Ui,
    tabs: &mut MainTabs<'_>,
    mode: Presentation,
    size: egui::Vec2,
    reveal_active: bool,
    backgrounds: &TabBackgrounds,
) -> TabBarAction {
    let mut action = TabBarAction::None;
    let drag_id = egui::Id::new("tab_reorder_drag");
    let vertical = mode != Presentation::Horizontal;
    if tabs.dragging_items {
        ui.ctx().data_mut(|d| d.remove::<usize>(drag_id));
    }
    let drag_src = ui.ctx().data(|d| d.get_temp::<usize>(drag_id));
    let outside_release = detach::released_outside(ui.ctx());
    let (pointer, origin, released, cancel) = ui.input(|input| {
        let released = input.pointer.primary_released();
        (
            input
                .pointer
                .hover_pos()
                .or_else(|| input.pointer.interact_pos()),
            input.pointer.press_origin(),
            released,
            input.key_pressed(egui::Key::Escape)
                || !input.viewport().focused.unwrap_or(true)
                || (!input.pointer.primary_down() && !released && !outside_release),
        )
    });
    let manager = tabs.manager;
    let mut rects = Vec::with_capacity(manager.tabs.len());
    let mut owns_drag = false;
    let mut preview = TabDragPreview::default();

    for (index, tab) in manager.tabs.iter().enumerate() {
        let active = index == manager.active_tab;
        let (_, rect) = ui.allocate_space(size);
        let id = egui::Id::new(("main_tab", tab.id));
        let response = ui.interact(rect, id, egui::Sense::click_and_drag());
        rects.push(rect);
        if (active && reveal_active && drag_src.is_none()) || response.gained_focus() {
            ui.scroll_to_rect(rect, None);
        }
        if drag_src == Some(index) {
            owns_drag = response.dragged_by(egui::PointerButton::Primary)
                || response.drag_stopped_by(egui::PointerButton::Primary);
        }
        let over = ui.rect_contains_pointer(rect);
        let dwell = drag_dwell::should_activate_tab_on_drag_hover(
            ui,
            id.with("dwell"),
            tabs.dragging_items,
            active,
            over,
        );
        if response.clicked() || dwell {
            action = TabBarAction::SwitchTab(index);
        }
        if response.middle_clicked() && !tab.pinned {
            action = TabBarAction::CloseTab(index);
        }
        if tabs.dragging_items && released && over {
            let folder = if active { tabs.live_path } else { &tab.path };
            if !crate::domain::special_paths::is_virtual_path(folder) {
                action = TabBarAction::DropItemsTo(folder.to_owned());
            }
        }

        // Preserve indices and keyboard targets for clipped rows without resolving their icons.
        let start = TabDragPreview::begin(ui);
        if ui.is_rect_visible(rect) || drag_src == Some(index) || response.context_menu_opened() {
            let controls = tab_content::paint(
                ui,
                tabs,
                index,
                mode,
                &response,
                backgrounds,
                drag_src.is_some(),
            );
            if !tabs.dragging_items {
                if response.drag_started_by(egui::PointerButton::Primary)
                    && !origin.is_some_and(|pos| controls.owns_press(pos))
                {
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(drag_id, index);
                        if let Some(origin) = origin {
                            data.insert_temp(drag_id.with("grab"), origin.y - rect.top());
                        }
                    });
                    if !active {
                        action = TabBarAction::SwitchTab(index);
                    }
                }
                if let Some(button) = controls.action(index, tab.pinned) {
                    action = button;
                }
                let mut target = response;
                if let Some(close) = controls.close {
                    if close.middle_clicked() && !tab.pinned {
                        action = TabBarAction::CloseTab(index);
                    }
                    target = target.union(close);
                }
                if let Some(command) = menu(tabs, index, &target, mode) {
                    action = command;
                }
            }
        }
        preview.record(ui, rect, start);
    }

    if let (Some(first), Some(last)) = (rects.first(), rects.last()) {
        let source = drag_src.filter(|_| !cancel && owns_drag && !outside_release);
        let strip = first.union(*last).intersect(ui.clip_rect());
        if vertical {
            let grab = ui.ctx().data(|data| data.get_temp(drag_id.with("grab")));
            preview.paint_vertical(ui, drag_id.with("preview"), source, strip, grab);
            if let Some(pos) = pointer.filter(|pos| source.is_some() && strip.contains(*pos)) {
                let delta = (strip.top() + 18.0 - pos.y).max(0.0)
                    - (pos.y - strip.bottom() + 18.0).max(0.0);
                if delta != 0.0 {
                    ui.scroll_with_delta(egui::vec2(0.0, delta));
                }
            }
        } else {
            preview.paint(ui, drag_id.with("preview"), source, strip);
        }
    }
    let drop = reorder::finish_drag(
        ui,
        drag_src,
        &rects,
        cancel || !owns_drag,
        pointer,
        released,
        vertical,
    );
    if !matches!(drop, TabBarAction::None) {
        action = drop;
    }
    action
}

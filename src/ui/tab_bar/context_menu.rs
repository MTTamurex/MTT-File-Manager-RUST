use crate::tabs::actions::TabAction;
use eframe::egui;
use rust_i18n::t;

pub(crate) struct TabContextMenuOptions {
    pub pinned: bool,
    pub can_duplicate: bool,
    pub can_close_left: bool,
    pub can_close_right: bool,
    pub quick_access_action: Option<TabAction>,
    pub tree_actions_available: bool,
    /// Pane strips do not share workspace closed-tab history and use `None`.
    pub can_reopen: Option<bool>,
    pub can_save_group: bool,
    pub auto_expand_tree: bool,
}

/// Commands do not select the clicked tab.
pub(crate) fn tab_context_menu(
    response: &egui::Response,
    options: TabContextMenuOptions,
) -> Option<TabAction> {
    show(response, options, false, |_| {})
}

pub(super) fn show(
    response: &egui::Response,
    options: TabContextMenuOptions,
    vertical: bool,
    extra: impl FnOnce(&mut egui::Ui),
) -> Option<TabAction> {
    let TabContextMenuOptions {
        pinned,
        can_duplicate,
        can_close_left,
        can_close_right,
        quick_access_action,
        tree_actions_available,
        can_reopen,
        can_save_group,
        mut auto_expand_tree,
    } = options;
    let mut action = None;
    response.context_menu(|ui| {
        for (command, enabled, label) in [
            (TabAction::Close, !pinned, t!("tabs.close")),
            (TabAction::Duplicate, can_duplicate, t!("tabs.duplicate")),
            (TabAction::Customize, true, t!("tabs.customize")),
            (
                TabAction::CloseLeft,
                can_close_left,
                if vertical {
                    t!("tabs.close_above")
                } else {
                    t!("tabs.close_left")
                },
            ),
            (
                TabAction::CloseRight,
                can_close_right,
                if vertical {
                    t!("tabs.close_below")
                } else {
                    t!("tabs.close_right")
                },
            ),
            (
                TabAction::TogglePin,
                true,
                if pinned {
                    t!("tabs.unpin")
                } else {
                    t!("tabs.pin")
                },
            ),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                action = Some(command);
                ui.close();
            }
        }
        if let Some(enabled) = can_reopen {
            if ui
                .add_enabled(enabled, egui::Button::new(t!("tabs.reopen_closed")))
                .clicked()
            {
                action = Some(TabAction::ReopenClosed);
                ui.close();
            }
        }
        if tree_actions_available && !auto_expand_tree {
            ui.separator();
            for (command, label) in [
                (TabAction::ExpandFolderTree, t!("tabs.expand_folder_tree")),
                (
                    TabAction::CollapseFolderTree,
                    t!("tabs.collapse_folder_tree"),
                ),
            ] {
                if ui.button(label).clicked() {
                    action = Some(command);
                    ui.close();
                }
            }
        }
        if ui
            .checkbox(&mut auto_expand_tree, t!("tabs.auto_expand_folder_tree"))
            .changed()
        {
            action = Some(TabAction::ToggleAutoExpandFolderTree);
            ui.close();
        }
        if let Some(command @ (TabAction::PinQuickAccess | TabAction::UnpinQuickAccess)) =
            quick_access_action
        {
            ui.separator();
            let label = if command == TabAction::UnpinQuickAccess {
                t!("context_menu.unpin_quick_access")
            } else {
                t!("context_menu.pin_quick_access")
            };
            if ui.button(label).clicked() {
                action = Some(command);
                ui.close();
            }
        }
        if can_save_group {
            ui.separator();
            if ui.button(t!("tabs.save_group")).clicked() {
                action = Some(TabAction::SaveTabsAsGroup);
                ui.close();
            }
        }
        extra(ui);
    });
    action
}

pub(crate) fn close_control(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    pinned: bool,
    hover_bg: egui::Color32,
    text: egui::Color32,
    inactive: egui::Color32,
) -> egui::Response {
    let response = ui.interact(rect, id, egui::Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if pinned {
        let pin_color = if response.hovered() {
            egui::Color32::from_rgb(220, 60, 60)
        } else {
            egui::Color32::from_gray(140)
        };
        if !crate::ui::icon_pack::paint_glyph(
            ui.painter(),
            crate::ui::icon_pack::IconId::Pin,
            rect.center(),
            13.0,
            pin_color,
        ) {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "📌",
                egui::FontId::proportional(13.0),
                pin_color,
            );
        }
        response.clone().on_hover_text(t!("tabs.unpin"));
    } else {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(4), hover_bg);
        }
        let stroke = egui::Stroke::new(1.5, if response.hovered() { text } else { inactive });
        let center = rect.center();
        let radius = rect.width() * 0.25;
        for direction in [-1.0, 1.0] {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-radius, direction * radius),
                    center + egui::vec2(radius, -direction * radius),
                ],
                stroke,
            );
        }
    }
    response
}

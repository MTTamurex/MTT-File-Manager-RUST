//! The standard ComboBox hard-codes an animated ScrollArea. Own the popup so
//! font/size changes and keyboard jumps can reposition its contents immediately.

use eframe::egui;

fn popup_id(button_id: egui::Id) -> egui::Id {
    button_id.with("installed_font_menu")
}

pub(super) fn is_open(ctx: &egui::Context, button_id: egui::Id) -> bool {
    egui::Popup::is_id_open(ctx, popup_id(button_id))
}

pub(super) fn show<R>(
    ui: &mut egui::Ui,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let id = ui.make_persistent_id("ui_font_family_selector");
    let response = crate::ui::components::settings_ui::combo_button(
        ui,
        id,
        label,
        is_open(ui.ctx(), id),
        ui.spacing().combo_width,
    );
    let inner = egui::Popup::menu(&response)
        .id(popup_id(id))
        .width(response.rect.width())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("installed_font_scroll")
                .max_height(260.0)
                .animated(false)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    contents(ui)
                })
                .inner
        })
        .map(|output| output.inner);
    egui::InnerResponse { inner, response }
}

//! Drive card shown when the pointer rests on a sidebar drive, with the same
//! content and delay as the drive tooltips of This PC.

use super::SidebarContext;
use eframe::egui;

pub(crate) fn show(
    ui: &egui::Ui,
    response: &egui::Response,
    ctx: &mut SidebarContext,
    disk_path: &str,
    disk_label: &str,
) {
    let hover_timer_id = response
        .id
        .with("sidebar_drive_hover_start")
        .with(disk_path);
    if !response.hovered() || ctx.is_item_dragging || ctx.is_renaming {
        ui.ctx().data_mut(|d| d.remove::<f64>(hover_timer_id));
        return;
    }
    if crate::ui::context_menu::should_suppress_tooltips(ui.ctx()) {
        ui.ctx().data_mut(|d| d.remove::<f64>(hover_timer_id));
        return;
    }
    let current_time = ui.input(|i| i.time);
    let hover_start_time = ui
        .ctx()
        .data_mut(|d| *d.get_temp_mut_or_insert_with(hover_timer_id, || current_time));
    let hover_duration = (current_time - hover_start_time) as f32;

    if hover_duration < crate::ui::views::common::TOOLTIP_DELAY_SECS {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                crate::ui::views::common::TOOLTIP_DELAY_SECS - hover_duration + 0.01,
            ));
        return;
    }
    let icon = ctx.icon_loader.get_or_load_drive_icon(
        ui.ctx(),
        crate::domain::icon_area::IconArea::ListPlaces,
        disk_path,
    );
    if let Some(drive) = ctx.drive_info_cache.get(disk_path) {
        let card = crate::ui::views::file_tooltip::drive_card(
            std::borrow::Cow::Borrowed(disk_label),
            drive,
            icon.as_ref(),
        );
        crate::ui::views::file_tooltip::show(ui, response.id, &card);
    }
}

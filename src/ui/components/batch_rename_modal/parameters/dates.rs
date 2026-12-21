//! Fields of the date standardisation method.

use super::{choices, description, label};
use crate::app::batch_rename::{BatchRenameState, DayMonthOrder};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, state: &mut BatchRenameState) -> bool {
    description(ui, &t!("batch_rename.dates_hint"));
    label(ui, &t!("batch_rename.date_order"));
    choices(
        ui,
        "batch_date_order",
        &mut state.date_order,
        [DayMonthOrder::DayFirst, DayMonthOrder::MonthFirst],
        DayMonthOrder::display_name,
    )
}

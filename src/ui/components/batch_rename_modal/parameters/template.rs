//! Fields of the base name and sequence number method.

use super::{choices, label, numbering, section_rule, text_field};
use crate::app::batch_rename::{BatchRenameState, NumberPosition, NumberSeparator};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, state: &mut BatchRenameState, width: f32) -> bool {
    let mut changed = text_field(
        ui,
        "batch_base_name",
        &t!("batch_rename.base_name"),
        &mut state.name_template,
        &t!("batch_rename.base_name_hint"),
        width,
    );

    label(ui, &t!("batch_rename.position"));
    changed |= choices(
        ui,
        "batch_position",
        &mut state.position,
        [NumberPosition::Suffix, NumberPosition::Prefix],
        NumberPosition::display_name,
    );

    label(ui, &t!("batch_rename.separator"));
    changed |= choices(
        ui,
        "batch_separator",
        &mut state.separator,
        [
            NumberSeparator::Parentheses,
            NumberSeparator::Underscore,
            NumberSeparator::Dash,
            NumberSeparator::Space,
            NumberSeparator::None,
        ],
        NumberSeparator::display_name,
    );

    section_rule(ui);
    changed | numbering(ui, state)
}

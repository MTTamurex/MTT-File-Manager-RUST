//! Fields of the find and replace method.

use super::{description, text_field};
use crate::app::batch_rename::BatchRenameState;
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, state: &mut BatchRenameState, width: f32) -> bool {
    let options = &mut state.replace;
    let find_hint = if options.use_regex {
        t!("batch_rename.find_regex_hint")
    } else {
        t!("batch_rename.find_hint")
    };
    let mut changed = text_field(
        ui,
        "batch_find",
        &t!("batch_rename.find"),
        &mut options.find,
        &find_hint,
        width,
    );
    changed |= text_field(
        ui,
        "batch_replace_with",
        &t!("batch_rename.replace_with"),
        &mut options.replacement,
        &t!("batch_rename.replace_with_hint"),
        width,
    );

    ui.add_space(8.0);
    changed |= ui
        .checkbox(&mut options.use_regex, t!("batch_rename.use_regex"))
        .on_hover_text(t!("batch_rename.use_regex_tooltip"))
        .changed();
    changed |= ui
        .checkbox(&mut options.match_case, t!("batch_rename.match_case"))
        .changed();
    changed |= ui
        .checkbox(
            &mut options.include_extension,
            t!("batch_rename.include_extension"),
        )
        .changed();

    options.refresh();
    if let Some(error) = options.error() {
        ui.add_space(6.0);
        ui.label(
            RichText::new(t!("batch_rename.regex_invalid"))
                .color(theme::settings_colors(ui.ctx()).error),
        )
        .on_hover_text(error);
    } else if options.find.is_empty() {
        description(ui, &t!("batch_rename.find_empty"));
    }
    changed
}

mod dates;
mod replace;
mod template;
#[cfg(test)]
mod tests;

use super::layout;
use crate::app::batch_rename::{BatchRenameState, RenameMethod};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;
use std::path::Path;

pub(super) fn render(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    opening: bool,
    normalize: impl FnOnce(&Path, String) -> String,
) -> bool {
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("batch_rename_parameters")
        .min_scrolled_height(0.0)
        .auto_shrink([false; 2]);
    if opening {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(layout::PADDING as i8, 0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    use_control_style(ui);
                    let width = ui.available_width();
                    let mut changed = false;
                    heading(ui, &t!("batch_rename.naming_pattern"));
                    label(ui, &t!("batch_rename.method"));
                    changed |= choices(
                        ui,
                        "batch_method",
                        &mut state.method,
                        RenameMethod::ALL,
                        RenameMethod::display_name,
                    );
                    changed |= match state.method {
                        RenameMethod::Template => template::render(ui, state, width),
                        RenameMethod::Replace => replace::render(ui, state, width),
                        RenameMethod::Renumber => renumber(ui, state),
                        RenameMethod::Dates => dates::render(ui, state),
                    };

                    if let Some(source) = state.sources.first() {
                        ui.add_space(6.0);
                        let example = match state.name_generator().next(source) {
                            Some(generated) => normalize(source, generated.name),
                            None => source
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        };
                        let colors = theme::settings_colors(ui.ctx());
                        egui::Frame::new()
                            .fill(colors.content)
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .corner_radius(layout::CONTROL_RADIUS)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.label(
                                    RichText::new(t!("batch_rename.example")).color(colors.text),
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(example).color(colors.accent))
                                        .truncate(),
                                );
                            });
                    }
                    changed
                })
                .inner
        })
        .inner
}

/// Replaces the first number in each name, using the shared numbering fields.
fn renumber(ui: &mut egui::Ui, state: &mut BatchRenameState) -> bool {
    description(ui, &t!("batch_rename.renumber_hint"));
    section_rule(ui);
    numbering(ui, state)
}

/// Start, step and padding of a sequence.
fn numbering(ui: &mut egui::Ui, state: &mut BatchRenameState) -> bool {
    heading(ui, &t!("batch_rename.numbering"));
    let mut changed = number(
        ui,
        &t!("batch_rename.start"),
        egui::DragValue::new(&mut state.start).range(0..=99999),
    );
    changed |= number(
        ui,
        &t!("batch_rename.step"),
        egui::DragValue::new(&mut state.step).range(1..=9999),
    );
    changed |= number(
        ui,
        &t!("batch_rename.padding"),
        egui::DragValue::new(&mut state.padding)
            .range(0..=6)
            .suffix(t!("batch_rename.padding_suffix")),
    );
    changed
}

/// A horizontal rule between groups of fields.
fn section_rule(ui: &mut egui::Ui) {
    ui.add_space(10.0);
    let rule = ui.available_rect_before_wrap().x_range();
    let y = ui.cursor().top();
    ui.painter().hline(
        rule,
        y,
        egui::Stroke::new(1.0, theme::settings_colors(ui.ctx()).card_border),
    );
    ui.add_space(10.0);
}

/// A labelled single-line field across the panel.
fn text_field(
    ui: &mut egui::Ui,
    id: &'static str,
    title: &str,
    value: &mut String,
    hint: &str,
    width: f32,
) -> bool {
    let label = label(ui, title);
    ui.add(
        egui::TextEdit::singleline(value)
            .id_salt(id)
            .hint_text(hint)
            .margin(egui::vec2(10.0, 8.0))
            .desired_width(width),
    )
    .labelled_by(label.id)
    .changed()
}

/// Secondary text explaining what a method does.
fn description(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).color(theme::settings_colors(ui.ctx()).secondary));
}

/// Rounded, outlined controls on the panel's own fill, as in a form.
fn use_control_style(ui: &mut egui::Ui) {
    let colors = theme::settings_colors(ui.ctx());
    let radius = egui::CornerRadius::same(layout::CONTROL_RADIUS);
    ui.spacing_mut().interact_size.y = 34.0;
    ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
    let visuals = ui.visuals_mut();
    visuals.text_edit_bg_color = Some(colors.content);
    let widgets = &mut visuals.widgets;
    for (widget, stroke) in [
        (&mut widgets.inactive, colors.card_border),
        (&mut widgets.hovered, colors.secondary),
        (&mut widgets.active, colors.accent),
        (&mut widgets.open, colors.accent),
    ] {
        widget.corner_radius = radius;
        widget.bg_fill = colors.content;
        widget.weak_bg_fill = colors.content;
        widget.bg_stroke = egui::Stroke::new(1.0, stroke);
        widget.expansion = 0.0;
    }
}

fn heading(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title.trim_end_matches(':'))
            .size(16.0)
            .strong()
            .color(theme::settings_colors(ui.ctx()).text),
    );
    ui.add_space(4.0);
}

fn label(ui: &mut egui::Ui, title: &str) -> egui::Response {
    ui.add_space(8.0);
    ui.label(RichText::new(title.trim_end_matches(':')).color(theme::text_color(ui.ctx())))
}

fn number(ui: &mut egui::Ui, title: &str, control: egui::DragValue<'_>) -> bool {
    let height = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let field_width = (ui.available_width() * 0.3).clamp(64.0, 120.0);
            let field = ui.add_sized([field_width, height], control);
            let label = ui
                .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(title.trim_end_matches(':'))
                                .color(theme::text_color(ui.ctx())),
                        )
                        .truncate(),
                    )
                })
                .inner;
            field.labelled_by(label.id).changed()
        },
    )
    .inner
}

fn choices<T: PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: impl IntoIterator<Item = T>,
    display: impl Fn(&T) -> String,
) -> bool {
    let selected = display(value);
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(&selected)
        .icon(chevron)
        .width(ui.available_width())
        .truncate()
        .popup_style(theme::stable_menu_rows.into())
        .show_ui(ui, |ui| {
            for option in options {
                let name = display(&option);
                changed |= ui.selectable_value(value, option, name).changed();
            }
        })
        .response
        .on_hover_text(selected);
    changed
}

fn chevron(ui: &egui::Ui, rect: egui::Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let center = rect.center();
    let half = rect.width().min(rect.height()) * 0.3;
    ui.painter().line(
        vec![
            egui::pos2(center.x - half, center.y - half * 0.5),
            egui::pos2(center.x, center.y + half * 0.5),
            egui::pos2(center.x + half, center.y - half * 0.5),
        ],
        egui::Stroke::new(1.5, visuals.fg_stroke.color),
    );
}

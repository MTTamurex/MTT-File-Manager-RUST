//! Filter row of the toolbar: category chips, extensions, size range and
//! size basis, plus a readable summary of the filter in effect.

use crate::app::disk_analysis_model::FileCategory;
use crate::app::disk_analysis_query::DiskAnalysisFilter;
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::ui::components::settings_ui;
use crate::ui::disk_analysis::category_label;
use crate::ui::disk_analysis::style::{self, ActionButton};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render_filter_row(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let colors = style::colors(ui.ctx());
    egui::Frame::NONE
        .fill(colors.card)
        .stroke(egui::Stroke::new(1.0, colors.card_border))
        .corner_radius(style::CONTROL_RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            settings_ui::use_text_field_colors(ui);
            filter_controls(state, ui);
        });
}

fn filter_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(style::CAPTION_SIZE + 0.5)
            .color(style::colors(ui.ctx()).secondary),
    );
}

/// Toggle chip of the filter row, optionally led by a category colour dot.
fn chip(ui: &mut egui::Ui, label: &str, selected: bool, dot: Option<egui::Color32>) -> bool {
    const HEIGHT: f32 = 26.0;
    const PAD: f32 = 10.0;
    const DOT: f32 = 8.0;
    let colors = style::colors(ui.ctx());
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(style::CAPTION_SIZE + 0.5),
        colors.text,
    );
    let dot_w = dot.map_or(0.0, |_| DOT + 6.0);
    let size = egui::vec2(PAD * 2.0 + dot_w + galley.size().x, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, selected, label)
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = HEIGHT / 2.0;
        if selected {
            painter.rect(
                rect,
                radius,
                settings_ui::accent_tint(ui.ctx()),
                egui::Stroke::new(1.0, colors.accent),
                egui::StrokeKind::Inside,
            );
        } else {
            let fill = if response.hovered() {
                colors.control_hover
            } else {
                colors.control
            };
            painter.rect(
                rect,
                radius,
                fill,
                egui::Stroke::new(1.0, colors.card_border),
                egui::StrokeKind::Inside,
            );
        }
        let mut x = rect.left() + PAD;
        if let Some(dot) = dot {
            painter.circle_filled(egui::pos2(x + DOT / 2.0, rect.center().y), DOT / 2.0, dot);
            x += dot_w;
        }
        let pos = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
        painter.galley(pos, galley, colors.text);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, radius);
        }
    }
    response.clicked()
}

fn filter_controls(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let dark = ui.visuals().dark_mode;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        filter_label(ui, &t!("disk_analysis.filter_category"));
        let all_mask = DiskAnalysisFilter::all_categories_mask();
        if chip(
            ui,
            &t!("disk_analysis.category_all"),
            state.filter_categories_mask == all_mask,
            None,
        ) {
            state.filter_categories_mask = all_mask;
            state.mark_filter_changed();
        }
        for category in FileCategory::ALL {
            let bit = 1u8 << category.index();
            let selected = state.filter_categories_mask & bit != 0;
            if chip(
                ui,
                &category_label(category),
                selected,
                Some(crate::ui::disk_analysis::category_color(category, dark)),
            ) {
                state.filter_categories_mask ^= bit;
                state.mark_filter_changed();
            }
        }
    });
    ui.add_space(8.0);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        filter_label(ui, &t!("disk_analysis.filter_extension"));
        let ext_response = settings_ui::text_field(
            ui,
            120.0,
            egui::TextEdit::singleline(&mut state.filter_extensions_text).hint_text("pdf, mp4"),
        );
        if ext_response.changed() {
            state.mark_filter_changed();
            state.sync_query_jobs();
        }

        settings_ui::tool_separator(ui);
        filter_label(ui, &t!("disk_analysis.filter_min_size"));
        if size_field(ui, &mut state.filter_min_size_text).changed() {
            state.mark_filter_changed();
            state.sync_query_jobs();
        }
        filter_label(ui, &t!("disk_analysis.filter_max_size"));
        if size_field(ui, &mut state.filter_max_size_text).changed() {
            state.mark_filter_changed();
            state.sync_query_jobs();
        }

        settings_ui::tool_separator(ui);
        use crate::app::disk_analysis_query::FilterSizeBase;
        for (base, label) in [
            (FilterSizeBase::Logical, t!("disk_analysis.logical_size")),
            (
                FilterSizeBase::Allocated,
                t!("disk_analysis.allocated_size"),
            ),
        ] {
            if chip(ui, &label, state.filter_size_base == base, None)
                && state.filter_size_base != base
            {
                state.filter_size_base = base;
                state.mark_filter_changed();
                state.sync_query_jobs();
            }
        }

        settings_ui::tool_separator(ui);
        if ActionButton::new(&t!("disk_analysis.filter_clear"))
            .compact()
            .show(ui)
            .clicked()
        {
            state.filter_extensions_text.clear();
            state.filter_min_size_text.clear();
            state.filter_max_size_text.clear();
            state.filter_categories_mask = DiskAnalysisFilter::all_categories_mask();
            state.filter_size_base = Default::default();
            state.mark_filter_changed();
            state.sync_query_jobs();
        }
    });

    // Human-readable status of the effective filter.
    if state.filter.is_active() {
        let mut parts: Vec<String> = Vec::new();
        if state.filter.categories_mask != DiskAnalysisFilter::all_categories_mask() {
            let categories = FileCategory::ALL
                .into_iter()
                .filter(|category| state.filter.categories_mask & (1 << category.index()) != 0)
                .map(category_label)
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "{}: {}",
                t!("disk_analysis.filter_category"),
                categories
            ));
        }
        if !state.filter.extensions.is_empty() {
            parts.push(format!(
                "{}: {}",
                t!("disk_analysis.filter_extension"),
                state.filter.extensions.join(", ")
            ));
        }
        if let Some(min) = state.filter.min_size {
            parts.push(format!(
                "≥ {}",
                crate::infrastructure::windows::formatting::format_size(min)
            ));
        }
        if let Some(max) = state.filter.max_size {
            parts.push(format!(
                "≤ {}",
                crate::infrastructure::windows::formatting::format_size(max)
            ));
        }
        ui.label(
            egui::RichText::new(parts.join(" · "))
                .small()
                .color(crate::ui::disk_analysis::panel_secondary_text_color(ui)),
        );
    }
}

fn size_field(ui: &mut egui::Ui, text: &mut String) -> egui::Response {
    settings_ui::text_field(
        ui,
        90.0,
        egui::TextEdit::singleline(text).hint_text(t!("disk_analysis.unit_bytes").to_string()),
    )
}

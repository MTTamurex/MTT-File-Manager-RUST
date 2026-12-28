//! Labels for the stored criteria. All data comes from the definition and
//! the in-memory tag names, including when a drive is unavailable.
use super::*;
use crate::app::global_search_state::{
    saved::date_text, GlobalSearchSortMode, GlobalSearchTagFilter,
};
use crate::domain::date_format::date_format;

pub(super) fn criteria(saved: &SavedSearch, tags: &Tags) -> Vec<String> {
    parts(saved, tags, &saved.query)
}

// Truncating the galley alone still makes egui copy and hash the whole
// Everything query every frame. Keep the full text for the tooltip.
fn preview(text: &str) -> &str {
    const LIMIT: usize = 160;
    if text.len() > LIMIT {
        if let Some((end, _)) = text.char_indices().nth(LIMIT) {
            return &text[..end];
        }
    }
    text
}

pub(super) fn description(saved: &SavedSearch, tags: &Tags) -> String {
    parts(saved, tags, preview(&saved.query)).join(" · ")
}

fn parts(saved: &SavedSearch, tags: &Tags, query: &str) -> Vec<String> {
    let f = &saved.filters;
    let mut parts = vec![
        engine_picker::engine_name(saved.engine).to_owned(),
        filters::category_label(f.category),
        query.to_owned(),
    ];
    if saved.regex {
        parts.push(t!("search.saved_regex").into_owned());
    }
    for drive in f.drive_filter.letters() {
        parts.push(t!("search.chip_drive", value = format!("{drive}:")).into_owned());
    }
    match &f.tag_filter {
        GlobalSearchTagFilter::All => {}
        GlobalSearchTagFilter::Any => {
            parts.push(t!("search.filter_tag_any").into_owned());
        }
        GlobalSearchTagFilter::Selected(ids) => {
            for tag in ids.iter().filter_map(|id| tags.get(id)) {
                parts.push(t!("search.chip_tag", value = tag.name.as_str()).into_owned());
            }
        }
    }
    if let Some(mb) = f.min_size_mb {
        parts.push(
            if mb % 1024 == 0 {
                t!("search.saved_min_gb", value = mb / 1024)
            } else {
                t!("search.chip_min_size", value = mb)
            }
            .into_owned(),
        );
    }
    if let Some(mb) = f.max_size_mb {
        parts.push(
            if mb % 1024 == 0 {
                t!("search.saved_max_gb", value = mb / 1024)
            } else {
                t!("search.chip_max_size", value = mb)
            }
            .into_owned(),
        );
    }
    if f.created_after.is_some() {
        parts.push(
            t!(
                "search.chip_after",
                value = date_text(f.created_after, date_format())
            )
            .into_owned(),
        );
    }
    if f.created_before.is_some() {
        parts.push(
            t!(
                "search.chip_before",
                value = date_text(f.created_before, date_format())
            )
            .into_owned(),
        );
    }
    if saved.sort_mode != GlobalSearchSortMode::Relevance {
        let direction = if saved.sort_descending {
            t!("search.sort_descending")
        } else {
            t!("search.sort_ascending")
        };
        parts.push(format!(
            "{} · {direction}",
            results_toolbar::sort_label(saved.sort_mode)
        ));
    }
    parts
}

pub(super) fn chips(ui: &mut egui::Ui, parts: &[String]) {
    let colors = theme::settings_colors(ui.ctx());
    let width = (ui.available_width() - 14.0).max(1.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
        for part in parts {
            let shown = preview(part);
            let galley = egui::WidgetText::from(
                egui::RichText::new(shown)
                    .size(12.0)
                    .color(colors.secondary),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                width,
                egui::TextStyle::Small,
            );
            let size = egui::vec2(galley.size().x + 14.0, (galley.size().y + 8.0).max(23.0));
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_stroke(
                rect,
                5.0,
                (1.0, colors.card_border),
                egui::StrokeKind::Inside,
            );
            if galley.elided || shown.len() < part.len() {
                response.on_hover_ui(|ui| {
                    ui.label(part);
                });
            }
            ui.painter().galley(
                rect.center() - galley.size() / 2.0,
                galley,
                colors.secondary,
            );
        }
    });
}

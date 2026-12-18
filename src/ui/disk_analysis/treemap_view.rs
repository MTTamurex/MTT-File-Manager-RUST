//! Treemap area: container, empty/loading/error states and tile painting.
//! Geometry comes unchanged from [`treemap::LayoutCache`]; this module only
//! decides how the placed rectangles look.

use super::style::{self, ActionButton, BODY_SIZE};
use super::{
    analyzer_text_color, category_color, format_metric_value, mix, treemap, treemap_interaction,
};
use crate::app::disk_analysis_model::DiskAnalysisModel;
use crate::app::disk_analysis_query::{ActiveWeights, SizeMetric};
use crate::app::disk_analysis_state::{DiskAnalysisPhase, DiskAnalysisState};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

const CONTAINER_RADIUS: f32 = 8.0;
/// Inset of the tiles inside the container border (unchanged layout area).
const CONTAINER_INSET: f32 = 4.0;
const DIR_BODY_TINT: f32 = 0.16;
const DIR_HEADER_TINT: f32 = 0.34;
const LEAF_TINT: f32 = 0.62;
const LABEL_PAD: f32 = 6.0;
const NAME_FONT: f32 = 12.0;
const VALUE_FONT: f32 = 11.5;
/// Smallest leaf that gets a name; two lines (name + value) need more height.
const LABEL_MIN_W: f32 = 44.0;
const LABEL_MIN_H: f32 = 20.0;
const LABEL_TWO_LINES_H: f32 = 36.0;
const LOCK_ICON: f32 = 16.0;

pub(super) fn render(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    search_results_rect: Option<egui::Rect>,
) {
    let Some(model) = state.model.clone() else {
        render_center_state(state, ui);
        return;
    };

    let current = *state.drill_stack.last().unwrap_or(&model.root);
    let avail = ui.available_rect_before_wrap();
    if avail.width() < 16.0 || avail.height() < 16.0 {
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(avail.size(), egui::Sense::click());
    let colors = style::colors(ui.ctx());
    let panel = ui.visuals().panel_fill;
    ui.painter().rect(
        rect,
        CONTAINER_RADIUS,
        panel,
        egui::Stroke::new(1.0, colors.card_border),
        egui::StrokeKind::Inside,
    );
    let area = rect.shrink(CONTAINER_INSET);

    if state.filter_is_updating() {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("disk_analysis.filter_updating").to_string());
                });
            });
        });
        state.hovered = None;
        return;
    }

    // Filtered weights apply only while they exist; the metric drives the
    // plain layout otherwise.
    let weights = state.active_weights.clone();
    let weights_ref = weights.as_ref();

    // Explicit empty state instead of an area-less void when the whole
    // subtree weighs zero under the active metric/filter combination.
    let root_value = treemap::tile_value(&model, current, state.metric, weights_ref);
    if root_value == 0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(t!("disk_analysis.empty_weight_state").to_string())
                        .color(colors.secondary),
                );
            });
        });
        state.hovered = None;
        return;
    }

    let placed = state
        .treemap_cache
        .get(&model, current, area, state.metric, weights_ref);

    let tiles = TilePainter {
        painter: ui.painter().with_clip_rect(area),
        model: &model,
        metric: state.metric,
        weights: weights_ref,
        dark: ui.visuals().dark_mode,
        panel,
        text: analyzer_text_color(ui),
        weak: colors.secondary,
    };
    for p in placed.iter() {
        tiles.paint(p);
    }

    treemap_interaction::handle(
        state,
        ui,
        &model,
        &placed,
        (rect, area),
        &resp,
        weights_ref,
        search_results_rect,
    );
}

struct TilePainter<'a> {
    painter: egui::Painter,
    model: &'a DiskAnalysisModel,
    metric: SizeMetric,
    weights: Option<&'a ActiveWeights>,
    dark: bool,
    panel: egui::Color32,
    text: egui::Color32,
    weak: egui::Color32,
}

impl TilePainter<'_> {
    fn paint(&self, p: &treemap::PlacedRect) {
        let node = &self.model.nodes[p.idx as usize];
        let base = category_color(node.category, self.dark);
        // Sharp corners: rounded fills leave 1px holes at tile junctions
        // that expose the panel fill as white specks.
        let fill = if p.is_dir { DIR_BODY_TINT } else { LEAF_TINT };
        self.painter
            .rect_filled(p.rect, 0.0, mix(self.panel, base, fill));
        let mut body = p.rect;
        if p.is_dir && p.header {
            let header = egui::Rect::from_min_size(
                p.rect.min,
                egui::vec2(p.rect.width(), treemap::HEADER_HEIGHT),
            );
            body.min.y = header.max.y;
            self.painter
                .rect_filled(header, 0.0, mix(self.panel, base, DIR_HEADER_TINT));
            draw_header_texts(
                &self.painter,
                header,
                &node.name,
                &format_metric_value(self.metric, self.value(p.idx)),
                self.text,
            );
        } else if !p.is_dir {
            self.leaf_label(p.rect, &node.name, p.idx);
        }
        if node.is_restricted && body.width() >= LOCK_ICON * 2.0 && body.height() >= LOCK_ICON * 2.0
        {
            paint_icon(
                &self.painter,
                SettingsIcon::Lock,
                body.center(),
                LOCK_ICON,
                self.weak,
            );
        }
        // Same-category siblings would otherwise merge into one flat block;
        // the separator stroke keeps every tile visible.
        self.painter.rect_stroke(
            p.rect.shrink(0.5),
            0.0,
            egui::Stroke::new(1.0, self.panel),
            egui::StrokeKind::Inside,
        );
    }

    fn value(&self, idx: u32) -> u64 {
        treemap::tile_value(self.model, idx, self.metric, self.weights)
    }

    /// Name (and value when tall enough) in the top-left corner of a leaf.
    /// Tiles too small for legible text get none; the tooltip covers them.
    fn leaf_label(&self, rect: egui::Rect, name: &str, idx: u32) {
        if rect.width() < LABEL_MIN_W || rect.height() < LABEL_MIN_H {
            return;
        }
        let max_w = rect.width() - LABEL_PAD * 2.0;
        let name = style::elided(
            &self.painter,
            name,
            egui::FontId::proportional(NAME_FONT),
            self.text,
            max_w,
        );
        let mut pos = rect.min + egui::vec2(LABEL_PAD, 3.0);
        let name_h = name.size().y;
        self.painter.galley(pos, name, self.text);
        if rect.height() >= LABEL_TWO_LINES_H {
            pos.y += name_h;
            let value = style::elided(
                &self.painter,
                &format_metric_value(self.metric, self.value(idx)),
                egui::FontId::proportional(VALUE_FONT),
                self.text.gamma_multiply(0.8),
                max_w,
            );
            self.painter
                .galley(pos, value, self.text.gamma_multiply(0.8));
        }
    }
}

/// Paint a treemap frame header without ever overlapping the name and the
/// size: the size wins, the name is truncated to the remaining space, and on
/// very narrow frames no text is drawn at all (tooltips cover that case).
fn draw_header_texts(
    painter: &egui::Painter,
    header: egui::Rect,
    name: &str,
    size_text: &str,
    text_color: egui::Color32,
) {
    const PAD: f32 = 6.0;
    const GAP: f32 = 8.0;
    let font_id = egui::FontId::proportional(NAME_FONT);
    let size_galley = painter.layout_no_wrap(size_text.to_owned(), font_id.clone(), text_color);
    let size_w = size_galley.size().x;
    let avail = header.width() - PAD * 2.0;
    if avail <= 0.0 || size_w + 24.0 > avail {
        return; // too narrow: tooltips are enough
    }

    let name_avail = avail - size_w - GAP;
    if name_avail >= 24.0 {
        let name_galley = style::elided(painter, name, font_id, text_color, name_avail);
        if !name_galley.elided || name_galley.size().x >= 16.0 {
            let pos = egui::pos2(
                header.left() + PAD,
                header.center().y - name_galley.size().y / 2.0,
            );
            painter.galley(pos, name_galley, text_color);
        }
    }
    let pos = egui::pos2(
        header.right() - PAD - size_w,
        header.center().y - size_galley.size().y / 2.0,
    );
    painter.galley(pos, size_galley, text_color);
}

fn render_center_state(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let colors = style::colors(ui.ctx());
    ui.centered_and_justified(|ui| match state.phase {
        DiskAnalysisPhase::Failed => {
            ui.vertical_centered(|ui| {
                style::inline_icon(ui, SettingsIcon::Warning, 22.0, colors.error);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(t!("disk_analysis.failed").to_string())
                        .size(BODY_SIZE + 1.0)
                        .strong(),
                );
                if let Some(error) = state.error.clone() {
                    ui.label(egui::RichText::new(error).color(colors.secondary));
                }
                ui.add_space(10.0);
                if ActionButton::new(&t!("disk_analysis.retry"))
                    .icon(SettingsIcon::Refresh)
                    .show(ui)
                    .clicked()
                {
                    if let Some(letter) = state.drive_letter {
                        state.request(letter);
                    }
                }
            });
        }
        _ => {
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(t!("disk_analysis.loading").to_string())
                        .color(colors.secondary),
                );
            });
        }
    });
}

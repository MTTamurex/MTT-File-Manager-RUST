//! Donut chart of the category shares under the active metric (the same data
//! as the legend under the treemap), with a tooltip per ring segment.

use super::super::style::{self, CAPTION_SIZE};
use super::super::{category_color, category_label, format_metric_value};
use crate::app::disk_analysis_model::FileCategory;
use crate::app::disk_analysis_state::DiskAnalysisState;
use eframe::egui;
use rust_i18n::t;
use std::f32::consts::{FRAC_PI_2, TAU};

const MAX_DIAMETER: f32 = 140.0;
/// Inner radius as a fraction of the outer radius.
const HOLE: f32 = 0.64;
/// Longest arc step of the ring outline, in radians.
const ARC_STEP: f32 = 0.04;
/// Room left between the centre label and the ring.
const LABEL_MARGIN: f32 = 14.0;
/// Segments start at the top and run clockwise.
const START: f32 = -FRAC_PI_2;

pub(super) fn render(state: &DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.as_ref() else {
        return;
    };
    let totals = model.category_totals.slice_for(state.metric);
    let colors = style::colors(ui.ctx());
    let dark = ui.visuals().dark_mode;

    let width = ui.available_width();
    let diameter = (width * 0.75).min(MAX_DIAMETER);
    let response = ui.allocate_response(egui::vec2(width, diameter + 8.0), egui::Sense::hover());
    let center = response.rect.center();
    let outer = diameter / 2.0;
    let inner = outer * HOLE;
    let painter = ui.painter();

    let segments = segments(totals);
    let thickness = outer - inner;
    let mid = (outer + inner) / 2.0;
    if segments.is_empty() {
        painter.circle_stroke(center, mid, egui::Stroke::new(thickness, colors.control));
    }
    for segment in &segments {
        let color = category_color(segment.category, dark);
        if segments.len() == 1 {
            painter.circle_stroke(center, mid, egui::Stroke::new(thickness, color));
            continue;
        }
        painter.add(egui::Shape::line(
            arc_points(center, mid, segment.start, segment.end),
            egui::Stroke::new(thickness, color),
        ));
    }
    // Crisp boundaries between neighbouring segments.
    if segments.len() > 1 {
        let gap = egui::Stroke::new(1.5, ui.visuals().panel_fill);
        for segment in &segments {
            let dir = egui::vec2(segment.start.cos(), segment.start.sin());
            painter.line_segment(
                [center + dir * (inner - 1.0), center + dir * (outer + 1.0)],
                gap,
            );
        }
    }
    // Kept inside the hole: wraps to two centred lines, then elides.
    let mut job = egui::text::LayoutJob::simple(
        t!("disk_analysis.file_types").to_string(),
        egui::FontId::proportional(CAPTION_SIZE),
        colors.secondary,
        (inner * 2.0 - LABEL_MARGIN).max(1.0),
    );
    job.wrap.max_rows = 2;
    job.halign = egui::Align::Center;
    let label = painter.layout_job(job);
    let label_pos = egui::pos2(center.x, center.y - label.size().y / 2.0);
    painter.galley(label_pos, label, colors.secondary);

    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let offset = pointer - center;
    if offset.length() < inner || offset.length() > outer {
        return;
    }
    let Some(segment) = segment_at(&segments, offset.y.atan2(offset.x)) else {
        return;
    };
    let total = totals.iter().sum::<u64>().max(1);
    let percent = (segment.value as f64 / total as f64) * 100.0;
    let screen = ui.ctx().viewport_rect();
    let tooltip_pos = egui::pos2(
        (pointer.x + 14.0)
            .min(screen.max.x - 320.0)
            .max(screen.min.x + 4.0),
        (pointer.y + 12.0).min(screen.max.y - 60.0),
    );
    egui::Area::new(egui::Id::new("disk_analysis_pie_tooltip"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(tooltip_pos)
        .show(ui.ctx(), |ui| {
            crate::ui::theme::effects::popup_frame(ui).show(ui, |ui| {
                ui.set_max_width(480.0);
                ui.label(format!(
                    "{} · {} · {:.1}%",
                    category_label(segment.category),
                    format_metric_value(state.metric, segment.value),
                    percent
                ));
            });
        });
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    category: FileCategory,
    value: u64,
    /// Absolute angles in radians; `end - start` is the share of the ring.
    start: f32,
    end: f32,
}

/// Ring segments of the non-empty categories, in legend order.
fn segments(totals: &[u64; 8]) -> Vec<Segment> {
    let total = totals.iter().sum::<u64>();
    if total == 0 {
        return Vec::new();
    }
    let mut start = START;
    FileCategory::ALL
        .into_iter()
        .filter_map(|category| {
            let value = totals[category.index()];
            if value == 0 {
                return None;
            }
            let end = start + (value as f64 / total as f64) as f32 * TAU;
            let segment = Segment {
                category,
                value,
                start,
                end,
            };
            start = end;
            Some(segment)
        })
        .collect()
}

/// Segment under the screen-space angle `angle` (as returned by `atan2`).
fn segment_at(segments: &[Segment], angle: f32) -> Option<Segment> {
    let along = (angle - START).rem_euclid(TAU) + START;
    segments
        .iter()
        .find(|segment| along >= segment.start && along < segment.end)
        .or_else(|| {
            segments
                .last()
                .filter(|segment| along >= segment.end - 1e-4)
        })
        .copied()
}

fn arc_points(center: egui::Pos2, radius: f32, start: f32, end: f32) -> Vec<egui::Pos2> {
    let steps = (((end - start) / ARC_STEP).ceil() as usize).max(1);
    (0..=steps)
        .map(|i| {
            let angle = start + (end - start) * i as f32 / steps as f32;
            center + radius * egui::vec2(angle.cos(), angle.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn totals(pairs: &[(FileCategory, u64)]) -> [u64; 8] {
        let mut totals = [0; 8];
        for &(category, value) in pairs {
            totals[category.index()] = value;
        }
        totals
    }

    #[test]
    fn segments_cover_the_ring_in_proportion_and_skip_empty_categories() {
        let segments = segments(&totals(&[
            (FileCategory::Video, 1),
            (FileCategory::System, 3),
        ]));
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].category, FileCategory::Video);
        assert!((segments[0].end - segments[0].start - TAU / 4.0).abs() < 1e-5);
        assert!((segments[1].end - START - TAU).abs() < 1e-5);
        assert!(super::segments(&[0; 8]).is_empty());
    }

    #[test]
    fn hit_test_follows_clockwise_order_from_the_top() {
        let segments = segments(&totals(&[
            (FileCategory::Video, 1),
            (FileCategory::System, 3),
        ]));
        // Just right of the top (clockwise) is the first quarter: Video.
        let video = segment_at(&segments, START + 0.1).map(|s| s.category);
        assert_eq!(video, Some(FileCategory::Video));
        // Straight down and to the left are in the remaining three quarters.
        assert_eq!(
            segment_at(&segments, FRAC_PI_2).map(|s| s.category),
            Some(FileCategory::System)
        );
        assert_eq!(
            segment_at(&segments, std::f32::consts::PI).map(|s| s.category),
            Some(FileCategory::System)
        );
        // atan2 returns angles in (-π, π]; just left of the top wraps around.
        assert_eq!(
            segment_at(&segments, START - 0.01).map(|s| s.category),
            Some(FileCategory::System)
        );
    }

    #[test]
    fn arcs_stay_on_their_radius() {
        let center = egui::pos2(100.0, 100.0);
        let points = arc_points(center, 40.0, START, START + 2.0);
        assert!(points.len() > 2);
        for point in points {
            assert!(((point - center).length() - 40.0).abs() < 1e-3);
        }
    }
}

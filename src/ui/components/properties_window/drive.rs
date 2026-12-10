//! General tab of a drive, as the Windows sheet arranges it: label, type, file
//! system, used / free / capacity in bytes and units, and a usage ring.
use super::widgets::{self, bytes_text, grid, row, separator};
use super::window::Intent;
use crate::app::properties::model::{Load, WindowModel};
use crate::infrastructure::windows::formatting::format_size;
use crate::infrastructure::windows::DriveType;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;
use std::f32::consts::{FRAC_PI_2, TAU};

const RING_RADIUS: f32 = 46.0;
const RING_WIDTH: f32 = 20.0;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    let facts = match &model.drive {
        Load::Ready(facts) => facts.clone(),
        Load::Failed(_) => return widgets::error(ui, &t!("file_info.unavailable")),
        Load::Idle | Load::Loading => return widgets::loading(ui),
    };
    super::general::name_row(ui, model, None);
    separator(ui);
    grid(ui, "properties_drive", |ui| {
        row(ui, &t!("properties.type"), &facts.kind.label());
        if !facts.file_system.is_empty() {
            row(ui, &t!("properties.file_system"), &facts.file_system);
        }
    });
    if facts.total == 0 {
        return;
    }
    separator(ui);
    let ratio = theme::drive_usage_ratio(facts.total, facts.free).unwrap_or(0.0);
    let used_color = theme::drive_usage_color(ui.ctx(), ratio);
    let free_color = theme::drive_usage_background_color(ui.ctx());
    egui::Grid::new("properties_space")
        .num_columns(3)
        .spacing([18.0, 10.0])
        .show(ui, |ui| {
            space_row(ui, Some(used_color), &t!("properties.used"), facts.used());
            space_row(ui, Some(free_color), &t!("properties.free"), facts.free);
        });
    separator(ui);
    egui::Grid::new("properties_capacity")
        .num_columns(3)
        .spacing([18.0, 10.0])
        .show(ui, |ui| {
            space_row(ui, None, &t!("properties.capacity"), facts.total)
        });
    ui.add_space(10.0);
    ui.vertical_centered(|ui| {
        ring(ui, ratio, used_color, free_color);
        ui.add_space(6.0);
        if let Some(letter) = facts.letter() {
            ui.label(t!("properties.drive_letter", letter = letter.to_string()));
        }
    });
    if matches!(facts.kind, DriveType::Fixed | DriveType::Removable) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, &t!("properties.disk_cleanup"), true) {
                intents.push(Intent::DiskCleanup);
            }
        });
    }
}

/// "■ Used space:   233,401,094,144 bytes   217 GB"
fn space_row(ui: &mut egui::Ui, swatch: Option<egui::Color32>, name: &str, bytes: u64) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        if let Some(color) = swatch {
            ui.painter().rect_filled(rect, 0.0, color);
        }
        ui.add_space(4.0);
        ui.label(name);
    });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(t!("properties.bytes_value", bytes = bytes_text(bytes)));
    });
    ui.label(format_size(bytes));
    ui.end_row();
}

/// Usage ring: free space underneath, used space clockwise from the top.
fn ring(ui: &mut egui::Ui, ratio: f32, used: egui::Color32, free: egui::Color32) {
    let size = egui::vec2(
        RING_RADIUS * 2.0 + RING_WIDTH,
        RING_RADIUS * 2.0 + RING_WIDTH,
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    let center = rect.center();
    painter.circle_stroke(center, RING_RADIUS, egui::Stroke::new(RING_WIDTH, free));
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio <= 0.0 {
        return;
    }
    let steps = ((ratio * 96.0).ceil() as usize).max(2);
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|step| {
            let angle = -FRAC_PI_2 + TAU * ratio * step as f32 / steps as f32;
            center + RING_RADIUS * egui::vec2(angle.cos(), angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(
        points,
        egui::Stroke::new(RING_WIDTH, used),
    ));
}

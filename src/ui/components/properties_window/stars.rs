//! The rating as five stars, drawn as shapes so no font has to carry them.
//! Clicking a star sets that many; clicking the current count clears it.
use crate::ui::theme;
use eframe::egui;

const SIZE: f32 = 18.0;
const GAP: f32 = 3.0;
const COUNT: u8 = 5;
const FILLED: egui::Color32 = egui::Color32::from_rgb(240, 176, 40);

/// Shows `current` stars; returns the new count when one was clicked.
pub fn show(ui: &mut egui::Ui, current: u8, editable: bool) -> Option<u8> {
    let sense = if editable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(f32::from(COUNT) * (SIZE + GAP) - GAP, SIZE),
        egui::Sense::hover(),
    );
    let mut cells = Vec::with_capacity(usize::from(COUNT));
    for index in 0..COUNT {
        let rect = egui::Rect::from_min_size(
            row.min + egui::vec2(f32::from(index) * (SIZE + GAP), 0.0),
            egui::vec2(SIZE, SIZE),
        );
        let response = ui.interact(rect, ui.id().with(("rating_star", index)), sense);
        cells.push((rect, response));
    }
    // While pointing at a star, show the count a click would give.
    let preview = cells
        .iter()
        .position(|(_, response)| editable && response.hovered())
        .map(|index| index as u8 + 1);
    let lit = preview.unwrap_or(current);
    let outline = theme::secondary_text_color(ui.ctx());
    let mut clicked = None;
    for (index, (rect, response)) in cells.into_iter().enumerate() {
        let count = index as u8 + 1;
        paint(ui.painter(), rect, count <= lit, outline);
        if response.clicked() {
            clicked = Some(if count == current { 0 } else { count });
        }
    }
    clicked
}

fn paint(painter: &egui::Painter, rect: egui::Rect, filled: bool, outline: egui::Color32) {
    let center = rect.center();
    let outer = rect.width() / 2.0 - 1.0;
    let inner = outer * 0.42;
    // Ten corners, alternating outer tips and inner notches, from the top.
    let corners: Vec<egui::Pos2> = (0..10)
        .map(|corner| {
            let radius = if corner % 2 == 0 { outer } else { inner };
            let angle = -std::f32::consts::FRAC_PI_2 + corner as f32 * std::f32::consts::PI / 5.0;
            center + radius * egui::vec2(angle.cos(), angle.sin())
        })
        .collect();
    if filled {
        // A star is not convex, but every corner sees the center: a fan of
        // triangles from it covers the shape exactly.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, FILLED);
        for corner in &corners {
            mesh.colored_vertex(*corner, FILLED);
        }
        for corner in 0..10u32 {
            mesh.add_triangle(0, 1 + corner, 1 + (corner + 1) % 10);
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        painter.add(egui::Shape::closed_line(
            corners,
            egui::Stroke::new(1.2, outline),
        ));
    }
}

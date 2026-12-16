use crate::app::copy_panel_state::TransferMetrics;
use crate::ui::theme;
use eframe::egui::{self, Stroke};

pub(super) fn render(ui: &mut egui::Ui, metrics: &TransferMetrics) {
    if metrics.history.len() < 2 || !metrics.history.iter().any(|&value| value > 0.) {
        return;
    }
    let maximum = metrics.history.iter().copied().fold(0.0f32, f32::max);
    ui.add_space(6.);
    ui.weak(format!("0 – {maximum:.2} MiB/s"));
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 84.0), egui::Sense::hover());
    let painter = ui.painter();
    let colors = theme::settings_colors(ui.ctx());
    painter.rect_filled(rect, 6.0, colors.content);
    let accent = theme::accent_color(ui.ctx());
    for line in 1..4 {
        let y = egui::lerp(rect.y_range(), line as f32 / 4.0);
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            Stroke::new(0.75, colors.separator),
        );
    }
    let points: Vec<_> = metrics
        .history
        .iter()
        .enumerate()
        .map(|(index, value)| {
            egui::pos2(
                rect.left() + rect.width() * index as f32 / (metrics.history.len() - 1) as f32,
                rect.bottom() - 3.0 - (rect.height() - 6.0) * value / maximum,
            )
        })
        .collect();
    let mut mesh = egui::Mesh::default();
    for (index, &point) in points.iter().enumerate() {
        mesh.colored_vertex(point, accent.gamma_multiply(0.22));
        mesh.colored_vertex(
            egui::pos2(point.x, rect.bottom()),
            egui::Color32::TRANSPARENT,
        );
        if index > 0 {
            let i = index as u32 * 2;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i, i - 1, i + 1);
        }
    }
    painter.add(mesh);
    painter.add(egui::Shape::line(points, Stroke::new(1.8, accent)));
}

use crate::ui::theme::SettingsColors;
use eframe::egui;
use std::sync::Arc;

const GAP: f32 = 3.0;
const PADDING: f32 = 5.0;

/// Informational key labels, painted as one non-interactive group.
pub(crate) struct Keycaps {
    keys: Vec<Arc<egui::Galley>>,
    pub size: egui::Vec2,
}

impl Keycaps {
    pub fn new<'a>(
        ui: &egui::Ui,
        keys: impl IntoIterator<Item = &'a str>,
        color: egui::Color32,
    ) -> Self {
        let mut font = egui::TextStyle::Body.resolve(ui.style());
        font.size *= 0.9;
        let keys: Vec<_> = keys
            .into_iter()
            .map(|key| {
                ui.painter()
                    .layout_no_wrap(key.to_owned(), font.clone(), color)
            })
            .collect();
        let width = keys
            .iter()
            .map(|key| key.size().x + 2.0 * PADDING)
            .sum::<f32>()
            + GAP * keys.len().saturating_sub(1) as f32;
        let height = keys.iter().map(|key| key.size().y).fold(0.0, f32::max) + 4.0;
        Self {
            keys,
            size: egui::vec2(width, height.max(20.0)),
        }
    }

    pub fn paint(&self, painter: &egui::Painter, mut pos: egui::Pos2, colors: &SettingsColors) {
        for key in &self.keys {
            let size = egui::vec2(key.size().x + 2.0 * PADDING, self.size.y);
            painter.rect(
                egui::Rect::from_min_size(pos, size),
                4.0,
                colors.control,
                egui::Stroke::new(1.0, colors.card_border),
                egui::StrokeKind::Inside,
            );
            painter.galley(
                pos + egui::vec2(PADDING, (size.y - key.size().y) / 2.0),
                key.clone(),
                colors.secondary,
            );
            pos.x += size.x + GAP;
        }
    }

    pub fn show(&self, ui: &mut egui::Ui, colors: &SettingsColors) {
        let sense = if ui.memory(|memory| memory.options.screen_reader) {
            egui::Sense::focusable_noninteractive()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(self.size, sense);
        self.paint(ui.painter(), rect.min, colors);
        response.widget_info(|| {
            let shortcut = self
                .keys
                .iter()
                .map(|key| key.text())
                .collect::<Vec<_>>()
                .join("+");
            egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), shortcut)
        });
    }
}

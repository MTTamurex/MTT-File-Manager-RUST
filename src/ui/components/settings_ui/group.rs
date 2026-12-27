//! Titled groups of related settings, drawn as one card with dividers.

use super::style::{
    CARD_RADIUS, GROUP_TITLE_SIZE, ROW_DESCRIPTION_SIZE, SPACE_SM, SPACE_XL, SPACE_XS,
};
use crate::ui::theme;
use eframe::egui::{self, RichText};

pub struct Group<'a> {
    title: &'a str,
    description: Option<&'a str>,
}

impl<'a> Group<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            description: None,
        }
    }

    /// Note under the title that applies to the whole group.
    pub fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    pub fn show<R>(self, ui: &mut egui::Ui, add_rows: impl FnOnce(&mut Card) -> R) -> R {
        let colors = theme::settings_colors(ui.ctx());
        let heading = ui.label(
            RichText::new(self.title)
                .size(GROUP_TITLE_SIZE)
                .strong()
                .color(colors.text),
        );
        super::reveal::mark(ui, self.title, heading.rect.expand(4.0));
        if let Some(description) = self.description {
            ui.add_space(SPACE_XS / 2.0);
            ui.label(
                RichText::new(description)
                    .size(ROW_DESCRIPTION_SIZE)
                    .color(colors.secondary),
            );
        }
        ui.add_space(SPACE_SM);
        let inner = egui::Frame::new()
            .fill(theme::effects::overlay(ui.ctx(), colors.card))
            .stroke(egui::Stroke::new(1.0, colors.card_border))
            .corner_radius(CARD_RADIUS)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                use_card_control_colors(ui, &colors);
                add_rows(&mut Card { ui, rows: 0 })
            })
            .inner;
        ui.add_space(SPACE_XL);
        inner
    }
}

/// Body of a [`Group`]; each row is separated from the previous one by a divider.
pub struct Card<'u> {
    ui: &'u mut egui::Ui,
    rows: usize,
}

impl Card<'_> {
    pub fn row<R>(&mut self, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        if self.rows > 0 {
            let (rect, _) = self.ui.allocate_exact_size(
                egui::vec2(self.ui.available_width(), 1.0),
                egui::Sense::hover(),
            );
            let color = theme::settings_colors(self.ui.ctx()).separator;
            self.ui
                .painter()
                .hline(rect.x_range(), rect.center().y, (1.0, color));
        }
        self.rows += 1;
        add(self.ui)
    }
}

/// Widgets keep egui's fill, which some themes share with the card itself;
/// give them a fill that stands out from the card.
pub(crate) fn use_card_control_colors(ui: &mut egui::Ui, colors: &theme::SettingsColors) {
    let widgets = &mut ui.visuals_mut().widgets;
    for (widget, fill) in [
        (&mut widgets.inactive, colors.control),
        (&mut widgets.hovered, colors.control_hover),
        (&mut widgets.active, colors.control_hover),
        (&mut widgets.open, colors.control_hover),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
    }
}

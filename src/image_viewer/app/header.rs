//! The bar above the image: file name and folder on the left; image actions,
//! previous / position / next and full screen on the right.

use super::toolbar::{group_separator, Availability, ToolbarAction, ITEM_SPACING};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;
use crate::ui::views::list_view::truncate_text_middle;
use eframe::egui::{self, RichText};
use rust_i18n::t;

/// Least space between the name block and the first action.
const NAME_GAP: f32 = 12.0;
const BUTTON_SIZE: f32 = 28.0;
const COUNTER_PADDING: f32 = 8.0;

impl super::DedicatedImageViewerApp {
    pub(super) fn render_header(&mut self, root_ui: &mut egui::Ui) {
        let ctx = root_ui.ctx().clone();
        let colors = theme::settings_colors(&ctx);
        // egui clips the panel before laying out its contents. Size both lines
        // up front, including on the frame when the system fonts arrive.
        let body = egui::TextStyle::Body.resolve(root_ui.style());
        let name_font = egui::FontId::new(body.size + 1.5, body.family.clone());
        let path_font = egui::FontId::new((body.size - 1.0).max(9.0), body.family);
        let height = root_ui.fonts_mut(|fonts| {
            (fonts.row_height(&name_font) + 1.0 + fonts.row_height(&path_font)).max(BUTTON_SIZE)
        });
        let frame = egui::Frame::new()
            .fill(theme::effects::bar(&ctx, colors.card))
            .inner_margin(egui::Margin {
                left: 14,
                right: 8,
                top: 8,
                bottom: 8,
            });
        let mut action = None;
        egui::Panel::top("image_viewer_header")
            .exact_size(height + frame.total_margin().sum().y)
            .frame(frame)
            .show(root_ui, |ui| {
                let (row, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), height),
                    egui::Sense::hover(),
                );
                let state = self.availability();

                // Right to left: the actions keep their place and the name
                // takes whatever width is left.
                let actions = egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center));
                ui.scope_builder(actions, |ui| {
                    ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                    let view = self.view_group(ui, &state);
                    group_separator(ui);
                    let navigation = self.navigation_group(ui, &state);
                    let image = self.action_groups(ui, &state);
                    action = view.or(navigation).or(image);

                    let mut names = ui.available_rect_before_wrap();
                    names.max.x -= NAME_GAP;
                    let names_ui = egui::UiBuilder::new()
                        .max_rect(names)
                        .layout(egui::Layout::top_down(egui::Align::Min));
                    ui.scope_builder(names_ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        self.paint_names(ui, &name_font, &path_font, names.width());
                    });
                });

                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.top() - 8.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() + 8.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
            });
        self.render_crop_confirmation(&ctx);
        if let Some(action) = action {
            self.apply_toolbar_action(action, &ctx);
        }
    }

    fn paint_names(
        &self,
        ui: &mut egui::Ui,
        name_font: &egui::FontId,
        path_font: &egui::FontId,
        width: f32,
    ) {
        let colors = theme::settings_colors(ui.ctx());
        let width = width.max(0.0);
        let Some(path) = self.current_path() else {
            ui.add(
                egui::Label::new(
                    RichText::new(t!("imageviewer.no_image"))
                        .font(name_font.clone())
                        .strong()
                        .color(colors.text),
                )
                .selectable(false),
            );
            return;
        };

        let name = self.current_filename();
        let shown = truncate_text_middle(&name, width, name_font, ui);
        let response = ui.add(
            egui::Label::new(
                RichText::new(&shown)
                    .font(name_font.clone())
                    .strong()
                    .color(colors.text),
            )
            .selectable(false)
            .truncate(),
        );
        if shown != *name {
            response.on_hover_text(name.as_ref());
        }

        if let Some(folder) = path.parent().map(|parent| parent.to_string_lossy()) {
            let shown = truncate_text_middle(&folder, width, path_font, ui);
            let response = ui.add(
                egui::Label::new(
                    RichText::new(&shown)
                        .font(path_font.clone())
                        .color(colors.secondary),
                )
                .selectable(false)
                .truncate(),
            );
            if shown != *folder {
                response.on_hover_text(folder.as_ref());
            }
        }
    }

    /// Next, position and previous, right to left.
    fn navigation_group(&self, ui: &mut egui::Ui, state: &Availability) -> Option<ToolbarAction> {
        let total = self.sequence.entries.len();
        let mut action = None;

        let next = ToolButton::new(SettingsIcon::ChevronRight, &t!("imageviewer.next"))
            .enabled(state.transform && self.current_index + 1 < total)
            .show(ui);
        if next.clicked() {
            action = Some(ToolbarAction::Next);
        }

        let font = body_font(ui);
        let colors = theme::settings_colors(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(self.counter_width(ui, &font), BUTTON_SIZE),
            egui::Sense::hover(),
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            self.position_text(),
            font,
            colors.text,
        );

        let previous = ToolButton::new(SettingsIcon::ChevronLeft, &t!("imageviewer.previous"))
            .enabled(state.transform && self.current_index > 0)
            .show(ui);
        if previous.clicked() {
            action = Some(ToolbarAction::Previous);
        }
        group_separator(ui);
        action
    }

    fn position_text(&self) -> String {
        let total = self.sequence.entries.len();
        if total == 0 {
            "0 / 0".to_owned()
        } else {
            format!("{} / {}", self.current_index + 1, total)
        }
    }

    /// Wide enough for the largest position, so the arrows do not move while
    /// navigating.
    fn counter_width(&self, ui: &egui::Ui, font: &egui::FontId) -> f32 {
        let total = self.sequence.entries.len();
        let widest = format!("{total} / {total}");
        let text_width = ui
            .painter()
            .layout_no_wrap(widest, font.clone(), egui::Color32::WHITE)
            .size()
            .x;
        text_width + 2.0 * COUNTER_PADDING
    }
}

fn body_font(ui: &egui::Ui) -> egui::FontId {
    egui::TextStyle::Body.resolve(ui.style())
}

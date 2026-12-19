use crate::app::address_suggestions::AddressSuggestions;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::{preview_panel::utils::truncate_text_to_fit, theme, video_overlay};
use eframe::egui;

const ROW_HEIGHT: f32 = 28.0;

pub(super) enum Rows<'a> {
    History(&'a [(String, String)]),
    Suggestions(&'a AddressSuggestions),
}

impl Rows<'_> {
    /// The editor owns keyboard focus, including while the scrollbar is dragged.
    pub(super) fn show(
        &self,
        ctx: &egui::Context,
        bar: egui::Rect,
        reset_scroll: bool,
        reveal_selection: bool,
    ) -> (egui::Rect, Option<usize>) {
        let (id, count, selected) = match self {
            Self::History(paths) => ("address_history_popup", paths.len(), None),
            Self::Suggestions(list) => ("address_suggestions_popup", list.len(), list.selected),
        };
        let mut clicked = None;
        let pos = bar.left_bottom() + egui::vec2(0.0, 2.0);
        let popup_id = egui::Id::new(id);
        let response = egui::Area::new(popup_id)
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let frame = video_overlay::popup_frame(ui, popup_id);
                let margin = frame.total_margin().sum();
                let content_height = count as f32 * ROW_HEIGHT;
                let height = (ctx.content_rect().bottom() - pos.y - margin.y)
                    .clamp(ROW_HEIGHT, ROW_HEIGHT * 8.0)
                    .min(content_height);
                frame.show(ui, |ui| {
                    ui.set_width((bar.width() - margin.x).max(1.0));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // Area remembers the previous size, even after a one-row result.
                    let mut scroll = egui::ScrollArea::vertical()
                        .max_height(height)
                        .min_scrolled_height(height);
                    if let Some(index) = selected.filter(|_| reveal_selection) {
                        // The selected row may be outside the virtualized range.
                        let center = (index as f32 + 0.5) * ROW_HEIGHT;
                        let offset = (center - height * 0.5).clamp(0.0, content_height - height);
                        scroll = scroll.vertical_scroll_offset(offset);
                    } else if reset_scroll {
                        scroll = scroll.vertical_scroll_offset(0.0);
                    }
                    scroll.show_rows(ui, ROW_HEIGHT, count, |ui, range| {
                        for index in range {
                            // A release must target the same path in the same row as the press.
                            let (id, name, icon) = match self {
                                Self::History(paths) => (
                                    popup_id.with((index, &paths[index].1)),
                                    paths[index].0.as_str(),
                                    None,
                                ),
                                Self::Suggestions(list) => {
                                    let entry = list.get(index);
                                    let icon = if entry.is_dir {
                                        SettingsIcon::Folder
                                    } else {
                                        SettingsIcon::File
                                    };
                                    let id = popup_id.with((index, list.path(index), entry.is_dir));
                                    (id, entry.name.as_str(), Some(icon))
                                }
                            };
                            let response = row(ui, id, name, icon, selected == Some(index));
                            if response.clicked()
                                && response
                                    .interact_pointer_pos()
                                    .is_none_or(|p| response.interact_rect.contains(p))
                            {
                                clicked = Some(index);
                            }
                        }
                    });
                });
            });
        video_overlay::register_rect(ctx, popup_id, response.response.rect);
        (response.response.rect, clicked)
    }
}

fn row(
    ui: &mut egui::Ui,
    id: egui::Id,
    name: &str,
    icon: Option<SettingsIcon>,
    selected: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), ROW_HEIGHT));
    let response = ui.interact(
        rect,
        id,
        egui::Sense::click() - egui::Sense::focusable_noninteractive(),
    );
    if selected || response.hovered() {
        let fill = if selected {
            settings_ui::accent_tint(ui.ctx())
        } else {
            settings_ui::hover_fill(ui.ctx())
        };
        ui.painter().rect_filled(rect, 3.0, fill);
    }
    let mut text = rect.shrink2(egui::vec2(8.0, 0.0));
    if let Some(icon) = icon {
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            text.left_center() + egui::vec2(8.0, 0.0),
            16.0,
            theme::secondary_text_color(ui.ctx()),
        );
        text.min.x += 24.0;
    }
    let font = egui::TextStyle::Button.resolve(ui.style());
    let truncated = truncate_text_to_fit(name, text.width(), &font, ui);
    ui.painter().text(
        text.left_center(),
        egui::Align2::LEFT_CENTER,
        &truncated,
        font,
        theme::text_color(ui.ctx()),
    );
    if truncated != name {
        video_overlay::hover_text(&response, name);
    }
    response
}

use std::ops::Range;

use eframe::egui;
use rust_i18n::t;

use super::XlsxViewerApp;
use crate::ui::{
    components::settings_ui::{paint_focus_outline, SettingsIcon, ToolButton},
    theme,
};

const TAB_GAP: f32 = 4.0;
const TAB_PADDING: f32 = 12.0;
const MAX_TAB_WIDTH: f32 = 280.0;

pub(super) struct TabLayout {
    font: egui::FontId,
    pixels_per_point: f32,
    width: f32,
    tabs: Vec<egui::Rangef>,
    navigation: bool,
}

impl TabLayout {
    fn new(ui: &egui::Ui, font: egui::FontId, width: f32, names: &[String]) -> Self {
        let single = names.len() == 1;
        let widths: Vec<_> = names
            .iter()
            .map(|name| {
                let text = ui.painter().layout_no_wrap(
                    name.clone(),
                    font.clone(),
                    egui::Color32::PLACEHOLDER,
                );
                let cap = if single {
                    width
                } else {
                    width.min(MAX_TAB_WIDTH)
                };
                (text.size().x.ceil() + 2.0 * TAB_PADDING).min(cap)
            })
            .collect();
        let content_width =
            widths.iter().sum::<f32>() + TAB_GAP * names.len().saturating_sub(1) as f32;
        let navigation_width = 2.0 * ToolButton::ICON_BUTTON_WIDTH
            + crate::document_viewer::group_separator_width()
            + 3.0 * TAB_GAP;
        let navigation = content_width > width && width >= navigation_width + 54.0;
        let tab_width_limit = if navigation {
            width - navigation_width
        } else {
            width
        };
        let mut left = 0.0;
        let tabs = widths
            .into_iter()
            .map(|width| {
                let right = left + width.min(tab_width_limit);
                let tab = egui::Rangef::new(left, right);
                left = right + TAB_GAP;
                tab
            })
            .collect();
        Self {
            font,
            pixels_per_point: ui.ctx().pixels_per_point(),
            width,
            tabs,
            navigation,
        }
    }

    fn visible_tabs(&self, viewport: egui::Rect) -> Range<usize> {
        // Include a neighbour at each end so Tab/Shift+Tab can focus it and scroll it into view.
        let first = self.tabs.partition_point(|tab| tab.max < viewport.left());
        let end = self.tabs.partition_point(|tab| tab.min <= viewport.right());
        first.saturating_sub(1)..(end + 1).min(self.tabs.len())
    }
}

impl XlsxViewerApp {
    pub(super) fn invalidate_tabs_after_font_change(&mut self, ctx: &egui::Context) {
        // set_fonts queues the new definitions for the next egui pass.
        self.tab_font_change_pass = Some(ctx.cumulative_pass_nr() + 1);
    }

    pub(super) fn show_sheet_tabs(&mut self, root_ui: &mut egui::Ui) {
        if self
            .tab_font_change_pass
            .is_some_and(|pass| root_ui.ctx().cumulative_pass_nr() >= pass)
        {
            self.tab_layout = None;
            self.tab_font_change_pass = None;
        }

        let colors = theme::settings_colors(root_ui.ctx());
        let tab_height = (root_ui.text_style_height(&egui::TextStyle::Button) + 8.0).max(28.0);
        let frame = egui::Frame::new()
            .fill(theme::effects::bar(root_ui.ctx(), colors.card))
            .inner_margin(egui::Margin::symmetric(8, 3));
        egui::Panel::bottom("xlsx_sheet_tabs")
            .exact_size(tab_height + 6.0)
            .show_separator_line(false)
            .frame(frame)
            .show(root_ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.top() - 3.0,
                    egui::Stroke::new(1.0, colors.card_border),
                );
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = TAB_GAP;
                    ui.spacing_mut().button_padding.x = TAB_PADDING;
                    ui.style_mut().always_scroll_the_only_direction = true;

                    let width = ui.available_width();
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let reflow = self.tab_layout.as_ref().is_none_or(|layout| {
                        layout.width != width
                            || layout.font != font
                            || layout.pixels_per_point != ui.ctx().pixels_per_point()
                            || layout.tabs.len() != self.sheet_names.len()
                    });
                    if reflow {
                        self.tab_layout = Some(TabLayout::new(ui, font, width, &self.sheet_names));
                    }
                    let layout = self.tab_layout.as_ref().expect("tab layout prepared");
                    let mut clicked = None;
                    if layout.navigation {
                        clicked = self.sheet_tab_navigation(ui);
                        crate::document_viewer::group_separator(ui);
                    }

                    let active = clicked.unwrap_or(self.selected_sheet);
                    let layout_id = ui.id().with("active_tab");
                    let reveal_active = ui.data_mut(|data| {
                        let previous = data.get_temp::<usize>(layout_id);
                        data.insert_temp(layout_id, active);
                        reflow || previous != Some(active)
                    });

                    let mut scroll_area = egui::ScrollArea::horizontal()
                        .id_salt("xlsx_sheet_tabs_scroll")
                        .auto_shrink([false, true])
                        .max_height(tab_height);
                    if reveal_active {
                        if let Some(tab) = layout.tabs.get(active) {
                            let first_offset = (tab.max - ui.available_width()).clamp(0.0, tab.min);
                            let offset = self.tab_scroll_offset.clamp(first_offset, tab.min);
                            if offset != self.tab_scroll_offset {
                                scroll_area = scroll_area.horizontal_scroll_offset(offset);
                            }
                        }
                    }
                    let output = scroll_area.show_viewport(ui, |ui, viewport| {
                        let origin = ui.max_rect().min;
                        let content_width = layout.tabs.last().map_or(0.0, |tab| tab.max);
                        ui.set_min_size(egui::vec2(content_width, tab_height));
                        for index in layout.visible_tabs(viewport) {
                            let rect = tab_rect(origin, layout.tabs[index], tab_height);
                            let response = sheet_tab(
                                ui,
                                rect,
                                index,
                                &self.sheet_names[index],
                                active == index,
                            );
                            if response.clicked() {
                                clicked = Some(index);
                            }
                        }
                    });
                    self.tab_scroll_offset = output.state.offset.x;
                    if let Some(index) = clicked {
                        self.select_sheet(index);
                    }
                });
            });
    }

    fn sheet_tab_navigation(&self, ui: &mut egui::Ui) -> Option<usize> {
        let previous = ToolButton::new(SettingsIcon::ChevronLeft, &t!("xlsxviewer.previous_sheet"))
            .enabled(self.selected_sheet > 0)
            .show(ui);
        let next = ToolButton::new(SettingsIcon::ChevronRight, &t!("xlsxviewer.next_sheet"))
            .enabled(self.selected_sheet + 1 < self.sheet_names.len())
            .show(ui);
        if previous.clicked() {
            Some(self.selected_sheet - 1)
        } else if next.clicked() {
            Some(self.selected_sheet + 1)
        } else {
            None
        }
    }
}

fn tab_rect(origin: egui::Pos2, tab: egui::Rangef, height: f32) -> egui::Rect {
    egui::Rect::from_min_size(
        origin + egui::vec2(tab.min, 0.0),
        egui::vec2(tab.span(), height),
    )
}

fn sheet_tab(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    index: usize,
    name: &str,
    selected: bool,
) -> egui::Response {
    let id = ui.id().with(("worksheet_tab", index));
    let response = ui
        .scope_builder(egui::UiBuilder::new().id(id).max_rect(rect), |ui| {
            let button = egui::Button::selectable(selected, name)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .stroke(egui::Stroke::NONE);
            ui.add_sized(rect.size(), button).on_hover_text(name)
        })
        .inner;
    if selected {
        let indicator = response.rect.shrink2(egui::vec2(8.0, 2.0));
        ui.painter().hline(
            indicator.x_range(),
            indicator.bottom(),
            egui::Stroke::new(2.0, theme::settings_colors(ui.ctx()).accent),
        );
    }
    if response.has_focus() {
        paint_focus_outline(ui, response.rect, 6.0);
    }
    if response.gained_focus() {
        response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_remeasure_after_the_queued_font_definitions_take_effect() {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut app = super::super::tests::ready_app();
        app.sheet_names = vec!["iiiiiiiiiiiiiiii".to_owned(), "Details".to_owned()];
        let mut original_width = 0.0;

        let _ = ctx.run_ui(Default::default(), |ui| {
            app.show_sheet_tabs(ui);
            original_width = app.tab_layout.as_ref().unwrap().tabs[0].span();
            let mut fonts = egui::FontDefinitions::default();
            fonts.families.insert(
                egui::FontFamily::Proportional,
                fonts.families[&egui::FontFamily::Monospace].clone(),
            );
            ctx.set_fonts(fonts);
            app.invalidate_tabs_after_font_change(&ctx);
        });
        let _ = ctx.run_ui(Default::default(), |ui| {
            app.show_sheet_tabs(ui);
            assert!(app.tab_layout.as_ref().unwrap().tabs[0].span() > original_width);
            assert!(app.tab_font_change_pass.is_none());
        });
    }
}

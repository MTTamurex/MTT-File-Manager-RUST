//! Floating search panel. Keep the reading area fixed and move the panel
//! down when it would cover the active Markdown result.

use eframe::egui;
use rust_i18n::t;

use super::super::toolbar::{floating_panel_frame, group_separator};
use super::TextViewerApp;
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::theme;

const PANEL_MARGIN: f32 = 10.0;
const PANEL_ID: &str = "text_search_panel";
const QUERY_WIDTH: f32 = 200.0;
const STATUS_PADDING: f32 = 6.0;

impl TextViewerApp {
    pub(in super::super) fn show_search_panel(
        &mut self,
        ctx: &egui::Context,
        reading_area: egui::Rect,
    ) {
        if !self.search.open {
            return;
        }
        let frame = floating_panel_frame(ctx);
        let id = egui::Id::new(PANEL_ID);
        let bounds = reading_area.shrink(PANEL_MARGIN);
        let width = (bounds.width() - frame.total_margin().sum().x).max(1.0);
        let previous = ctx.memory(|m| m.area_rect(id));
        let anchor = match (self.search.visible_markdown_match, previous) {
            (Some(hit), Some(panel)) => panel_anchor(bounds, panel.size(), hit),
            _ => egui::Align2::RIGHT_TOP,
        };
        let panel = egui::Area::new(id)
            .constrain_to(bounds)
            .anchor(anchor, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_max_width(width);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        self.search_panel_contents(ui);
                    });
                });
            });
        // A result count can wrap the buttons after the scroll request.
        let size = panel.response.rect.size();
        if (self.search.scroll_to_markdown_match || self.search.visible_markdown_match.is_some())
            && previous.is_none_or(|rect| (rect.height() - size.y).abs() > 0.5)
        {
            self.search.scroll_to_markdown_match = true;
            ctx.request_repaint();
        } else if self
            .search
            .visible_markdown_match
            .is_some_and(|hit| panel_anchor(bounds, size, hit) != anchor)
        {
            ctx.request_repaint();
        }
    }

    fn search_field(&mut self, ui: &mut egui::Ui) {
        let id = ui.make_persistent_id("search_query");
        let opening = std::mem::take(&mut self.search.focus_request);
        // Ctrl+F and the first input can arrive together. TextEdit processes
        // events during ui.add, so it needs focus before then.
        if opening {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        // TextEdit's default return key also accepts Alt+Enter. Only a
        // plain Enter should submit the query and release the field.
        let submit = ui.memory(|memory| memory.has_focus(id)) && ui.input(plain_enter_pressed);
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.search.query)
                .id(id)
                .return_key(None)
                .desired_width(QUERY_WIDTH)
                .hint_text(t!("textviewer.search_placeholder").to_string()),
        );
        if response.changed() && self.search.query.trim() != self.search.submitted_query {
            self.search.clear_results();
            self.scroll_to_line = None;
        }

        if submit {
            response.surrender_focus();
            self.execute_search();
        } else if opening && !response.has_focus() {
            // The initial invisible sizing pass can clear keyboard focus.
            response.request_focus();
        }
    }

    fn search_panel_contents(&mut self, ui: &mut egui::Ui) {
        self.search_field(ui);
        self.search_status(ui);

        // Keep the navigation buttons together when the window narrows.
        let actions_width =
            crate::document_viewer::search_actions_width(ui.spacing().item_spacing.x);
        if ui.available_size_before_wrap().x < actions_width {
            ui.end_row();
        }
        if ToolButton::new(SettingsIcon::Search, &t!("textviewer.search_button"))
            .show(ui)
            .clicked()
        {
            self.execute_search();
        }
        group_separator(ui);

        let has_results = self.search.occurrences.len() > 0;
        if ToolButton::new(SettingsIcon::ChevronLeft, &t!("textviewer.search_prev"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.previous_search_match();
        }
        if ToolButton::new(SettingsIcon::ChevronRight, &t!("textviewer.search_next"))
            .enabled(has_results)
            .show(ui)
            .clicked()
        {
            self.next_search_match();
        }
        if ToolButton::new(SettingsIcon::Close, &t!("textviewer.search_close"))
            .show(ui)
            .clicked()
        {
            self.close_search();
        }
    }

    /// "No matches" or the match position, from the results already kept;
    /// nothing while no search has run.
    fn search_status(&self, ui: &mut egui::Ui) {
        let colors = theme::settings_colors(ui.ctx());
        let (text, color) = if self.search.submitted_query.is_empty() {
            return;
        } else if self.search.occurrences.len() > 0 {
            (
                t!(
                    "textviewer.search_result_count",
                    current = (self.search.current + 1).to_string(),
                    total = self.search.occurrences.len().to_string()
                ),
                colors.secondary,
            )
        } else {
            (t!("textviewer.search_no_results"), colors.error)
        };
        ui.add_space(STATUS_PADDING);
        ui.add(
            egui::Label::new(egui::RichText::new(text).color(color))
                .selectable(false)
                .truncate(),
        );
        ui.add_space(STATUS_PADDING);
    }
}

fn plain_enter_pressed(input: &egui::InputState) -> bool {
    input.events.iter().any(|event| {
        matches!(
            event,
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
                ..
            }
        )
    })
}

// In short windows a centered result can overlap both panel positions.
// Keep any extra scroll space while the result is on screen, even after
// navigation has finished and the user is scrolling manually.
pub(in super::super) fn adjust_match_scroll(
    ui: &mut egui::Ui,
    viewport_height: f32,
    hit: egui::Rect,
) -> f32 {
    let Some(panel) = ui.memory(|m| m.area_rect(egui::Id::new(PANEL_ID))) else {
        return 0.0;
    };
    let room = (viewport_height - hit.height()).max(0.0) * 0.5;
    let clearance = (panel.height() + PANEL_MARGIN + 2.0).min(2.0 * room);
    let shift = clearance - room;
    if shift <= 0.0 {
        return 0.0;
    }
    // egui centers in the clip rect, which can include extra margins.
    let correction = (ui.clip_rect().height() - viewport_height) * 0.5;
    if hit.top() < clearance {
        // A short document may fit entirely in the window, yet the hit
        // cannot fit below the panel. Allow it to scroll above the panel.
        ui.set_min_height(hit.bottom() + clearance);
        correction + shift
    } else {
        correction - shift
    }
}

fn panel_anchor(bounds: egui::Rect, size: egui::Vec2, hit: egui::Rect) -> egui::Align2 {
    let top = egui::Align2::RIGHT_TOP;
    let bottom = egui::Align2::RIGHT_BOTTOM;
    if hit.intersects(top.align_size_within_rect(size, bounds))
        && !hit.intersects(bottom.align_size_within_rect(size, bounds))
    {
        bottom
    } else {
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_moves_only_when_it_would_cover_the_match() {
        let bounds = egui::Rect::from_min_size(egui::pos2(10.0, 50.0), egui::vec2(800.0, 450.0));
        let size = egui::vec2(400.0, 42.0);
        let at = |x, y| {
            let hit = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(80.0, 16.0));
            panel_anchor(bounds, size, hit)
        };
        assert_eq!(at(600.0, 55.0), egui::Align2::RIGHT_BOTTOM);
        assert_eq!(at(50.0, 55.0), egui::Align2::RIGHT_TOP);
        assert_eq!(at(600.0, 470.0), egui::Align2::RIGHT_TOP);
    }
}

//! The same two-line row is used on the start screen and in the full menu.
use super::*;
use egui::{pos2, vec2, Align, Layout, Rect, RichText, Sense, TextStyle};

const QUICK_LIMIT: usize = 3;

pub(super) fn row_height(ui: &egui::Ui, menu: bool) -> f32 {
    let text = 2.0 * ui.text_style_height(&TextStyle::Body);
    if menu {
        (text + 12.0).max(46.0)
    } else {
        (text + 8.0).max(42.0)
    }
}

pub(super) fn quick_access(
    ui: &mut egui::Ui,
    search: &GlobalSearchState,
    tags: &Tags,
    rect: Rect,
) -> Option<Command> {
    let saved = &search.saved;
    let n = saved.entries.len().min(QUICK_LIMIT);
    let width = (rect.width() - 32.0).clamp(1.0, 430.0);
    let bounds = Rect::from_center_size(rect.center(), vec2(width, rect.height().max(1.0)));
    let mut area = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bounds)
            .layout(Layout::top_down(Align::Min))
            .id_salt("quick_saved_searches"),
    );
    area.set_clip_rect(rect.intersect(ui.clip_rect()));
    let mut action = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut area, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let content_height = 94.0 + row_height(ui, false) * n as f32;
            let compact = bounds.height() < content_height;
            ui.add_space(((bounds.height() - content_height) * 0.34).max(4.0));
            settings_ui::status_message(
                ui,
                settings_ui::StatusVisual::Icon(SettingsIcon::Search),
                settings_ui::Tone::Accent,
                &t!("search.state_start_title"),
                &t!("search.state_start_body"),
            );
            ui.add_space(if compact { 8.0 } else { 18.0 });
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                settings_ui::sub_header(ui, &t!("search.saved"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let all = egui::Button::new(
                        RichText::new(t!("search.saved_view_all"))
                            .color(theme::accent_color(ui.ctx())),
                    )
                    .frame(false);
                    if ui.add(all).clicked() {
                        action = Some(Command::ViewAll);
                    }
                });
            });
            ui.add_space(if compact { 2.0 } else { 4.0 });
            for index in 0..n {
                if let (Some(command), _) = row(ui, saved, tags, index, false, false) {
                    action = Some(command);
                }
            }
            ui.add_space(if compact { 2.0 } else { 8.0 });
        });
    action
}

/// The delete control has its own hit area and keyboard focus. It remains
/// available even when the saved definition can no longer be executed.
pub(super) fn row(
    ui: &mut egui::Ui,
    saved: &SavedSearches,
    tags: &Tags,
    index: usize,
    menu: bool,
    focus: bool,
) -> (Option<Command>, bool) {
    let entry = &saved.entries[index];
    let definition = entry.search.as_ref().filter(|s| {
        s.filters
            .tag_filter
            .tags_available(|id| tags.contains_key(id))
    });
    let available = definition.is_some();
    let enabled = available && !saved.busy();
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row_height(ui, menu)));
    let mut run_rect = rect;
    if menu {
        run_rect.max.x -= ToolButton::ICON_BUTTON_WIDTH + 6.0;
    }
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let id = ui.id().with(("saved_search", entry.id));
    let mut run = ui.interact(run_rect, id, sense);
    if enabled {
        run = run.on_hover_cursor(egui::CursorIcon::PointingHand);
        if focus {
            run.request_focus();
        }
    }
    let mut focused = run.has_focus();
    if menu {
        let button = Rect::from_center_size(
            pos2(
                rect.right() - ToolButton::ICON_BUTTON_WIDTH / 2.0 - 2.0,
                rect.center().y,
            ),
            egui::Vec2::splat(ToolButton::ICON_BUTTON_WIDTH),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(button));
        let remove = ToolButton::new(SettingsIcon::Delete, &t!("search.remove_saved"))
            .destructive()
            .enabled(!saved.busy())
            .show(&mut child);
        if focus && !available && !saved.busy() {
            remove.request_focus();
        }
        focused |= remove.has_focus();
        if remove.clicked() {
            return (Some(Command::AskRemove(index)), focused);
        }
    }
    let description = definition.map_or_else(
        || t!("search.saved_unavailable").into_owned(),
        |search| summary::description(search, tags),
    );
    run.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            enabled,
            format!(
                "{} · {description}",
                t!("search.run_saved", name = entry.name.as_str())
            ),
        )
    });
    if ui.is_rect_visible(run_rect) {
        let colors = theme::settings_colors(ui.ctx());
        if enabled && (run.hovered() || run.has_focus()) {
            let fill = if run.is_pointer_button_down_on() {
                settings_ui::accent_tint(ui.ctx())
            } else {
                settings_ui::hover_fill(ui.ctx())
            };
            ui.painter().rect_filled(run_rect, 6.0, fill);
        }
        if run.has_focus() {
            settings_ui::paint_focus_outline(ui, run_rect, 6.0);
        }
        let y = rect.center().y;
        let icon = if available {
            SettingsIcon::Bookmark
        } else {
            SettingsIcon::Warning
        };
        let color = if available {
            colors.accent
        } else {
            colors.warning
        };
        settings_ui::paint_icon(ui.painter(), icon, pos2(rect.left() + 17.0, y), 16.0, color);
        if enabled {
            settings_ui::paint_icon(
                ui.painter(),
                SettingsIcon::ChevronRight,
                pos2(run_rect.right() - 12.0, y),
                14.0,
                colors.secondary,
            );
        }
        let width = (run_rect.width() - 56.0).max(1.0);
        let text = |label: RichText, style| {
            egui::WidgetText::from(label).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                width,
                style,
            )
        };
        let title = text(
            RichText::new(&entry.name).strong().color(if enabled {
                colors.text
            } else {
                colors.secondary
            }),
            TextStyle::Body,
        );
        let subtitle = text(
            RichText::new(&description).size(11.5).color(if available {
                colors.secondary
            } else {
                colors.warning
            }),
            TextStyle::Small,
        );
        let top = pos2(
            rect.left() + 32.0,
            y - (title.size().y + subtitle.size().y + 2.0) / 2.0,
        );
        let bottom = top + vec2(0.0, title.size().y + 2.0);
        if title.elided || subtitle.elided {
            run = run.on_hover_ui(|ui| {
                ui.strong(&entry.name);
                if let Some(search) = definition {
                    ui.label(summary::criteria(search, tags).join(" · "));
                } else {
                    ui.label(&description);
                }
            });
        }
        ui.painter().galley(top, title, colors.text);
        ui.painter().galley(bottom, subtitle, colors.secondary);
    }
    (
        (enabled && run.clicked()).then_some(Command::Run(index)),
        focused,
    )
}

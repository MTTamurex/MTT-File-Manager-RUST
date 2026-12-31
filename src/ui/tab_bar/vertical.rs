//! Fixed header and scrollable workspace rows. Docking is handled by the main window.
use super::{tab_content, tabs_renderer, MainTabs, Presentation, TabBackgrounds, TabBarAction};
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::{sidebar, theme};
use eframe::egui::{self, vec2, Color32, Rect, Sense};
use rust_i18n::t;

#[cfg(test)]
mod tests;

const ROW: f32 = 30.0;
const GAP: f32 = 4.0;

pub(super) fn focus_ring(ui: &egui::Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        5.0,
        egui::Stroke::new(1.0, theme::accent_color(ui.ctx())),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn paint_row(
    ui: &egui::Ui,
    response: &egui::Response,
    active: bool,
    drop_target: bool,
) -> Color32 {
    let rect = response.rect;
    let selected = active || drop_target || response.is_pointer_button_down_on();
    if selected || ui.rect_contains_pointer(rect) {
        let fill = if selected {
            theme::selection_color(ui.ctx())
        } else {
            settings_ui::hover_fill(ui.ctx())
        };
        ui.painter().rect_filled(rect, 6.0, fill);
    }
    if active {
        let indicator =
            Rect::from_center_size(rect.left_center() + vec2(1.5, 0.0), vec2(3.0, 16.0));
        ui.painter()
            .rect_filled(indicator, 1.5, theme::accent_color(ui.ctx()));
    }
    if response.has_focus() || drop_target {
        focus_ring(ui, rect);
    }
    if selected {
        theme::selection_text_color(ui.ctx())
    } else {
        theme::text_color(ui.ctx())
    }
}

fn paint_header_title(ui: &egui::Ui, rect: Rect) {
    const ICON_GAP: f32 = 6.0;
    let color = ui.visuals().text_color();
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Tabs,
        rect.left_center() + vec2(sidebar::ICON_SIZE / 2.0, 0.0),
        sidebar::ICON_SIZE,
        color,
    );
    let text = rect.with_min_x(rect.left() + sidebar::ICON_SIZE + ICON_GAP);
    // At high zoom the dock can shrink below its usual minimum width.
    if text.width() < sidebar::header::FONT.size {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        t!("command_palette.tabs").into_owned(),
        sidebar::header::FONT,
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(text.width());
    let title = ui.painter().layout_job(job);
    let bounds = egui::Align2::LEFT_CENTER.anchor_size(text.left_center(), title.size());
    ui.painter().galley(bounds.min, title, color);
}

fn header(ui: &mut egui::Ui, compact: bool, overlay: bool) -> TabBarAction {
    let (rect, _) = sidebar::header::allocate(ui, Sense::hover());
    let toggle_center = if compact {
        rect.center()
    } else {
        rect.right_center() - vec2(22.0, 0.0)
    };
    let toggle = Rect::from_center_size(toggle_center, egui::Vec2::splat(28.0));
    let mut action = TabBarAction::None;
    if !compact {
        let find = toggle.translate(vec2(-30.0, 0.0));
        let clicked = ui
            .place(find, |ui: &mut egui::Ui| {
                settings_ui::icon_button(ui, SettingsIcon::Search, &t!("tabs.find"))
            })
            .clicked();
        if clicked {
            action = TabBarAction::FindTab;
        }
        let title = rect
            .with_min_x(rect.left() + 15.0)
            .with_max_x(find.left() - 2.0);
        paint_header_title(ui, title);
    }
    let (icon, label) = if compact || overlay {
        (SettingsIcon::ChevronRight, t!("context_menu.expand"))
    } else {
        (SettingsIcon::ChevronLeft, t!("context_menu.collapse"))
    };
    let button = ui.interact(
        toggle,
        egui::Id::new("vertical_tabs_toggle"),
        Sense::click(),
    );
    let color = paint_row(ui, &button, false, false);
    for x in [-3.0, 3.0] {
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            toggle.center() + vec2(x, 0.0),
            15.0,
            color,
        );
    }
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), &label)
    });
    if button.on_hover_text(label).clicked() {
        action = TabBarAction::ToggleCompact;
    }
    action
}

fn new_tab(ui: &mut egui::Ui, compact: bool, dragging: bool) -> TabBarAction {
    let empty = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    let (rect, button) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let drop = dragging && ui.rect_contains_pointer(empty.union(rect));
    let color = paint_row(ui, &button, false, drop);
    let center = if compact {
        rect.center()
    } else {
        rect.left_center() + vec2(16.0, 0.0)
    };
    let stroke = egui::Stroke::new(1.4, color);
    ui.painter()
        .hline(center.x - 5.0..=center.x + 5.0, center.y, stroke);
    ui.painter()
        .vline(center.x, center.y - 5.0..=center.y + 5.0, stroke);
    let text = t!("settings.shortcut_new_tab");
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), &text)
    });
    if compact {
        button.clone().on_hover_text(text);
    } else {
        tab_content::label(ui, rect.with_min_x(center.x + 14.0), &text, color);
    }
    let mut action = TabBarAction::None;
    if drop && ui.input(|i| i.pointer.primary_released()) {
        action = TabBarAction::OpenDraggedFolders;
    } else if !dragging && button.clicked() {
        action = TabBarAction::NewTab;
    }
    if compact && !dragging {
        button.context_menu(|ui| {
            if ui.button(t!("tabs.find")).clicked() {
                action = TabBarAction::FindTab;
                ui.close();
            }
        });
    }
    action
}

pub(crate) fn render_vertical_tabs(
    parent: &mut egui::Ui,
    tabs: &mut MainTabs<'_>,
    compact: bool,
    overlay: bool,
) -> TabBarAction {
    let mut action = header(parent, compact, overlay);
    let margin = if compact { 5.0 } else { 7.0 };
    let area = parent
        .available_rect_before_wrap()
        .shrink2(vec2(margin, 0.0))
        .with_max_y(parent.max_rect().bottom() - 6.0);
    // The same ID keeps the scroll position when switching between a Panel and an Area.
    let mut ui = parent.new_child(
        egui::UiBuilder::new()
            .id(egui::Id::new("vertical_tab_contents"))
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    ui.shrink_clip_rect(parent.max_rect());
    ui.spacing_mut().item_spacing.y = GAP;
    let mode = if compact {
        Presentation::Compact
    } else {
        Presentation::Expanded
    };
    let key = ui.id().with("reveal_active");
    let signature = (
        tabs.manager.active().id,
        tabs.manager.active_tab,
        tabs.manager.tabs.len(),
        ui.available_height().to_bits(),
    );
    let reveal = ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<(usize, usize, usize, u32)>(key);
        data.insert_temp(key, signature);
        previous != Some(signature)
    });
    let clip = ui.available_rect_before_wrap();
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_allocated_width = 0.0;
    scroll.bar_width = 5.0;
    egui::ScrollArea::vertical()
        .id_salt("main_tabs")
        .scroll_source(
            egui::scroll_area::ScrollSource::SCROLL_BAR
                | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
        )
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .animated(false)
        .show(&mut ui, |ui| {
            ui.shrink_clip_rect(clip);
            let backgrounds = TabBackgrounds::main(ui);
            let row = tabs_renderer::render_tabs(
                ui,
                tabs,
                mode,
                vec2(ui.available_width(), ROW),
                reveal,
                &backgrounds,
            );
            if !matches!(row, TabBarAction::None) {
                action = row;
            }
            let new = new_tab(ui, compact, tabs.dragging_items);
            if !matches!(new, TabBarAction::None) {
                action = new;
            }
        });
    action
}

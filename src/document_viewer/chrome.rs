use eframe::egui;
use rust_i18n::t;

use super::virtual_layout::PageLayout;
use super::PageInput;
use crate::ui::components::settings_ui::{tool_separator, SettingsIcon, ToolButton};
use crate::ui::theme;

const LABEL_PADDING: f32 = 4.0;
const ITEM_SPACING: f32 = 2.0;
const GROUP_SPACING: f32 = 6.0;

pub(crate) fn toolbar(
    root_ui: &mut egui::Ui,
    id: &'static str,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let colors = theme::settings_colors(root_ui.ctx());
    let frame = egui::Frame::new()
        .fill(theme::effects::bar(root_ui.ctx(), colors.card))
        .inner_margin(egui::Margin::symmetric(8, 4));
    egui::Panel::top(id).frame(frame).show(root_ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ITEM_SPACING;
            contents(ui);
        });
        let rect = ui.max_rect();
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() + 4.0,
            egui::Stroke::new(1.0, colors.card_border),
        );
    });
}

pub(crate) fn group_separator(ui: &mut egui::Ui) {
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
    tool_separator(ui);
    ui.add_space(GROUP_SPACING - ITEM_SPACING);
}

pub(crate) fn group_separator_width() -> f32 {
    2.0 * (GROUP_SPACING - ITEM_SPACING) + 1.0
}

pub(crate) fn sidebar_toggle(ui: &mut egui::Ui, visible: &mut bool) {
    let tooltip = if *visible {
        t!("pdfviewer.sidebar_hide")
    } else {
        t!("pdfviewer.sidebar_show")
    };
    if ToolButton::new(SettingsIcon::Sidebar, &tooltip)
        .selected(*visible)
        .show(ui)
        .clicked()
    {
        *visible = !*visible;
    }
}

pub(crate) enum PageNavigation {
    First,
    Previous,
    Input(usize),
    Next,
    Last,
}

pub(crate) fn navigation(
    ui: &mut egui::Ui,
    total: usize,
    current: usize,
    has_next: bool,
    page_input: &mut PageInput,
) -> Option<PageNavigation> {
    let mut action = None;
    if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.first_page"))
        .doubled()
        .enabled(current > 0)
        .show(ui)
        .clicked()
    {
        action = Some(PageNavigation::First);
    }
    if ToolButton::new(SettingsIcon::ChevronLeft, &t!("pdfviewer.previous_page"))
        .enabled(current > 0)
        .show(ui)
        .clicked()
    {
        action = Some(PageNavigation::Previous);
    }

    ui.add_space(GROUP_SPACING - ITEM_SPACING);
    let input = page_input
        .show(ui, total, current)
        .map(PageNavigation::Input);

    let colors = theme::settings_colors(ui.ctx());
    ui.add_space(LABEL_PADDING);
    ui.add(
        egui::Label::new(egui::RichText::new(format!("/ {total}")).color(colors.secondary))
            .selectable(false),
    );
    ui.add_space(GROUP_SPACING - ITEM_SPACING);

    if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.next_page"))
        .enabled(has_next)
        .show(ui)
        .clicked()
    {
        action = Some(PageNavigation::Next);
    }
    if ToolButton::new(SettingsIcon::ChevronRight, &t!("pdfviewer.last_page"))
        .doubled()
        .enabled(current + 1 < total)
        .show(ui)
        .clicked()
    {
        action = Some(PageNavigation::Last);
    }
    action.or(input)
}

pub(crate) fn layout_group(ui: &mut egui::Ui, current: PageLayout) -> Option<PageLayout> {
    let single = t!("pdfviewer.view_single");
    let two = t!("pdfviewer.view_two_page");
    let cover = t!("pdfviewer.view_two_page_cover");
    let cover_label = t!("pdfviewer.view_cover_label");
    let mut selected = None;
    for (layout, icon, tooltip, label) in [
        (PageLayout::OnePage, SettingsIcon::File, &single, None),
        (PageLayout::TwoPage, SettingsIcon::DualPanel, &two, None),
        (
            PageLayout::TwoPageWithCover,
            SettingsIcon::DualPanel,
            &cover,
            Some(&cover_label),
        ),
    ] {
        let mut button = ToolButton::new(icon, tooltip).selected(current == layout);
        if let Some(label) = label {
            button = button.label(label);
        }
        if button.show(ui).clicked() {
            selected = Some(layout);
        }
    }
    selected
}

pub(crate) fn status_bar(
    root_ui: &mut egui::Ui,
    id: &'static str,
    contents: impl FnOnce(&mut egui::Ui),
) {
    status_bar_with_margins(root_ui, id, 14, 10, contents);
}

pub(crate) fn status_bar_with_margins(
    root_ui: &mut egui::Ui,
    id: &'static str,
    left: i8,
    right: i8,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let colors = theme::settings_colors(root_ui.ctx());
    let frame = egui::Frame::new()
        .fill(theme::effects::bar(root_ui.ctx(), colors.sidebar))
        .inner_margin(egui::Margin {
            left,
            right,
            top: 2,
            bottom: 2,
        });
    egui::Panel::bottom(id).frame(frame).show(root_ui, |ui| {
        let rect = ui.max_rect();
        ui.painter().hline(
            rect.x_range(),
            rect.top() - 2.0,
            egui::Stroke::new(1.0, colors.card_border),
        );
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                contents(ui);
            });
        });
    });
}

pub(crate) fn zoom_percentage(ui: &mut egui::Ui, zoom: f32) {
    let colors = theme::settings_colors(ui.ctx());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let widest = ui
        .painter()
        .layout_no_wrap("888%".to_owned(), font.clone(), colors.text)
        .size()
        .x;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(widest, ui.available_height().max(24.0)),
        egui::Sense::hover(),
    );
    ui.painter().text(
        rect.right_center(),
        egui::Align2::RIGHT_CENTER,
        format!("{:.0}%", (zoom * 100.0).round()),
        font,
        colors.text,
    );
    ui.add_space(4.0);
}

pub(crate) fn zoom_slider(ui: &mut egui::Ui, zoom: &mut f32, min: f32, max: f32) -> egui::Response {
    let width = (ui.available_width() * 0.15).clamp(80.0, 140.0);
    zoom_slider_control(
        ui,
        egui::Slider::new(zoom, min..=max).logarithmic(true),
        width,
    )
}

pub(crate) fn zoom_slider_control(
    ui: &mut egui::Ui,
    slider: egui::Slider<'_>,
    width: f32,
) -> egui::Response {
    ui.spacing_mut().slider_width = width;
    ui.add(slider.show_value(false).trailing_fill(true))
        .on_hover_text(t!("pdfviewer.current_zoom"))
}

pub(crate) fn search_panel(
    ctx: &egui::Context,
    id: &'static str,
    reading_area: egui::Rect,
    visible_match: Option<egui::Rect>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let colors = theme::settings_colors(ctx);
    let frame = egui::Frame::new()
        .fill(theme::effects::overlay(ctx, colors.card))
        .stroke(egui::Stroke::new(1.0, colors.card_border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(40),
        });
    let id = egui::Id::new(id);
    let bounds = reading_area.shrink(10.0);
    let previous_size = ctx
        .memory(|memory| memory.area_rect(id))
        .map(|rect| rect.size());
    let anchor = search_panel_anchor(bounds, previous_size.zip(visible_match));
    let panel = egui::Area::new(id)
        .constrain_to(bounds)
        .anchor(anchor, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ITEM_SPACING;
                    contents(ui);
                });
            });
        });
    if search_panel_anchor(
        bounds,
        visible_match.map(|rect| (panel.response.rect.size(), rect)),
    ) != anchor
    {
        ctx.request_repaint();
    }
}

fn search_panel_anchor(
    bounds: egui::Rect,
    size_and_match: Option<(egui::Vec2, egui::Rect)>,
) -> egui::Align2 {
    let Some((size, visible_match)) = size_and_match else {
        return egui::Align2::RIGHT_TOP;
    };
    [
        egui::Align2::RIGHT_TOP,
        egui::Align2::RIGHT_BOTTOM,
        egui::Align2::LEFT_TOP,
        egui::Align2::LEFT_BOTTOM,
    ]
    .into_iter()
    .find(|anchor| {
        !anchor
            .align_size_within_rect(size, bounds)
            .intersect(visible_match)
            .is_positive()
    })
    .unwrap_or(egui::Align2::RIGHT_TOP)
}

pub(crate) fn paint_placeholder(
    painter: &egui::Painter,
    rect: egui::Rect,
    page: usize,
    dark_mode: bool,
) {
    let (bg, text) = if dark_mode {
        (egui::Color32::from_gray(40), egui::Color32::from_gray(140))
    } else {
        (egui::Color32::from_gray(220), egui::Color32::from_gray(100))
    };
    let bg = theme::palette::surface(painter.ctx(), bg);
    painter.rect_filled(rect, 0.0, bg);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        t!("pdfviewer.page", page = page + 1).to_string(),
        egui::FontId::proportional(18.0),
        text,
    );
}

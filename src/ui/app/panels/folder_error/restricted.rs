//! Access-denied content lives inside the file pane's existing clip and ID scope.
use crate::infrastructure::windows::folder_access::AccessError;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon as Icon, StatusVisual};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, pos2, vec2, Align, Color32, Rect, Sense, Ui, Vec2};
use rust_i18n::t;
use std::sync::Arc;

mod actions;
#[cfg(test)]
mod tests;

const MAX_WIDTH: f32 = 530.0;
const TILE: f32 = 56.0;
const ICON: f32 = theme::ICON_SIZE_SM;
const GAP: f32 = theme::PADDING_MD;
const ROW_GAP: f32 = theme::PADDING_LG;
const SECTION: f32 = theme::PADDING_XL;
const PATH_PADDING: f32 = 10.0;

#[derive(Clone, Copy)]
pub(super) struct State<'a> {
    pub path: &'a str,
    pub verified: bool,
    pub can_go_back: bool,
    pub pending: bool,
    pub status: Option<AccessError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Action {
    Back,
    Grant,
}

pub(super) fn show(ui: &mut Ui, generation: usize, state: State<'_>) -> Option<Action> {
    // A press or keyboard focus on one folder must not carry over to another.
    let target = ui.id().with(("restricted_folder", generation, state.path));
    egui::ScrollArea::vertical()
        .id_salt(target)
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show_viewport(ui, |ui, viewport| {
            let width = (ui.available_width() - 2.0 * theme::PADDING_LG).clamp(1.0, MAX_WIDTH);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let column = egui::UiBuilder::new()
                .id_salt(target)
                .layout(egui::Layout::top_down(Align::Center));
            ui.scope_builder(column, |ui| content(ui, width, viewport.height(), state))
                .inner
        })
        .inner
}

fn content(ui: &mut Ui, width: f32, height: f32, state: State<'_>) -> Option<Action> {
    let colors = theme::settings_colors(ui.ctx());
    let title = centered(
        ui,
        &t!("panels.folder_access_denied"),
        21.0,
        ui.visuals().strong_text_color(),
        width,
    );
    let secondary = colors.secondary.lerp_to_gamma(colors.text, 0.35);
    let reason = centered(
        ui,
        &t!("panels.folder_access_reason"),
        14.0,
        secondary,
        width,
    );
    let path = Row::new(
        ui,
        state.path,
        width - 2.0 * PATH_PADDING,
        14.0,
        colors.text,
        Some(StatusVisual::Icon(Icon::Folder)),
    );
    let chip_size = vec2(path.width(), path.height()) + Vec2::splat(2.0 * PATH_PADDING);
    let padding = (width * 0.05).clamp(6.0, SECTION);
    let warning = warning_rows(ui, width - 2.0 * padding, colors);
    let warning_height = warning.iter().map(Row::height).sum::<f32>()
        + (warning.len() - 1) as f32 * ROW_GAP
        + padding * 2.0;
    let actions = actions::Buttons::new(ui, width, colors);
    let explanation = if state.verified {
        t!("panels.folder_access_explanation")
    } else {
        t!("panels.folder_access_unverified")
    };
    let note = Row::new(
        ui,
        &explanation,
        width,
        13.0,
        secondary,
        Some(StatusVisual::Icon(Icon::Info)),
    );
    let status = status_row(ui, state, width, colors);

    // Measure the actual wrapped lines once. The same galleys are used for painting.
    let header_height = TILE + ROW_GAP + title.size().y + GAP + reason.size().y + GAP + chip_size.y;
    let footer_height = actions.height()
        + SECTION
        + note.height()
        + status.as_ref().map_or(0.0, |row| row.height() + GAP);
    let total = header_height + SECTION + warning_height + SECTION + footer_height;
    ui.add_space(((height - total) * 0.5).max(theme::PADDING_LG));
    protected_folder(ui, colors);
    ui.add_space(ROW_GAP);
    ui.label(title);
    ui.add_space(GAP);
    ui.label(reason);
    ui.add_space(GAP);

    let (chip, _) = ui.allocate_exact_size(chip_size, Sense::hover());
    ui.painter()
        .rect_filled(chip, 8.0, theme::palette::raised(ui.ctx(), colors.content));
    path.show(
        ui,
        chip.min + Vec2::splat(PATH_PADDING),
        colors.secondary,
        true,
    );

    ui.add_space(SECTION);
    let (card, _) = ui.allocate_exact_size(vec2(width, warning_height), Sense::hover());
    ui.painter().rect(
        card,
        9.0,
        colors.warning.gamma_multiply(0.075),
        (1.0, colors.warning.gamma_multiply(0.36)),
        egui::StrokeKind::Inside,
    );
    let mut origin = card.min + Vec2::splat(padding);
    for row in warning {
        let advance = row.height() + ROW_GAP;
        row.show(ui, origin, colors.warning, false);
        origin.y += advance;
    }
    ui.add_space(SECTION);
    let action = actions.show(ui, state, colors);
    ui.add_space(SECTION);
    if let Some(row) = status {
        row.centered(ui);
        ui.add_space(GAP);
    }
    note.centered(ui);
    ui.add_space(theme::PADDING_LG);
    action
}

fn protected_folder(ui: &mut Ui, colors: SettingsColors) {
    let (tile, _) = ui.allocate_exact_size(Vec2::splat(TILE), Sense::hover());
    if !ui.is_rect_visible(tile) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        tile,
        15.0,
        colors.icon_tile,
        (1.0, colors.warning.gamma_multiply(0.25)),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        painter,
        Icon::Folder,
        tile.center() - vec2(1.0, 1.0),
        33.0,
        colors.warning,
    );
    let lock = tile.center() + vec2(9.0, 7.0);
    painter.rect_filled(
        Rect::from_center_size(lock, Vec2::splat(17.0)),
        5.0,
        colors.icon_tile,
    );
    paint_icon(painter, Icon::Lock, lock, 17.0, colors.warning);
}

fn centered(ui: &Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size),
        color,
        width,
    );
    job.halign = Align::Center;
    ui.painter().layout_job(job)
}

fn warning_rows(ui: &Ui, width: f32, colors: SettingsColors) -> [Row; 5] {
    [
        (
            t!("panels.folder_access_warning_title"),
            Some(Icon::Lock),
            16.0,
            colors.warning,
        ),
        (t!("panels.folder_access_warning"), None, 14.0, colors.text),
        (
            t!("panels.folder_access_contents"),
            Some(Icon::Document),
            14.0,
            colors.text,
        ),
        (
            t!("panels.folder_access_programs"),
            Some(Icon::Application),
            14.0,
            colors.text,
        ),
        (
            t!("panels.folder_access_risk"),
            Some(Icon::Warning),
            14.0,
            colors.text,
        ),
    ]
    .map(|(text, icon, size, color)| {
        Row::new(ui, &text, width, size, color, icon.map(StatusVisual::Icon))
    })
}

fn status_row(ui: &Ui, state: State<'_>, width: f32, colors: SettingsColors) -> Option<Row> {
    let (text, color, visual) = match (state.pending, state.status) {
        (true, _) => (
            t!("panels.folder_access_pending"),
            colors.text,
            StatusVisual::Spinner,
        ),
        (_, Some(AccessError::Cancelled)) => (
            t!("panels.folder_access_cancelled"),
            colors.text,
            StatusVisual::Icon(Icon::Info),
        ),
        (_, Some(AccessError::Failed(code))) => (
            t!("panels.folder_access_failed", code = code),
            colors.error,
            StatusVisual::Icon(Icon::Warning),
        ),
        (_, None) => return None,
    };
    Some(Row::new(ui, &text, width, 13.0, color, Some(visual)))
}

/// The icon stays beside the first line, including for long paths and translations.
struct Row {
    visual: Option<StatusVisual>,
    text: Arc<egui::Galley>,
    color: Color32,
}

impl Row {
    fn new(
        ui: &Ui,
        text: &str,
        width: f32,
        size: f32,
        color: Color32,
        visual: Option<StatusVisual>,
    ) -> Self {
        let indent = if visual.is_some() { ICON + GAP } else { 0.0 };
        let text = ui.painter().layout(
            text.to_owned(),
            egui::FontId::proportional(size),
            color,
            (width - indent).max(1.0),
        );
        Self {
            visual,
            text,
            color,
        }
    }

    fn height(&self) -> f32 {
        self.text.size().y.max(ICON)
    }

    fn width(&self) -> f32 {
        self.text.size().x
            + if self.visual.is_some() {
                ICON + GAP
            } else {
                0.0
            }
    }

    fn centered(self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(self.width(), self.height()), Sense::hover());
        let tint = self.color;
        self.show(ui, rect.min, tint, false);
    }

    fn show(self, ui: &mut Ui, mut origin: egui::Pos2, tint: Color32, selectable: bool) {
        if let Some(visual) = self.visual {
            let first = self
                .text
                .rows
                .first()
                .map_or(ICON, |row| row.height().max(ICON));
            let center = pos2(origin.x + ICON / 2.0, origin.y + first / 2.0);
            let icon_rect = Rect::from_center_size(center, Vec2::splat(ICON));
            if ui.is_rect_visible(icon_rect) {
                match visual {
                    StatusVisual::Icon(icon) => paint_icon(ui.painter(), icon, center, ICON, tint),
                    StatusVisual::Spinner => {
                        egui::Spinner::new().color(tint).paint_at(ui, icon_rect)
                    }
                }
            }
            origin.x += ICON + GAP;
        }
        let rect = Rect::from_min_size(origin, self.text.size());
        ui.place(rect, egui::Label::new(self.text).selectable(selectable));
    }
}

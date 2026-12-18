//! Item header: icon square, name, location and the item's own actions, with
//! a rule under it that separates it from the rest of the panel.

use super::style::{self, BLOCK_GAP, CAPTION_SIZE, HEADER_ICON_SIZE, HEADER_TILE_SIZE, NAME_SIZE};
use crate::ui::components::breadcrumb::{breadcrumb_segments_for_path, render_breadcrumb_trail};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon, ToolButton};
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;

/// Longest name shown before it is cut with an ellipsis (full name on hover).
const NAME_MAX_ROWS: usize = 3;
const COLUMN_GAP: f32 = 12.0;
const BUTTON_GAP: f32 = 4.0;
/// Share of the icon square taken by an item's own icon.
const TEXTURE_SHARE: f32 = 0.7;
const VIEWER_BADGE_SIZE: f32 = 16.0;

pub(crate) enum Subtitle {
    None,
    Text(String),
    /// Clickable trail of the folder that holds the item.
    Location(PathBuf),
}

/// Built-in viewer opened by clicking the icon when the panel shows no preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Viewer {
    Pdf,
    Docx,
    Xlsx,
    Image,
    Text,
}

impl Viewer {
    fn open(self, path: PathBuf) {
        match self {
            Self::Pdf => crate::pdf_viewer::open_pdf_viewer(path),
            Self::Docx => crate::docx_viewer::open_docx_viewer(path),
            Self::Xlsx => crate::xlsx_viewer::open_xlsx_viewer(path),
            Self::Image => crate::image_viewer::open_image_viewer(path),
            Self::Text => crate::text_viewer::open_text_viewer(path),
        }
    }
}

pub(crate) struct Button {
    pub icon: SettingsIcon,
    pub tooltip: String,
    pub action: PreviewPanelAction,
}

pub(crate) struct Header {
    pub path: PathBuf,
    /// The item's own icon (shell, icon pack, drive or computer).
    pub texture: Option<egui::TextureHandle>,
    /// Drawn while `texture` is not available.
    pub symbol: SettingsIcon,
    /// Set for a tag view: the tag's icon, in its colour, replaces the item's.
    pub tag_color: Option<Color32>,
    pub viewer: Option<Viewer>,
    pub title: String,
    pub subtitle: Subtitle,
    pub buttons: Vec<Button>,
}

pub(crate) fn render(ui: &mut egui::Ui, header: Header) -> Option<PreviewPanelAction> {
    let Header {
        path,
        texture,
        symbol,
        tag_color,
        viewer,
        title,
        subtitle,
        buttons,
    } = header;
    let mut action = None;
    let buttons_width = if buttons.is_empty() {
        0.0
    } else {
        buttons.len() as f32 * (ToolButton::ICON_BUTTON_WIDTH + BUTTON_GAP) - BUTTON_GAP
            + COLUMN_GAP
    };

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = COLUMN_GAP;
        let tile = icon_tile(ui, texture.as_ref(), symbol, tag_color, viewer.is_some());
        if let Some(viewer) = viewer {
            if tile.clicked() {
                viewer.open(path.clone());
            }
        }

        let text_width = (ui.available_width() - buttons_width).max(40.0);
        ui.allocate_ui_with_layout(
            egui::vec2(text_width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(text_width);
                ui.spacing_mut().item_spacing.y = 2.0;
                let name = name_galley(ui, &title, text_width);
                if matches!(subtitle, Subtitle::None) {
                    // A lone name is centred on the icon square.
                    ui.add_space(((HEADER_TILE_SIZE - name.size().y) / 2.0).max(0.0));
                }
                let elided = name.elided;
                let response = ui.add(egui::Label::new(name));
                if elided {
                    response.on_hover_text(&title);
                }
                if let Some(target) = render_subtitle(ui, &subtitle) {
                    action = Some(PreviewPanelAction::NavigateTo(target));
                }
            },
        );

        if !buttons.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = BUTTON_GAP;
                for button in buttons {
                    if ToolButton::new(button.icon, &button.tooltip)
                        .show(ui)
                        .clicked()
                    {
                        action = Some(button.action);
                    }
                }
            });
        }
    });

    ui.add_space(BLOCK_GAP);
    style::divider(ui);
    action
}

fn name_galley(ui: &egui::Ui, name: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    let color = style::colors(ui.ctx()).text;
    let mut job = egui::text::LayoutJob::single_section(
        name.to_owned(),
        egui::TextFormat {
            font_id: egui::FontId::new(NAME_SIZE, egui::FontFamily::Proportional),
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: NAME_MAX_ROWS,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

fn render_subtitle(ui: &mut egui::Ui, subtitle: &Subtitle) -> Option<PathBuf> {
    match subtitle {
        Subtitle::None => None,
        Subtitle::Text(text) => {
            let color = style::colors(ui.ctx()).secondary;
            ui.add(egui::Label::new(RichText::new(text).size(CAPTION_SIZE).color(color)).wrap());
            None
        }
        Subtitle::Location(folder) => {
            let segments = breadcrumb_segments_for_path(folder);
            if segments.is_empty() {
                return None;
            }
            render_breadcrumb_trail(ui, &segments).map(PathBuf::from)
        }
    }
}

fn icon_tile(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    symbol: SettingsIcon,
    tag_color: Option<Color32>,
    opens_viewer: bool,
) -> egui::Response {
    let sense = if opens_viewer {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(HEADER_TILE_SIZE), sense);
    let response = if opens_viewer {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let colors = style::colors(ui.ctx());
    let painter = ui.painter();
    let hovered = opens_viewer && response.hovered();
    if hovered {
        painter.rect(
            rect,
            style::RADIUS,
            colors.hover,
            egui::Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    } else {
        painter.rect_filled(rect, style::RADIUS, colors.tile);
    }
    match (tag_color, texture) {
        // A tag view shows the tag itself, as large as an item's own icon.
        (Some(color), _) => crate::ui::tag_icon::paint_filled(
            painter,
            rect.center(),
            HEADER_TILE_SIZE * TEXTURE_SHARE,
            color,
        ),
        (None, Some(texture)) => paint_texture_fit(
            painter,
            texture,
            egui::Rect::from_center_size(
                rect.center(),
                egui::Vec2::splat(HEADER_TILE_SIZE * TEXTURE_SHARE),
            ),
        ),
        (None, None) => paint_icon(
            painter,
            symbol,
            rect.center(),
            HEADER_ICON_SIZE,
            colors.text,
        ),
    }
    if hovered {
        // Magnifier badge: the icon opens the file in its viewer.
        let center = rect.right_bottom() - egui::Vec2::splat(VIEWER_BADGE_SIZE / 2.0 - 2.0);
        painter.circle_filled(center, VIEWER_BADGE_SIZE / 2.0, colors.accent);
        paint_icon(
            painter,
            SettingsIcon::Search,
            center,
            VIEWER_BADGE_SIZE * 0.6,
            crate::ui::theme::accent_text_color(ui.ctx()),
        );
    }
    response
}

/// Paints `texture` centred in `area`, keeping its aspect ratio.
pub(crate) fn paint_texture_fit(
    painter: &egui::Painter,
    texture: &egui::TextureHandle,
    area: egui::Rect,
) {
    let size = texture.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (area.width() / size.x).min(area.height() / size.y);
    let rect = egui::Rect::from_center_size(area.center(), size * scale);
    painter.image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(title: &str, subtitle: Subtitle, buttons: Vec<Button>) -> Header {
        Header {
            path: PathBuf::from("file.txt"),
            texture: None,
            symbol: SettingsIcon::File,
            tag_color: None,
            viewer: None,
            title: title.into(),
            subtitle,
            buttons,
        }
    }

    fn run(width: f32, add: impl FnMut(&mut egui::Ui)) {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut add = add;
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            },
            |ui| add(ui),
        );
    }

    #[test]
    fn long_names_stay_inside_the_panel_and_leave_room_for_actions() {
        let long_name = "word ".repeat(80);
        run(260.0, |ui| {
            let right = ui.max_rect().right();
            let action = render(
                ui,
                header(
                    &long_name,
                    Subtitle::Text("C:".into()),
                    vec![Button {
                        icon: SettingsIcon::DiskAnalysis,
                        tooltip: "Analyze".into(),
                        action: PreviewPanelAction::AnalyzeDrive('C'),
                    }],
                ),
            );
            assert!(action.is_none());
            assert!(ui.min_rect().right() <= right + 0.5);
            // Three name rows, the location and the rule: far less than the
            // eighty words would need unwrapped.
            assert!(ui.min_rect().height() < 140.0, "{}", ui.min_rect().height());
        });
    }

    #[test]
    fn names_without_spaces_are_cut_rather_than_overflowing() {
        run(260.0, |ui| {
            let right = ui.max_rect().right();
            let _ = render(ui, header(&"x".repeat(400), Subtitle::None, Vec::new()));
            assert!(ui.min_rect().right() <= right + 0.5);
        });
    }
}

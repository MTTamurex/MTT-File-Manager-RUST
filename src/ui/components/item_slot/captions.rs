use super::layout::{GridLayout, NAME_FONT};
use super::{display_name_for_item, FileEntry};
use eframe::egui::{self, Rect};

pub(super) fn render(
    ui: &mut egui::Ui,
    item: &FileEntry,
    layout: GridLayout,
    name: Rect,
    renaming: bool,
    size_label: Option<&str>,
) {
    let show_name = !renaming && ui.is_rect_visible(name);
    if !renaming && !show_name {
        // Preserve the label's layout and auto ID without shaping clipped text.
        ui.advance_cursor_after_rect(name);
    }
    let size = size_label
        .map(|label| (label, layout.size_rect(name)))
        .filter(|(_, bounds)| ui.is_rect_visible(*bounds));
    if !show_name && size.is_none() {
        return;
    }

    let color = crate::ui::file_type_colors::name_color(
        ui.ctx(),
        item,
        crate::ui::theme::text_color(ui.ctx()),
    );
    if show_name {
        let text = egui::RichText::new(display_name_for_item(item).as_ref())
            .size(NAME_FONT)
            .color(color);
        ui.put(name, egui::Label::new(text).selectable(false).truncate());
    }
    if let Some((label, bounds)) = size {
        let size_color = if ui.visuals().dark_mode {
            ui.visuals().weak_text_color()
        } else {
            color
        };
        ui.painter().with_clip_rect(bounds).text(
            bounds.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(layout.size_font),
            size_color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::disk_analysis_model::FileCategory;
    use crate::app::navigation_state::ThemeMode;
    use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
    use crate::ui::{file_type_colors, theme};

    #[test]
    fn sizes_match_names_in_light_themes_and_keep_the_dark_theme_style() {
        let ctx = egui::Context::default();
        let mut colors = file_type_colors::FileTypeColors::load(Some("true"), None);
        colors.set_color(FileCategory::Video, [12, 48, 105]);
        file_type_colors::remember(&ctx, &colors);
        for mode in [
            ThemeMode::Light,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
            ThemeMode::Dark,
        ] {
            theme::apply_theme_visuals(&ctx, mode);
            for (name, folder) in [("folder", true), ("clip.mp4", false)] {
                let item = FileEntry::from_path(name.into(), folder);
                for layout in [
                    ThumbnailLayout::Normal,
                    ThumbnailLayout::Compact,
                    ThumbnailLayout::Maximum,
                    ThumbnailLayout::Gallery,
                    ThumbnailLayout::Square,
                ] {
                    let grid = GridPreferences {
                        layout,
                        show_file_sizes: true,
                        show_folder_sizes: true,
                        ..Default::default()
                    };
                    let output = ctx.run_ui(Default::default(), |ui| {
                        let layout = GridLayout::new(ui, 128.0, grid, false);
                        let card = Rect::from_min_size(egui::Pos2::ZERO, layout.item_size);
                        let inner = layout.content_rect(card);
                        let (_, name_rect) = if folder {
                            layout.folder(inner, false)
                        } else {
                            layout.file(inner)
                        };
                        render(ui, &item, layout, name_rect, false, Some("125.45 MB"));
                    });
                    let style = |label: &str| {
                        output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == label => {
                                    let format = &text.galley.job.sections[0].format;
                                    Some((format.font_id.clone(), format.color))
                                }
                                _ => None,
                            })
                            .unwrap()
                    };
                    let size = style("125.45 MB");
                    if mode.resolve_dark() {
                        assert_eq!(size.0, egui::FontId::proportional(10.0));
                        assert_eq!(size.1, ctx.global_style().visuals.weak_text_color());
                    } else {
                        assert_eq!(size, style(name));
                        let expected = if folder {
                            theme::text_color(&ctx)
                        } else {
                            egui::Color32::from_rgb(12, 48, 105)
                        };
                        assert_eq!(size.1, expected);
                    }
                }
            }
        }
    }
}

use crate::app::ImageViewerApp;
use crate::domain::folder_appearance::FolderPreviewStyle;
use crate::domain::grid_preferences::{GridPreferences, MediaBadge, ThumbnailLayout};
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let before = app.explorer_preferences.grid;
    let grid = &mut app.explorer_preferences.grid;
    controls(ui, grid, app.show_thumbnails, app.show_folder_previews);
    if *grid == before {
        return;
    }
    if grid.folder_style != before.folder_style {
        app.apply_folder_appearance(ui.ctx());
    }
    app.save_preferences();
    app.save_preferences_async();
    ui.ctx().request_repaint();
}

fn controls(ui: &mut egui::Ui, grid: &mut GridPreferences, thumbnails: bool, previews: bool) {
    Group::new(&t!("settings.grid_thumbnails")).show(ui, |card| {
        card.row(|ui| {
            SettingRow::new(&t!("settings.grid_media_badge"))
                .icon(SettingsIcon::Image)
                .enabled(thumbnails, &t!("settings.grid_requires_thumbnails"))
                .stacked(ui, |ui| {
                    choose(
                        ui,
                        &mut grid.media_badge,
                        [
                            (MediaBadge::Off, &t!("settings.grid_badge_off")),
                            (MediaBadge::Icon, &t!("settings.grid_badge_icon")),
                            (MediaBadge::Extension, &t!("settings.grid_badge_extension")),
                        ],
                    );
                });
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.folder_preview_style"))
                .icon(SettingsIcon::FolderFilled)
                .enabled(previews, &t!("settings.grid_requires_previews"))
                .stacked(ui, |ui| {
                    choose(
                        ui,
                        &mut grid.folder_style,
                        [
                            (
                                FolderPreviewStyle::Classic,
                                &t!("settings.folder_style_classic"),
                            ),
                            (FolderPreviewStyle::Open, &t!("settings.folder_style_open")),
                        ],
                    );
                });
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.grid_layout"))
                .icon(SettingsIcon::Grid)
                .description(&t!("settings.grid_layout_hint"))
                .stacked(ui, |ui| {
                    choose(
                        ui,
                        &mut grid.layout,
                        [
                            (ThumbnailLayout::Normal, &t!("settings.grid_density_normal")),
                            (
                                ThumbnailLayout::Compact,
                                &t!("settings.grid_density_compact"),
                            ),
                            (
                                ThumbnailLayout::Maximum,
                                &t!("settings.grid_density_maximum"),
                            ),
                            (ThumbnailLayout::Gallery, &t!("settings.grid_gallery")),
                            (ThumbnailLayout::Square, &t!("settings.grid_square")),
                        ],
                    );
                });
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.grid_folder_sizes"))
                .icon(SettingsIcon::Folder)
                .description(&t!("settings.grid_folder_sizes_hint"))
                .toggle(ui, &mut grid.show_folder_sizes);
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.grid_file_sizes"))
                .icon(SettingsIcon::File)
                .toggle(ui, &mut grid.show_file_sizes);
        });
    });
}

fn choose<T: Copy + Eq, const N: usize>(
    ui: &mut egui::Ui,
    current: &mut T,
    choices: [(T, &str); N],
) {
    let selected = choices
        .iter()
        .position(|(value, _)| value == current)
        .unwrap_or_default();
    let labels = choices.map(|(_, label)| label);
    let clicked = if ui.available_width() < 320.0 {
        settings_ui::choice_list(ui, &labels, selected)
    } else {
        settings_ui::adaptive_choice(ui, &labels, selected)
    };
    if let Some(index) = clicked {
        *current = choices[index].0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(
        ctx: &egui::Context,
        grid: &mut GridPreferences,
        width: f32,
        enabled: bool,
        label: &str,
    ) {
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(width);
                    controls(ui, grid, enabled, enabled);
                },
            )
        };
        let output = frame(Vec::new());
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    assert!(
                        text.pos.x + text.galley.size().x <= width,
                        "{label} at {width}"
                    );
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing grid choice: {label}"));
        for pressed in [true, false] {
            let _ = frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }

    #[test]
    fn narrow_and_wide_grid_controls_preserve_disabled_preview_choices() {
        for width in [320.0, 420.0, 640.0] {
            let ctx = settings_ui::context_with_icon_font();
            let mut grid = GridPreferences::default();
            click(
                &ctx,
                &mut grid,
                width,
                true,
                &t!("settings.grid_badge_extension"),
            );
            click(
                &ctx,
                &mut grid,
                width,
                true,
                &t!("settings.folder_style_open"),
            );
            click(
                &ctx,
                &mut grid,
                width,
                false,
                &t!("settings.grid_badge_off"),
            );
            click(
                &ctx,
                &mut grid,
                width,
                false,
                &t!("settings.folder_style_classic"),
            );
            for (layout, key) in [
                (ThumbnailLayout::Maximum, "settings.grid_density_maximum"),
                (ThumbnailLayout::Gallery, "settings.grid_gallery"),
                (ThumbnailLayout::Square, "settings.grid_square"),
                (ThumbnailLayout::Compact, "settings.grid_density_compact"),
                (ThumbnailLayout::Normal, "settings.grid_density_normal"),
            ] {
                click(&ctx, &mut grid, width, false, &t!(key));
                assert_eq!(grid.layout, layout);
            }
            assert_eq!(grid.media_badge, MediaBadge::Extension);
            assert_eq!(grid.folder_style, FolderPreviewStyle::Open);
        }
    }
}

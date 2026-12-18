use crate::domain::file_entry::FileEntry;
use crate::ui::preview_panel::actions::{preview_max_height, PreviewPanelAction};
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

fn draw_search_overlay(
    ui: &mut egui::Ui,
    media_rect: egui::Rect,
    svg_manager: &mut SvgIconManager,
) {
    let center_size = 48.0;
    let center_rect =
        egui::Rect::from_center_size(media_rect.center(), egui::vec2(center_size, center_size));

    ui.painter().rect_filled(
        center_rect,
        center_size / 2.0,
        egui::Color32::from_black_alpha(100),
    );

    if let Some(tex_lupa) = svg_manager.get_icon(ui.ctx(), "search", 96, [255, 255, 255, 255]) {
        ui.painter().image(
            tex_lupa.id(),
            center_rect.shrink(10.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        ui.painter().text(
            center_rect.center(),
            egui::Align2::CENTER_CENTER,
            "?",
            egui::FontId::proportional(24.0),
            egui::Color32::WHITE,
        );
    }
}

pub fn render_texture_with_overlay(
    ui: &mut egui::Ui,
    file: &FileEntry,
    tex: &egui::TextureHandle,
    svg_manager: &mut SvgIconManager,
) -> Option<PreviewPanelAction> {
    let max_preview_width = ui.available_width() - 16.0;
    let max_preview_height = preview_max_height(ui.ctx());
    let max_preview_size = egui::vec2(max_preview_width, max_preview_height);

    let image_resp = ui.add(
        egui::Image::new(tex)
            .max_size(max_preview_size)
            .shrink_to_fit(),
    );

    let extension = file.path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let is_pdf = extension.eq_ignore_ascii_case("pdf");
    let is_docx = crate::docx_viewer::is_docx_extension(extension);
    let is_xlsx = crate::xlsx_viewer::is_xlsx_extension(extension);
    let is_image = crate::infrastructure::windows::is_image_extension(extension);
    let preview_launch_allowed = !crate::domain::file_entry::is_path_inside_archive(&file.path);

    let media_rect = image_resp.rect;
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let is_hovered = hover_pos.is_some_and(|pos| media_rect.contains(pos));

    if preview_launch_allowed && is_hovered && (is_pdf || is_docx || is_xlsx || is_image) {
        draw_search_overlay(ui, media_rect, svg_manager);
    }

    // Area de clique = todo o thumbnail (PDF ou imagem)
    if preview_launch_allowed
        && is_pdf
        && ui
            .interact(
                media_rect,
                egui::Id::new("pdf_thumb_overlay"),
                egui::Sense::click(),
            )
            .clicked()
    {
        crate::pdf_viewer::open_pdf_viewer(file.path.clone());
    } else if preview_launch_allowed
        && is_image
        && ui
            .interact(
                media_rect,
                egui::Id::new("image_thumb_overlay"),
                egui::Sense::click(),
            )
            .clicked()
    {
        crate::image_viewer::open_image_viewer(file.path.clone());
    } else if preview_launch_allowed
        && is_docx
        && ui
            .interact(
                media_rect,
                egui::Id::new("docx_thumb_overlay"),
                egui::Sense::click(),
            )
            .clicked()
    {
        crate::docx_viewer::open_docx_viewer(file.path.clone());
    } else if preview_launch_allowed
        && is_xlsx
        && ui
            .interact(
                media_rect,
                egui::Id::new("xlsx_thumb_overlay"),
                egui::Sense::click(),
            )
            .clicked()
    {
        crate::xlsx_viewer::open_xlsx_viewer(file.path.clone());
    }

    None
}

pub(super) fn render_centered_preview(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(add_contents);
}

pub fn render_gif_preview(
    ui: &mut egui::Ui,
    file: &crate::domain::file_entry::FileEntry,
    gif_player: &mut crate::ui::components::media_preview::GifPlayer,
    fallback_texture: Option<&egui::TextureHandle>,
    svg_manager: &mut SvgIconManager,
) {
    gif_player.update(ui.ctx());
    if let Some(texture) = gif_player.texture() {
        let max_preview_width = (ui.available_width() - 16.0).max(0.0);
        let max_preview_height = preview_max_height(ui.ctx());
        let max_preview_size = egui::vec2(max_preview_width, max_preview_height);

        let image_resp = ui.add(
            egui::Image::new(texture).fit_to_exact_size(gif_player.display_size(max_preview_size)),
        );

        let media_rect = image_resp.rect;
        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        let is_hovered = hover_pos.is_some_and(|pos| media_rect.contains(pos));
        let preview_launch_allowed = !crate::domain::file_entry::is_path_inside_archive(&file.path);

        if preview_launch_allowed && is_hovered {
            draw_search_overlay(ui, media_rect, svg_manager);
        }

        if preview_launch_allowed
            && ui
                .interact(
                    media_rect,
                    egui::Id::new("gif_thumb_overlay"),
                    egui::Sense::click(),
                )
                .clicked()
        {
            crate::image_viewer::open_image_viewer(file.path.clone());
        }
    } else if let Some(texture) = fallback_texture {
        let _ = render_texture_with_overlay(ui, file, texture, svg_manager);
    } else {
        let reserve = egui::vec2(
            (ui.available_width() - 16.0).max(0.0),
            preview_max_height(ui.ctx()),
        );
        ui.allocate_response(reserve, egui::Sense::hover());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_preview_layout_centers_media_in_the_available_width() {
        let context = egui::Context::default();
        let mut media_rect = None;
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
        let _ = context.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                render_centered_preview(ui, |ui| {
                    media_rect = Some(
                        ui.allocate_response(egui::vec2(80.0, 40.0), egui::Sense::hover())
                            .rect,
                    );
                });
            },
        );

        let media_rect = media_rect.expect("centered preview should allocate media");
        assert!((media_rect.center().x - viewport.center().x).abs() < 0.1);
    }
}

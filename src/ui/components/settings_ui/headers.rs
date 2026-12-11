use super::style::{PAGE_DESCRIPTION_SIZE, PAGE_TITLE_SIZE, SPACE_XL, SPACE_XS};
use crate::ui::theme;
use eframe::egui::{self, RichText};

/// Page title and the one-line purpose of the page.
pub fn section_header(ui: &mut egui::Ui, title: &str, description: &str) {
    let colors = theme::settings_colors(ui.ctx());
    ui.label(
        RichText::new(title)
            .size(PAGE_TITLE_SIZE)
            .strong()
            .color(colors.text),
    );
    ui.add_space(SPACE_XS);
    ui.label(
        RichText::new(description)
            .size(PAGE_DESCRIPTION_SIZE)
            .color(colors.secondary),
    );
    ui.add_space(SPACE_XL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_header_title_is_larger_than_its_description() {
        let ctx = egui::Context::default();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            section_header(ui, "Page title", "Page description");
        });
        let text_sizes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.job.text.as_str(),
                    text.galley.job.sections[0].format.font_id.size,
                )),
                _ => None,
            })
            .collect();
        assert!(text_sizes.contains(&("Page title", PAGE_TITLE_SIZE)));
        assert!(text_sizes.contains(&("Page description", PAGE_DESCRIPTION_SIZE)));
    }
}

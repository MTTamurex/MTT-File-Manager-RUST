//! List numbers and footnote names can exceed the backend's four-space slot.
use egui::{Sense, TextStyle, Ui};

pub(crate) fn show(ui: &mut Ui, label: impl std::fmt::Display, style: TextStyle) {
    let color = ui.visuals().strong_text_color();
    let galley = ui
        .painter()
        .layout_no_wrap(format!("{label}."), style.resolve(ui.style()), color);
    let body = TextStyle::Body.resolve(ui.style());
    let space = ui.fonts_mut(|fonts| fonts.glyph_width(&body, ' '));
    let minimum = egui::vec2(4.0 * space, ui.text_style_height(&TextStyle::Body));
    let (rect, _) = ui.allocate_exact_size(galley.size().max(minimum), Sense::hover());
    let pos = rect.right_top() - egui::vec2(galley.size().x, 0.0);
    ui.painter().galley(pos, galley, color);
}

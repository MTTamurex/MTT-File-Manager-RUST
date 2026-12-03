//! Dropping dragged file-view items onto Quick Access folders, in the
//! vertical sidebar section and in the horizontal bar.

use eframe::egui::{self, Color32, Pos2, Rect};

/// Band at a row's top and bottom edges where a dragged folder is pinned to
/// Quick Access instead of being dropped into the row's folder.
const PIN_EDGE: f32 = 7.0;
/// The same band at a bar chip's left and right edges.
const CHIP_PIN_EDGE: f32 = 12.0;

/// Whether releasing at `pointer` over `row` drops the dragged items into the
/// row's folder. Files always drop into it; a dragged folder released near the
/// row's edges is pinned between the rows instead, as in File Explorer.
pub(crate) fn drops_into(row: Rect, pointer: Pos2, folder_drag: bool) -> bool {
    row.contains(pointer)
        && (!folder_drag || row.shrink2(egui::vec2(0.0, PIN_EDGE)).contains(pointer))
}

/// [`drops_into`] for a chip of the horizontal Quick Access bar, where folders
/// are pinned between the chips.
pub(crate) fn drops_into_chip(chip: Rect, pointer: Pos2, folder_drag: bool) -> bool {
    chip.contains(pointer)
        && (!folder_drag
            || chip
                .shrink2(egui::vec2(CHIP_PIN_EDGE, 0.0))
                .contains(pointer))
}

/// The drop-target outline used by the folder tree.
pub(crate) fn paint_target(ui: &egui::Ui, row: Rect) {
    ui.painter().rect_stroke(
        row,
        0.0,
        egui::Stroke::new(2.0, Color32::from_rgb(24, 122, 255)),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Rect {
        Rect::from_min_size(Pos2::new(0.0, 100.0), egui::vec2(200.0, 28.0))
    }

    #[test]
    fn files_drop_anywhere_on_the_row() {
        assert!(drops_into(row(), Pos2::new(50.0, 101.0), false));
        assert!(drops_into(row(), Pos2::new(50.0, 127.0), false));
        assert!(!drops_into(row(), Pos2::new(50.0, 130.0), false));
    }

    #[test]
    fn bar_chips_pin_folders_at_their_left_and_right_edges() {
        let chip = Rect::from_min_size(Pos2::new(100.0, 0.0), egui::vec2(140.0, 26.0));
        assert!(drops_into_chip(chip, Pos2::new(170.0, 13.0), true));
        assert!(!drops_into_chip(chip, Pos2::new(105.0, 13.0), true));
        assert!(!drops_into_chip(chip, Pos2::new(235.0, 13.0), true));
        assert!(drops_into_chip(chip, Pos2::new(105.0, 13.0), false));
    }

    #[test]
    fn folders_drop_into_the_middle_and_pin_at_the_edges() {
        assert!(drops_into(row(), Pos2::new(50.0, 114.0), true));
        assert!(!drops_into(row(), Pos2::new(50.0, 102.0), true));
        assert!(!drops_into(row(), Pos2::new(50.0, 126.0), true));
    }
}

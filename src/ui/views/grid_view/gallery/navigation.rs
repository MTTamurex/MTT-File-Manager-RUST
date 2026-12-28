use super::Gallery;
use eframe::egui::{self, Key};

impl Gallery {
    pub(crate) fn navigate(&self, ui: &egui::Ui, selected: Option<usize>) -> Option<usize> {
        let key = ui.input(|input| {
            [
                Key::PageUp,
                Key::PageDown,
                Key::ArrowUp,
                Key::ArrowDown,
                Key::ArrowLeft,
                Key::ArrowRight,
            ]
            .into_iter()
            .find(|&key| input.key_pressed(key))
        })?;
        self.destination(selected, key, ui.available_height())
    }

    pub(super) fn destination(
        &self,
        selected: Option<usize>,
        key: Key,
        viewport: f32,
    ) -> Option<usize> {
        let last = self.rects.len().checked_sub(1)?;
        let Some(pos) = selected.and_then(|idx| self.position(idx)) else {
            return Some(self.index(0));
        };
        let current = self.rects[pos];
        let row = match key {
            Key::ArrowLeft => return Some(self.index(pos.saturating_sub(1))),
            Key::ArrowRight => return Some(self.index((pos + 1).min(last))),
            Key::ArrowUp | Key::PageUp => {
                let y = if key == Key::PageUp {
                    (current.center().y - viewport).min(current.top())
                } else {
                    current.top()
                };
                self.rects
                    .partition_point(|r| r.top() < y)
                    .saturating_sub(1)
            }
            Key::ArrowDown | Key::PageDown => {
                let y = if key == Key::PageDown {
                    (current.center().y + viewport).max(current.bottom())
                } else {
                    current.bottom()
                };
                self.rects.partition_point(|r| r.bottom() <= y).min(last)
            }
            _ => return None,
        };
        let target = self.rects[row];
        let x = current.center().x;
        // Vertical motion follows the column under the current centre, even
        // when the next row contains a different number of items.
        self.visible(target.top(), target.bottom())
            .min_by(|&a, &b| {
                let distance = |i: usize| {
                    let rect = self.rects[i];
                    (x - x.clamp(rect.left(), rect.right())).abs()
                };
                distance(a).total_cmp(&distance(b))
            })
            .map(|pos| self.index(pos))
    }
}

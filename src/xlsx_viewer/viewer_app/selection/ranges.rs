use betteroffice_xlsx::{CellRange, CellRef, MAX_COLS, MAX_ROWS};
use eframe::egui::Modifiers;

#[derive(Default)]
pub(in crate::xlsx_viewer::viewer_app) struct SheetSelection {
    pub(in crate::xlsx_viewer::viewer_app) ranges: Vec<CellRange>,
    anchor: Option<CellRange>,
    end: Option<CellRange>,
    pub(super) dragging: bool,
}

fn header_axes(range: CellRange) -> (bool, bool) {
    (
        range.start.row == 0 && range.end.row == MAX_ROWS - 1,
        range.start.col == 0 && range.end.col == MAX_COLS - 1,
    )
}

fn enclosing(a: CellRange, b: CellRange) -> CellRange {
    CellRange::new(
        CellRef::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        CellRef::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    )
}

impl SheetSelection {
    pub(super) fn extend(&mut self, target: CellRange, merges: &[CellRange]) -> bool {
        let (Some(anchor), Some(active)) = (self.anchor, self.ranges.last_mut()) else {
            return false;
        };
        if self.end == Some(target) {
            return false;
        }
        self.end = Some(target);
        let mut updated = enclosing(anchor, target);
        if header_axes(anchor) == (false, false) {
            // An expansion can cross another merge, even if neither endpoint does.
            loop {
                let previous = updated;
                for merge in merges {
                    if updated.overlaps(merge) {
                        updated = enclosing(updated, *merge);
                    }
                }
                if previous == updated {
                    break;
                }
            }
        }
        let changed = *active != updated;
        *active = updated;
        changed
    }

    pub(super) fn select(&mut self, target: CellRange, modifiers: Modifiers, merges: &[CellRange]) {
        if modifiers.shift
            && self
                .anchor
                .is_some_and(|a| header_axes(a) == header_axes(target))
        {
            self.extend(target, merges);
            return;
        }
        if modifiers.ctrl || modifiers.command {
            self.ranges.retain(|r| *r != target);
        } else {
            self.ranges.clear();
        }
        self.anchor = Some(target);
        self.end = Some(target);
        self.ranges.push(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extending_across_merges_includes_their_values_and_can_shrink_again() {
        let r = |s| CellRange::parse_a1(s).unwrap();
        let merges = [r("A3:B3"), r("B2:C2")];
        let mut selection = SheetSelection::default();
        selection.select(r("C1"), Modifiers::NONE, &merges);
        selection.select(r("C4"), Modifiers::SHIFT, &merges);
        assert_eq!(selection.ranges, [r("A1:C4")]);
        selection.extend(r("D1"), &merges);
        assert_eq!(selection.ranges, [r("C1:D1")]);
        selection.select(r("C1:C1048576"), Modifiers::NONE, &merges);
        selection.select(r("D1:D1048576"), Modifiers::SHIFT, &merges);
        assert_eq!(selection.ranges, [r("C1:D1048576")]);
    }
}

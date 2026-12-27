use eframe::egui::Rect;
use std::ops::Range;

/// Adjacent rows may touch the clip edge without displaying a single pixel.
pub(super) fn is_visible(row: Rect, clip: Rect) -> bool {
    row.intersect(clip).is_positive()
}

/// Uploads use an inclusive visible range. Painting includes extra rows on
/// both sides; apply the margin before clamping so neither edge disappears.
pub(super) fn ranges(
    scroll: f32,
    viewport_height: f32,
    row_height: f32,
    count: usize,
    scrolling: bool,
) -> (Option<(usize, usize)>, Range<usize>) {
    let visible =
        crate::ui::views::common::visible_rows(scroll, viewport_height, row_height, 0.0, count);
    if visible.is_empty() {
        return (None, 0..0);
    }
    let (first, end) = (visible.start, visible.end);
    let overscan = if scrolling { 1 } else { 5 };
    let render = first.saturating_sub(overscan)..end.saturating_add(overscan).min(count);
    (Some((first, end - 1)), render)
}

#[cfg(test)]
mod tests {
    use super::{is_visible, ranges, Rect};
    use eframe::egui::{pos2, vec2};

    #[test]
    fn overscan_touching_the_clip_edge_is_not_a_visible_row() {
        let clip = Rect::from_min_size(pos2(0.0, 10.0), vec2(100.0, 30.0));
        let row = |y| Rect::from_min_size(pos2(0.0, y), vec2(100.0, 10.0));
        assert!(!is_visible(row(0.0), clip));
        assert!(is_visible(row(0.5), clip));
        assert!(is_visible(row(39.5), clip));
        assert!(!is_visible(row(40.0), clip));
    }

    #[test]
    fn animation_keeps_both_edges_visible() {
        let rows = |scroll, count| ranges(scroll, 100.0, 10.0, count, true);
        assert_eq!(rows(0.0, 30), (Some((0, 9)), 0..11));
        assert_eq!(rows(200.0, 30), (Some((20, 29)), 19..30));
        assert_eq!(rows(0.0, 1), (Some((0, 0)), 0..1));
        assert_eq!(rows(0.0, 0), (None, 0..0));
    }

    #[test]
    fn partial_rows_are_visible_but_overscan_does_not_get_upload_priority() {
        let rows = |scrolling| ranges(105.0, 100.0, 10.0, 30, scrolling);
        assert_eq!(rows(true), (Some((10, 20)), 9..22));
        assert_eq!(rows(false), (Some((10, 20)), 5..26));
    }
}

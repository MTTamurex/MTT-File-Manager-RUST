use eframe::egui::{Pos2, Rect};
use std::path::PathBuf;

const AUTO_SCROLL_MARGIN: f32 = 30.0;
const AUTO_SCROLL_SPEED: f32 = 8.0;

pub(super) fn scroll_delta(pointer: Pos2, viewport: Rect) -> f32 {
    if !viewport.is_positive() || !viewport.contains(pointer) {
        return 0.0;
    }
    let margin = AUTO_SCROLL_MARGIN.min(viewport.height() / 2.0);
    let from_top = pointer.y - viewport.top();
    let from_bottom = viewport.bottom() - pointer.y;
    if from_top < margin {
        -(margin - from_top).max(AUTO_SCROLL_SPEED)
    } else if from_bottom < margin {
        (margin - from_bottom).max(AUTO_SCROLL_SPEED)
    } else {
        0.0
    }
}

pub(super) fn row_is_target(pointer: Pos2, row: Rect, viewport: Rect) -> bool {
    let visible = row.intersect(viewport);
    visible.is_positive() && visible.contains(pointer)
}

pub(super) fn finish_drop(
    sources: &mut Vec<PathBuf>,
    dragging: &mut Option<usize>,
    target: Option<usize>,
) -> bool {
    let Some((source, target)) = dragging.take().zip(target) else {
        return false;
    };
    let insert_at = if source < target { target - 1 } else { target };
    if insert_at == source {
        return false;
    }
    let path = sources.remove(source);
    sources.insert(insert_at, path);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    #[test]
    fn short_viewport_scrolls_toward_the_nearer_edge() {
        let viewport = Rect::from_min_size(pos2(0.0, 100.0), vec2(200.0, 48.0));
        assert!(scroll_delta(pos2(10.0, 121.0), viewport) < 0.0);
        assert_eq!(scroll_delta(pos2(10.0, 124.0), viewport), 0.0);
        assert!(scroll_delta(pos2(10.0, 127.0), viewport) > 0.0);
        assert_eq!(scroll_delta(pos2(10.0, 155.0), viewport), 0.0);
    }

    #[test]
    fn dropping_over_the_clipped_part_of_a_row_leaves_the_order_unchanged() {
        let viewport = Rect::from_min_size(pos2(0.0, 100.0), vec2(200.0, 48.0));
        let row = Rect::from_min_size(pos2(0.0, 135.0), vec2(200.0, 22.0));
        let original = vec!["first.txt".into(), "second.txt".into(), "third.txt".into()];
        let mut sources = original.clone();
        let mut dragging = Some(0);
        let hidden_target = row_is_target(pos2(10.0, 150.0), row, viewport).then_some(2);

        assert!(!finish_drop(&mut sources, &mut dragging, hidden_target));
        assert_eq!(sources, original);
        assert_eq!(dragging, None);

        let visible_target = row_is_target(pos2(10.0, 140.0), row, viewport).then_some(2);
        assert!(finish_drop(&mut sources, &mut Some(0), visible_target));
        assert_eq!(
            sources,
            vec![
                original[1].clone(),
                original[0].clone(),
                original[2].clone()
            ]
        );
    }
}

use super::{settings_ui, SettingsIcon};
use eframe::egui::{self, Pos2, Rect};
use rust_i18n::t;
use std::path::PathBuf;

const AUTO_SCROLL_MARGIN: f32 = 30.0;
const AUTO_SCROLL_SPEED: f32 = 8.0;

pub(super) fn handle(ui: &mut egui::Ui, rect: Rect, id: egui::Id) -> egui::Response {
    let label = t!("batch_rename.reorder");
    let response = ui
        .interact(rect, id, egui::Sense::click_and_drag())
        .on_hover_text(label.as_ref());
    // egui only focuses on Tab; a click must also arm the ↑/↓ reorder keys.
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    let colors = crate::ui::theme::settings_colors(ui.ctx());
    let color = if response.hovered() || response.has_focus() {
        colors.accent
    } else {
        colors.secondary
    };
    settings_ui::paint_icon(ui.painter(), SettingsIcon::Grip, rect.center(), 16.0, color);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
    }
    response
}

pub(super) fn keyboard_offset(ui: &mut egui::Ui) -> isize {
    let (up, down) = ui.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
        )
    });
    if up || down {
        // egui determines directional focus before widgets consume key events.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    down as isize - up as isize
}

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
    fn reorder_key_keeps_focus_on_the_handle() {
        let ctx = settings_ui::context_with_icon_font();
        let first = egui::Id::new("first_handle");
        let second = egui::Id::new("second_handle");
        let render_handles = |ui: &mut egui::Ui| {
            let (first_rect, _) = ui.allocate_exact_size(vec2(24.0, 30.0), egui::Sense::hover());
            let (second_rect, _) = ui.allocate_exact_size(vec2(24.0, 30.0), egui::Sense::hover());
            let focused = handle(ui, first_rect, first).has_focus();
            handle(ui, second_rect, second);
            if focused {
                keyboard_offset(ui)
            } else {
                0
            }
        };
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            render_handles(ui);
        });
        ctx.memory_mut(|memory| memory.request_focus(first));
        for _ in 0..2 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowDown,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| assert_eq!(render_handles(ui), 1),
            );
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(first));
        }
    }

    #[test]
    fn clicking_the_handle_focuses_it() {
        let ctx = settings_ui::context_with_icon_font();
        let id = egui::Id::new("clicked_handle");
        let render = |events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 30.0));
                    handle(ui, rect, id);
                },
            );
        };
        let click = |pressed| egui::Event::PointerButton {
            pos: pos2(20.0, 20.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![]);
        assert_eq!(ctx.memory(|memory| memory.focused()), None);
        render(vec![
            egui::Event::PointerMoved(pos2(20.0, 20.0)),
            click(true),
        ]);
        render(vec![click(false)]);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
    }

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

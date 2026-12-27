use super::{interaction::Control, paint_focus_outline};
use crate::ui::theme;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind, Vec2, WidgetInfo, WidgetType};

const SWITCH_SIZE: Vec2 = Vec2::new(40.0, 20.0);

fn allocate_switch(
    ui: &mut egui::Ui,
    size: Vec2,
    value: &mut bool,
    label: &str,
) -> (Rect, egui::Response) {
    let (rect, mut response) = Control::Switch.allocate(ui, size);
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Checkbox, response.enabled(), *value, label)
    });
    (rect, response)
}

/// Label + switch row (Windows 11 style). Returns true when toggled.
pub fn toggle_row(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    let size = Vec2::new(ui.available_width(), 24.0);
    let (rect, response) = allocate_switch(ui, size, value, label);
    super::reveal::mark(ui, label, rect.expand(2.0));
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            theme::text_color(ui.ctx()),
        );
        let track = egui::Align2::RIGHT_CENTER.align_size_within_rect(SWITCH_SIZE, rect);
        paint_switch(
            ui,
            track,
            *value,
            response.hovered() || response.has_focus(),
        );
        if response.has_focus() {
            paint_focus_outline(ui, rect, 4.0);
        }
    }
    response.changed()
}

/// Standalone switch control (40x20).
pub fn toggle_switch(
    ui: &mut egui::Ui,
    value: &mut bool,
    accessible_label: &str,
) -> egui::Response {
    let (rect, response) = allocate_switch(ui, SWITCH_SIZE, value, accessible_label);
    if ui.is_rect_visible(rect) {
        paint_switch(ui, rect, *value, response.hovered() || response.has_focus());
        if response.has_focus() {
            paint_focus_outline(ui, rect, 10.0);
        }
    }
    response
}

fn paint_switch(ui: &mut egui::Ui, track: Rect, on: bool, hovered: bool) {
    let dark_mode = ui.visuals().dark_mode;
    let painter = ui.painter();
    if !ui.is_enabled() {
        let visuals = &ui.visuals().widgets.noninteractive;
        painter.rect_filled(track, 10.0, visuals.bg_fill);
        painter.rect_stroke(track, 10.0, visuals.bg_stroke, StrokeKind::Inside);
        let x = if on {
            track.max.x - 10.0
        } else {
            track.min.x + 10.0
        };
        painter.circle_filled(Pos2::new(x, track.center().y), 6.0, visuals.fg_stroke.color);
        return;
    }
    if on {
        painter.rect_filled(track, 10.0, theme::accent_color(ui.ctx()));
        painter.circle_filled(
            Pos2::new(track.max.x - 10.0, track.center().y),
            6.0,
            Color32::WHITE,
        );
    } else {
        let border = if hovered {
            theme::accent_color(ui.ctx())
        } else if dark_mode {
            Color32::from_gray(130)
        } else {
            Color32::from_gray(140)
        };
        painter.rect_filled(track, 10.0, theme::input_bg_color(ui.ctx()));
        painter.rect_stroke(track, 10.0, Stroke::new(1.0, border), StrokeKind::Inside);
        let knob_color = if dark_mode {
            Color32::from_gray(190)
        } else {
            Color32::from_gray(90)
        };
        painter.circle_filled(
            Pos2::new(track.min.x + 10.0, track.center().y),
            5.0,
            knob_color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::copy_progress_panel::filter_held_keys;
    use crate::ui::components::settings_ui::segmented_choice;
    use egui::{Event, Key};

    mod navigation;

    fn key_event(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn activating_a_switch_before_tab_does_not_change_the_next_choice() {
        for (key, held) in [(Key::Enter, false), (Key::Space, false), (Key::Space, true)] {
            let ctx = egui::Context::default();
            let mut visible = true;
            for initial in [true, false] {
                let mut input = egui::RawInput::default();
                if !initial {
                    input
                        .events
                        .extend([key_event(key, true), key_event(Key::Tab, true)]);
                    if held {
                        input.events.push(key_event(key, true));
                    }
                }
                let _ = ctx.run_ui(input, |ui| {
                    let switch = toggle_switch(ui, &mut visible, "Quick access");
                    if initial {
                        switch.request_focus();
                    }
                    assert_eq!(segmented_choice(ui, &["Sidebar", "Horizontal"], 1), None);
                });
            }
            assert!(!visible);
        }
    }

    #[test]
    fn pressing_space_before_tab_leaves_only_the_new_press_for_the_next_control() {
        let ctx = egui::Context::default();
        let mut hidden = false;
        let events = vec![
            key_event(Key::Space, true),
            Event::Text(" ".into()),
            key_event(Key::Space, false),
            key_event(Key::Tab, true),
            key_event(Key::Space, true),
            Event::Text(" ".into()),
        ];
        for events in [vec![], events] {
            let initial = events.is_empty();
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let switch = toggle_switch(ui, &mut hidden, "Hide command bar");
                if initial {
                    switch.request_focus();
                }
                let next = ui.button("Next");
                if !initial {
                    assert!(next.clicked());
                    ui.input(|input| {
                        assert_eq!(input.num_presses(Key::Space), 1);
                        let spaces = input
                            .events
                            .iter()
                            .filter(|e| matches!(e, Event::Text(text) if text == " "));
                        assert_eq!(spaces.count(), 1);
                    });
                }
            });
        }
        assert!(hidden);
    }

    #[test]
    fn holding_the_switch_key_cannot_activate_the_next_button_until_release() {
        for key in [Key::Enter, Key::Space] {
            for already_held in [false, true] {
                let ctx = egui::Context::default();
                let mut hidden = false;
                let mut frame = |events| {
                    let mut input = egui::RawInput {
                        events,
                        ..Default::default()
                    };
                    filter_held_keys(&ctx, &mut input);
                    let mut clicked = false;
                    let _ = ctx.run_ui(input, |ui| {
                        toggle_switch(ui, &mut hidden, "Hide command bar");
                        clicked |= ui.button("Next").clicked();
                    });
                    (hidden, clicked)
                };
                if already_held {
                    frame(vec![key_event(key, true)]);
                }
                frame(vec![key_event(Key::Tab, true), key_event(Key::Tab, false)]);
                assert_eq!(frame(vec![key_event(key, true)]), (!already_held, false));
                let tab = key_event(Key::Tab, true);
                assert_eq!(
                    frame(vec![tab, key_event(key, true)]),
                    (!already_held, false)
                );
                assert_eq!(frame(vec![key_event(key, true)]), (!already_held, false));
                let release = key_event(key, false);
                assert_eq!(
                    frame(vec![release, key_event(key, true)]),
                    (!already_held, true)
                );
            }
        }
    }
}

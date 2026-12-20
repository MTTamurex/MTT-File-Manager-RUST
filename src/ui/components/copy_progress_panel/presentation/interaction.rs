//! Keyboard ownership and visible activation for MTT controls.
use eframe::egui::{self, Context, Event, Id, Key, Response, Ui};

fn held_id(viewport: egui::ViewportId) -> Id {
    Id::new(("mtt_operation_keys", viewport))
}

pub(in crate::ui::components) fn reserve_held_keys(
    ctx: &Context,
    keys: impl IntoIterator<Item = Key>,
) {
    let id = held_id(ctx.viewport_id());
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Vec<Key>>(id);
        for key in keys {
            if !held.contains(&key) {
                held.push(key);
            }
        }
    });
}

fn reserve_until_release(ctx: &Context, key: Key) {
    // A press and its release can arrive together in a single frame.
    if ctx.input(|input| input.key_down(key)) {
        reserve_held_keys(ctx, [key]);
    }
}

/// Native key polling bypasses the event filter used by egui widgets.
pub(crate) fn key_reserved(ctx: &Context, key: Key) -> bool {
    let id = held_id(ctx.viewport_id());
    ctx.data(|data| {
        data.get_temp::<Vec<Key>>(id)
            .is_some_and(|keys| keys.contains(&key))
    })
}

pub(in crate::ui::components) fn reserve_activation_keys(ctx: &Context) {
    for key in [Key::Enter, Key::Space] {
        reserve_until_release(ctx, key);
    }
}

/// Run before egui processes focus changes, even after the window disappears.
/// winit may send separate text events or replace a press with a clipboard action.
pub(crate) fn filter_held_keys(ctx: &Context, input: &mut egui::RawInput) {
    if input.events.is_empty() && input.focused {
        return;
    }
    // Escape clears focus at begin_pass, before the file views handle Enter.
    // Give it priority even if the activation event arrived first.
    let escaping = input.events.iter().any(|event| {
        matches!(event, Event::Key {
            key: Key::Escape, pressed: true, modifiers, ..
        } if modifiers.is_none())
    }) && input.viewport_id == ctx.viewport_id()
        && super::super::window::has_focus(ctx);
    let id = held_id(input.viewport_id);
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Vec<Key>>(id);
        if !escaping && held.is_empty() {
            return;
        }
        let mut skip_text = false;
        input.events.retain(|event| {
            // egui-winit emits text immediately after a printable key. On a
            // non-Latin layout the key can be physical and the text unrelated
            // to its name. Never carry this suppression past the next event.
            if std::mem::take(&mut skip_text) && matches!(event, Event::Text(_)) {
                return false;
            }
            match event {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if escaping && matches!(key, Key::Enter | Key::Space) && !held.contains(key) {
                        held.push(*key);
                    }
                    let blocked = held.contains(key);
                    // Punctuation, digits and letters are contiguous in egui::Key.
                    skip_text = blocked
                        && !(modifiers.ctrl || modifiers.command || modifiers.mac_cmd)
                        && ((Key::Colon..=Key::Z).contains(key) || *key == Key::IntlBackslash);
                    !blocked
                }
                Event::Key {
                    key,
                    pressed: false,
                    ..
                } => {
                    held.retain(|held_key| held_key != key);
                    true
                }
                Event::Text(text) if text == " " && escaping => false,
                Event::Text(text) if text.len() == 1 => {
                    Key::from_name(text).is_none_or(|key| !held.contains(&key))
                }
                // Clipboard events carry no modifiers. The batch's final
                // modifiers may have changed since the shortcut was pressed.
                Event::Copy => !held.contains(&Key::C) && !held.contains(&Key::Insert),
                Event::Paste(_) => !held.contains(&Key::V) && !held.contains(&Key::Insert),
                Event::Cut => !held.contains(&Key::X) && !held.contains(&Key::Delete),
                Event::WindowFocused(false) => {
                    held.clear();
                    true
                }
                _ => true,
            }
        });
        if !input.focused {
            held.clear();
        }
    });
}

pub(in crate::ui::components) fn consume_escape(ctx: &Context) -> bool {
    let fresh = ctx.input_mut(|input| {
        let mut fresh = false;
        input.events.retain(|event| {
            if let Event::Key {
                key: Key::Escape,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            {
                fresh |= !repeat && modifiers.is_none();
                return false;
            }
            true
        });
        fresh
    });
    if fresh {
        reserve_until_release(ctx, Key::Escape);
        reserve_activation_keys(ctx);
    }
    fresh
}

fn visible_control(ui: &Ui, button: &Response) -> bool {
    let center = button.rect.center();
    let global = ui
        .ctx()
        .layer_transform_to_global(button.layer_id)
        .unwrap_or_default()
        * center;
    ui.is_rect_visible(button.rect)
        && ui.clip_rect().contains(center)
        && ui.ctx().viewport_rect().contains(global)
        && ui.memory(|m| m.allows_interaction(button.layer_id))
        && ui.ctx().layer_id_at(global) == Some(button.layer_id)
}

// egui synthesizes clicks after Tab traversal and on every key repeat. A key
// pressed on the scope checkbox must never also activate the next button.
pub(in crate::ui::components) fn decision_clicked(ui: &Ui, button: &Response) -> bool {
    if button.has_focus() && !ui.is_sizing_pass() {
        // Recheck after a resize, without undoing deliberate manual scrolling.
        let viewport = ui
            .ctx()
            .layer_transform_from_global(button.layer_id)
            .unwrap_or_default()
            * ui.ctx().viewport_rect();
        let clip = ui.clip_rect().intersect(viewport);
        let resized = ui.data_mut(|data| {
            let size = data.get_temp_mut_or_default::<egui::Vec2>(button.id.with("focus_clip"));
            std::mem::replace(size, clip.size()) != clip.size()
        });
        if (button.gained_focus() || resized) && !clip.contains_rect(button.rect) {
            button.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
        }
    }
    if !button.clicked() || !visible_control(ui, button) {
        return false;
    }
    if button.clicked_by(egui::PointerButton::Primary) {
        reserve_activation_keys(ui.ctx());
        return true;
    }
    let keyboard = ui.input(|input| {
        let mut keyboard = None;
        for event in &input.events {
            if let Event::Key {
                key: Key::Enter | Key::Space,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            {
                if *repeat || modifiers.any() || input.key_pressed(Key::Tab) {
                    return Some(false);
                }
                keyboard = Some(true);
            }
        }
        keyboard
    });
    // Accessibility clicks have no corresponding keyboard event.
    let Some(fresh) = keyboard else {
        return true;
    };
    if !fresh || !ui.memory(|m| m.had_focus_last_frame(button.id)) {
        return false;
    }
    reserve_activation_keys(ui.ctx());
    true
}

// Escape clears focus before rendering. lost_focus() also includes the frame
// before last, which may belong to a different pending decision.
pub(in super::super) fn had_visible_focus(ui: &Ui, response: &Response) -> bool {
    ui.memory(|m| m.had_focus_last_frame(response.id)) && visible_control(ui, response)
}

/// Validate the click before painting or announcing the checkbox. A standard
/// Checkbox toggles and publishes its value before returning its response.
pub(in super::super) fn decision_scope(ui: &mut Ui, request: u64, label: &str) -> (bool, bool) {
    let id = ui.make_persistent_id(("decision_scope", request));
    let mut checked = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    let icon = egui::Atom::custom(id, egui::Vec2::splat(ui.spacing().icon_width));
    let mut row = egui::AtomLayout::new((icon, label))
        .id(id)
        .sense(egui::Sense::click())
        .min_size(egui::Vec2::splat(ui.spacing().interact_size.y))
        .allocate(ui);
    if decision_clicked(ui, &row.response) {
        checked = !checked;
        row.response.request_focus();
        row.response.mark_changed();
        ui.data_mut(|data| data.insert_temp(id, checked));
    }
    row.response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), checked, label)
    });
    let focused = had_visible_focus(ui, &row.response);
    if ui.is_rect_visible(row.response.rect) {
        let style = ui
            .style()
            .checkbox_style(&Default::default(), row.response.widget_state());
        row.fallback_text_color = style.text_style.color;
        if let Some(rect) = row.paint(ui).rect(id) {
            let frame = style.checkbox_frame;
            ui.painter().rect(
                rect,
                frame.corner_radius,
                frame.fill,
                frame.stroke,
                egui::StrokeKind::Inside,
            );
            if checked {
                let mark = egui::Rect::from_center_size(
                    rect.center(),
                    egui::Vec2::splat(style.check_size),
                );
                ui.painter().add(egui::Shape::line(
                    vec![mark.left_center(), mark.center_bottom(), mark.right_top()],
                    style.check_stroke,
                ));
            }
        }
    }
    (checked, focused)
}

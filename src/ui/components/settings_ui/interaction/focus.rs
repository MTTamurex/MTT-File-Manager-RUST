//! Deliver activation keys across focus changes in the settings window.
use super::{arrow_step, fresh_activation, tab_step};
use eframe::egui::{self, accesskit::Action, Context, Event, FocusDirection, Id, Response, Ui};

fn wrap_id(ctx: &Context, layer: egui::LayerId) -> Id {
    layer.id.with(("settings_wrap", ctx.viewport_id()))
}

fn interrupted(ctx: &Context) -> bool {
    ctx.input(|i| {
        !i.focused
            || i.pointer.any_click()
            || i.events.iter().any(|event| match event {
                Event::WindowFocused(false) => true,
                Event::AccessKitActionRequest(request) => {
                    matches!(request.action, Action::Focus | Action::Click)
                }
                _ => false,
            })
    }) || egui::Popup::is_any_open(ctx)
}

pub(super) enum FocusKey {
    NoRequest,
    Requested(Option<usize>),
}

fn dismissal_id(ctx: &Context) -> Id {
    Id::new(("settings_dismissal", ctx.viewport_id()))
}

#[derive(Clone, Copy)]
struct Dismissal {
    pass: u64,
    press: Option<usize>,
    target: Option<egui::accesskit::NodeId>,
}

pub(in crate::ui::components) fn prepare_dismissal(ctx: &Context) {
    // egui can already have cleared focus or queued navigation after dismissal.
    // Route an earlier press using the focus at the time of the press.
    let pass = ctx.cumulative_pass_nr();
    let saved = ctx.input(|input| {
        let press = input
            .events
            .iter()
            .take_while(|event| !super::navigation_step(event, true))
            .position(fresh_activation);
        let target =
            press.and_then(|index| input.events[..index].iter().rev().find_map(focus_target));
        Dismissal {
            pass,
            press,
            target,
        }
    });
    let id = dismissal_id(ctx);
    ctx.memory_mut(|memory| {
        memory.move_focus(FocusDirection::None);
        memory.data.insert_temp(id, saved);
    });
}

fn activation_before_dismissal(response: &Response) -> Option<FocusKey> {
    let ctx = &response.ctx;
    let id = dismissal_id(ctx);
    let saved = ctx.data(|data| data.get_temp::<Dismissal>(id))?;
    if saved.pass != ctx.cumulative_pass_nr() {
        return None;
    }
    // An AccessKit focus request can be granted at allocation even after
    // the corresponding event was discarded.
    let original = ctx.memory_mut(|memory| {
        memory.surrender_focus(response.id);
        memory.had_focus_last_frame(response.id)
    });
    let targeted = saved
        .target
        .map_or(original, |id| id == response.id.accesskit_id());
    Some(FocusKey::Requested(saved.press.filter(|_| targeted)))
}

fn focus_target(event: &Event) -> Option<egui::accesskit::NodeId> {
    let Event::AccessKitActionRequest(request) = event else {
        return None;
    };
    (request.action == Action::Focus
        && request.target_tree == egui::accesskit::TreeId::ROOT
        && request.data.is_none())
    .then_some(request.target_node)
}

// AccessKit can move focus to Close before the previously focused field
// gets to process its edits. Let the field read just its own events before
// finish_input releases focus at the end of the pass.
pub(super) fn finish_text_edit(response: &Response, previous: Option<Id>) {
    let ctx = &response.ctx;
    let Some(id) = previous else { return };
    if egui::TextEdit::load_state(ctx, id).is_none()
        || ctx
            .read_response(id)
            .is_none_or(|field| field.layer_id != response.layer_id)
    {
        return;
    }
    let has_edits = ctx.input_mut(|input| {
        if let Some(index) = input.events.iter().position(|e| focus_target(e).is_some()) {
            input.events.truncate(index);
        }
        !input.events.is_empty()
    });
    if has_edits {
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
}

// egui applies Shift+Tab at the start of a pass, then grants an AccessKit
// focus request when drawing its target. Remember the starting focus only
// when a key preceded the request, regardless of the widgets' drawing order.
pub(super) fn activation_on_focus_request(response: &Response, previous: Option<Id>) -> FocusKey {
    if let Some(key) = activation_before_dismissal(response) {
        return key;
    }
    let ctx = &response.ctx;
    let request = ctx.input(|i| {
        let (index, target) = i
            .events
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, e)| focus_target(e).map(|target| (index, target)))?;
        Some((
            target,
            i.events[..index].iter().position(fresh_activation),
            i.events[index..]
                .iter()
                .position(fresh_activation)
                .map(|offset| index + offset),
        ))
    });
    let Some((target, before, after)) = request else {
        return FocusKey::NoRequest;
    };
    if let Some(index) = before {
        let key = wrap_id(ctx, response.layer_id).with("before_focus_request");
        let pass = ctx.cumulative_pass_nr();
        let original = ctx.data_mut(|data| {
            let current = (pass, previous);
            let start = data.get_temp_mut_or_insert_with(key, || current);
            if start.0 != pass {
                *start = current;
            }
            start.1 == Some(response.id)
        });
        if original {
            return FocusKey::Requested(Some(index));
        }
    }
    FocusKey::Requested(after.filter(|_| response.id.accesskit_id() == target))
}

// Backward traversal reaches an already drawn widget on the next pass.
pub(super) fn defer_activation(response: &Response) {
    let ctx = &response.ctx;
    if !interrupted(ctx) {
        let id = wrap_id(ctx, response.layer_id).with("backward");
        let due = ctx.cumulative_pass_nr() + 1;
        ctx.data_mut(|data| data.insert_temp(id, (due, response.id)));
        ctx.request_repaint();
    }
}

pub(super) fn take_activation(ui: &Ui) -> bool {
    let id = wrap_id(ui.ctx(), ui.layer_id()).with("backward");
    let pass = ui.ctx().cumulative_pass_nr();
    let pending = ui.memory_mut(|m| {
        let Some((due, source)) = m.data.get_temp::<(u64, Id)>(id) else {
            return false;
        };
        m.data.remove::<(u64, Id)>(id);
        due == pass && source != ui.next_auto_id() && m.had_focus_last_frame(source)
    });
    pending && !interrupted(ui.ctx())
}

// Close has already been drawn. On a quick reversal from the last widget,
// let egui carry focus into the next pass; move_focus(Next) would expire.
pub(super) fn from_close(ui: &Ui) -> bool {
    let id = wrap_id(ui.ctx(), ui.layer_id());
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data(|data| data.get_temp::<u64>(id) == Some(pass))
}

pub(super) fn wrapped_activation(response: &Response) -> bool {
    let ctx = &response.ctx;
    let id = wrap_id(ctx, response.layer_id);
    let pass = ctx.cumulative_pass_nr();
    if response.gained_focus() {
        // Require focus to arrive via egui's queued traversal. A fresh Tab
        // or an explicit accessibility focus request is a separate action.
        let due = ctx.data_mut(|data| data.remove_temp::<u64>(id.with("activate")));
        return due == Some(pass)
            && !interrupted(ctx)
            && !ctx.input(|i| i.key_pressed(egui::Key::Tab));
    }
    if ctx.memory(|m| m.had_focus_last_frame(response.id)) {
        ctx.data_mut(|data| data.insert_temp(id, pass));
    }
    let activate = ctx.input(|i| {
        let mut events = i.events.iter();
        let step = events.find_map(|e| tab_step(e).or_else(|| arrow_step(e)));
        step == Some(FocusDirection::Next) && events.any(fresh_activation)
    });
    if activate && ctx.memory(|m| m.focused().is_some()) && !interrupted(ctx) {
        ctx.data_mut(|data| data.insert_temp(id.with("activate"), pass + 1));
        ctx.request_repaint();
    }
    false
}

use super::*;

fn event(binding: ShortcutBinding, repeat: bool) -> egui::Event {
    let crate::app::shortcuts::ShortcutTrigger::Key(key) = binding.trigger else {
        unreachable!()
    };
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers {
            ctrl: binding.ctrl,
            alt: binding.alt,
            shift: binding.shift,
            ..Default::default()
        },
    }
}

fn release(binding: ShortcutBinding) -> egui::Event {
    let mut event = event(binding, false);
    if let egui::Event::Key { pressed, .. } = &mut event {
        *pressed = false;
    }
    event
}

fn frame(
    shortcuts: &ShortcutBindings,
    events: Vec<egui::Event>,
    enabled: bool,
    focused: bool,
) -> ((bool, Option<ShortcutAction>), Vec<egui::Event>) {
    let ctx = egui::Context::default();
    frame_with_context(&ctx, shortcuts, events, enabled, focused)
}

fn frame_with_context(
    ctx: &egui::Context,
    shortcuts: &ShortcutBindings,
    events: Vec<egui::Event>,
    enabled: bool,
    focused: bool,
) -> ((bool, Option<ShortcutAction>), Vec<egui::Event>) {
    let mut raw = egui::RawInput {
        events,
        focused,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .focused = Some(focused);
    let mut result = None;
    let _ = ctx.run_ui(raw, |ui| {
        let input = read_interface_input(shortcuts, ui.ctx(), enabled);
        result = Some((input, ui.input(|input| input.events.clone())));
    });
    result.unwrap()
}

#[test]
fn interface_keys_are_consumed_once_and_repeats_do_not_toggle() {
    let shortcuts = ShortcutBindings::default();
    for action in ACTIONS {
        let ctx = egui::Context::default();
        let binding = shortcuts.get(action);
        let (input, remaining) = frame_with_context(
            &ctx,
            &shortcuts,
            vec![event(binding, false), event(binding, true)],
            true,
            true,
        );
        assert_eq!(input, (true, Some(action)));
        assert!(remaining.is_empty());
        let (input, remaining) =
            frame_with_context(&ctx, &shortcuts, vec![event(binding, true)], true, true);
        assert_eq!(input, (true, None));
        assert!(remaining.is_empty());
    }
}

#[test]
fn editing_modals_or_missing_focus_leave_keys_untouched() {
    let shortcuts = ShortcutBindings::default();
    for action in ACTIONS {
        for (enabled, focused) in [(false, true), (true, false), (false, false)] {
            let events = vec![event(shortcuts.get(action), false)];
            let (input, remaining) = frame(&shortcuts, events.clone(), enabled, focused);
            assert_eq!(input, (false, None));
            assert_eq!(remaining, events);
        }
    }
}

#[test]
fn remapping_replaces_default_without_consuming_space_or_unrelated_keys() {
    for action in ACTIONS {
        let mut shortcuts = ShortcutBindings::default();
        let custom = ShortcutBinding::ctrl_shift(egui::Key::K);
        shortcuts.set(action, custom);
        let events = vec![
            event(action.default_binding(), false),
            event(ShortcutBinding::plain(egui::Key::Space), false),
        ];
        let (input, remaining) = frame(&shortcuts, events.clone(), true, true);
        assert_eq!(input, (false, None));
        assert_eq!(remaining, events);
        let (input, remaining) = frame(&shortcuts, vec![event(custom, false)], true, true);
        assert_eq!(input, (true, Some(action)));
        assert!(remaining.is_empty());
    }
}

#[test]
fn held_command_bar_key_stays_consumed_after_modifiers_are_released() {
    use crate::ui::components::copy_progress_panel::filter_held_keys;
    use crate::ui::held_keys::key_reserved;
    use egui::Key;

    let action = ShortcutAction::ToggleCommandBar;
    for (key, binding) in [
        (Key::B, action.default_binding()),
        (Key::Delete, ShortcutBinding::ctrl(Key::Delete)),
        (Key::ArrowUp, ShortcutBinding::ctrl(Key::ArrowUp)),
    ] {
        let ctx = egui::Context::default();
        let mut shortcuts = ShortcutBindings::default();
        shortcuts.set(action, binding);
        let press = vec![event(binding, false)];
        assert_eq!(
            frame_with_context(&ctx, &shortcuts, press, true, true).0,
            (true, Some(action))
        );
        assert!(key_reserved(&ctx, key));
        let mut repeat = vec![event(ShortcutBinding::plain(key), false)];
        if key == Key::B {
            repeat.push(egui::Event::Text("b".into()));
        }
        let mut raw = egui::RawInput {
            events: repeat.clone(),
            ..Default::default()
        };
        filter_held_keys(&ctx, &mut raw);
        assert!(raw.events.is_empty());
        raw.events.push(release(binding));
        raw.events.extend(repeat.clone());
        filter_held_keys(&ctx, &mut raw);
        assert!(!key_reserved(&ctx, key));
        assert_eq!(&raw.events[1..], &repeat);
    }
}

#[test]
fn command_bar_consumes_repeats_even_when_modifiers_change_in_the_same_frame() {
    let mut shortcuts = ShortcutBindings::default();
    let binding = ShortcutBinding::ctrl(egui::Key::Enter);
    shortcuts.set(ShortcutAction::ToggleCommandBar, binding);
    let events = vec![
        event(binding, false),
        event(ShortcutBinding::plain(egui::Key::Enter), true),
        release(binding),
    ];
    let (_, remaining) = frame(&shortcuts, events, true, true);
    assert_eq!(remaining, [release(binding)]);
}

#[test]
fn new_press_after_a_command_bar_release_is_not_reserved_by_the_previous_press() {
    use crate::ui::held_keys::key_reserved;
    let ctx = egui::Context::default();
    let shortcuts = ShortcutBindings::default();
    let binding = shortcuts.get(ShortcutAction::ToggleCommandBar);
    let fresh = event(ShortcutBinding::plain(egui::Key::B), false);
    let events = vec![event(binding, false), release(binding), fresh.clone()];
    let (_, remaining) = frame_with_context(&ctx, &shortcuts, events, true, true);
    assert_eq!(remaining, [release(binding), fresh]);
    assert!(!key_reserved(&ctx, egui::Key::B));
}

#[test]
fn printable_command_bar_shortcut_consumes_its_text_only() {
    let mut shortcuts = ShortcutBindings::default();
    let binding = ShortcutBinding::shift(egui::Key::B);
    shortcuts.set(ShortcutAction::ToggleCommandBar, binding);
    let text = egui::Event::Text("other".into());
    let events = vec![
        event(binding, false),
        egui::Event::Text("И".into()),
        release(binding),
        text.clone(),
    ];
    let (_, remaining) = frame(&shortcuts, events, true, true);
    assert_eq!(remaining, [release(binding), text]);
}

#[test]
fn command_bar_blocks_native_cut_only_until_delete_is_released() {
    let mut shortcuts = ShortcutBindings::default();
    let binding = ShortcutBinding::ctrl(egui::Key::Delete);
    shortcuts.set(ShortcutAction::ToggleCommandBar, binding);
    let events = vec![
        event(binding, false),
        egui::Event::Cut,
        release(binding),
        egui::Event::Cut,
    ];
    let (input, remaining) = frame(&shortcuts, events, true, true);
    assert_eq!(input, (true, Some(ShortcutAction::ToggleCommandBar)));
    assert_eq!(remaining, [release(binding), egui::Event::Cut]);
}

#[test]
fn key_release_does_not_run_an_action() {
    let shortcuts = ShortcutBindings::default();
    let release = release(shortcuts.get(ShortcutAction::TogglePreviewPanel));
    assert_eq!(
        frame(&shortcuts, vec![release], true, true).0,
        (false, None)
    );
}

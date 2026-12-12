use super::*;
use crate::ui::components::settings_ui::context_with_icon_font;

#[test]
fn details_keep_the_original_description_mouse_context_and_custom_binding() {
    let ctx = context_with_icon_font();
    let mut state = CommandPaletteState::default();
    state.open(None);
    let mut bindings = ShortcutBindings::default();
    bindings.set(
        crate::app::shortcuts::ShortcutAction::NewTab,
        crate::app::shortcuts::ShortcutBinding::ctrl_shift(egui::Key::N),
    );
    let context = CommandContext {
        can_add_tab: true,
        ..Default::default()
    };
    for _ in 0..4 {
        let _ = ctx.run_ui(raw_input(egui::vec2(1200.0, 800.0)), |ui| {
            render_dialog(ui.ctx(), &mut state, &context, &bindings);
        });
    }
    let output = ctx.run_ui(raw_input(egui::vec2(1200.0, 800.0)), |ui| {
        render_dialog(ui.ctx(), &mut state, &context, &bindings);
    });
    let (_, details_clip) = text_bounds(&output, &t!("command_palette.command_details")).unwrap();
    for text in [
        t!(Command::NewTab.help_key()).to_string(),
        t!("command_palette.middle_folder").to_string(),
        t!(
            "command_palette.middle_folder_help",
            binding = "Ctrl+Shift+N"
        )
        .to_string(),
        t!("command_palette.available_status").to_string(),
    ] {
        let (bounds, _) = text_bounds(&output, &text).unwrap_or_else(|| panic!("missing {text}"));
        assert!(details_clip.expand(1.0).contains_rect(bounds), "{text}");
    }
    for key in ["Ctrl", "Shift", "N"] {
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == key && details_clip.contains(text.pos))
        }));
    }
}

#[test]
fn details_distinguish_keyboard_and_wheel_bindings_for_the_view_cycle() {
    use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
    let ctx = context_with_icon_font();
    let mut state = CommandPaletteState::default();
    state.open(None);
    state.query = t!(Command::Grid.label_key()).to_string();
    let mut bindings = ShortcutBindings::default();
    bindings.set(
        ShortcutAction::NextViewMode,
        ShortcutBinding::ctrl_shift(egui::Key::G),
    );
    let context = CommandContext::default();
    let render = |state: &mut CommandPaletteState| {
        ctx.run_ui(raw_input(egui::vec2(1200.0, 800.0)), |ui| {
            render_dialog(ui.ctx(), state, &context, &bindings);
        })
    };
    for _ in 0..4 {
        render(&mut state);
    }
    let output = render(&mut state);
    let (_, details_clip) = text_bounds(&output, &t!("command_palette.command_details")).unwrap();
    for label in [
        t!(Command::NextView.label_key()),
        t!(Command::PreviousView.label_key()),
        t!("command_palette.wheel_up"),
        t!("command_palette.view_cycle_note"),
        "Ctrl".into(),
        "Shift".into(),
        "G".into(),
    ] {
        assert!(
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == label.as_ref() && details_clip.contains(text.pos))
            }),
            "{label}"
        );
    }
}

#[test]
fn translated_chrome_is_available_in_every_supported_language() {
    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        for key in [
            "commands",
            "command_details",
            "all",
            "available_only",
            "available_status",
            "unavailable_status",
            "no_available",
            "no_available_hint",
            "no_matches_hint",
            "no_selection_details",
            "shortcuts",
            "additional_information",
            "show_details",
            "hide_details",
            "run",
            "description",
            "view_cycle_note",
        ] {
            let key = format!("command_palette.{key}");
            assert_ne!(t!(&key, locale = locale).as_ref(), key);
        }
    }
}

pub(super) fn raw_input(size: egui::Vec2) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    }
}

pub(super) fn text_bounds(
    output: &egui::FullOutput,
    expected: &str,
) -> Option<(egui::Rect, egui::Rect)> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == expected => Some((
            egui::Rect::from_min_size(text.pos, text.galley.size()),
            shape.clip_rect,
        )),
        _ => None,
    })
}

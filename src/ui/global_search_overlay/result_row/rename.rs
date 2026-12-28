use crate::app::global_search_state::{GlobalSearchRenameState, RenameFocus};
use eframe::egui;
use std::path::PathBuf;

pub(super) enum RenameInputAction {
    None,
    Cancel,
    Commit(PathBuf, String),
}

pub(super) fn render(
    ui: &mut egui::Ui,
    rename: &mut GlobalSearchRenameState,
    rect: egui::Rect,
    font: egui::FontId,
) -> RenameInputAction {
    // A tagged result can move when an earlier page finishes loading.
    let id = ui.make_persistent_id(("global_search_rename", &rename.path));
    if rename.focus != RenameFocus::Editing {
        // F2 may have been interrupted before the editor's first frame. Select
        // the stem before TextEdit handles the first character, never after it.
        if rename.focus == RenameFocus::SelectName {
            select_editable_name(ui, id, rename);
        }
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    let response = ui.put(
        rect,
        egui::TextEdit::singleline(&mut rename.text)
            .id(id)
            // Handle only fresh Enter presses below. TextEdit would otherwise
            // surrender focus on repeats carried over from the operation.
            .return_key(None)
            .font(font)
            .margin(egui::Margin::symmetric(3, 1)),
    );
    if rename.focus != RenameFocus::Editing {
        // The previous modal layer can still clear focus during widget registration.
        response.request_focus();
        rename.focus = RenameFocus::Editing;
    }

    let enter_pressed = ui.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    });
    if enter_confirms_rename(enter_pressed, response.has_focus(), response.lost_focus()) {
        response.surrender_focus();
        let new_name = rename.text.trim().to_string();
        if !new_name.is_empty() && new_name != rename.original_name {
            return RenameInputAction::Commit(PathBuf::from(&rename.path), new_name);
        }
        return RenameInputAction::Cancel;
    }
    if response.lost_focus() {
        return RenameInputAction::Cancel;
    }
    RenameInputAction::None
}

fn enter_confirms_rename(enter_pressed: bool, has_focus: bool, lost_focus: bool) -> bool {
    enter_pressed && (has_focus || lost_focus)
}

fn select_editable_name(ui: &egui::Ui, id: egui::Id, rename: &GlobalSearchRenameState) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let char_count = rename.text.chars().count();
    let select_end = if rename.is_dir {
        char_count
    } else {
        rename
            .text
            .rfind('.')
            .map(|byte_pos| rename.text[..byte_pos].chars().count())
            .filter(|&position| position > 0)
            .unwrap_or(char_count)
    };
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(select_end),
        )));
    state.store(ui.ctx(), id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::{GlobalSearchInteractionTarget, GlobalSearchState};
    use crate::ui::global_search_overlay::{keyboard, layout};

    #[test]
    fn interrupted_rename_keeps_cursor_and_accepts_text_on_first_resumed_frame() {
        for (duration, before_first_edit, held_enter) in [
            (1, false, false),
            (6, false, false),
            (6, true, false),
            (6, false, true),
            (6, true, true),
        ] {
            let ctx = egui::Context::default();
            let (tx, _) = std::sync::mpsc::channel();
            let (_, rx) = std::sync::mpsc::channel();
            let mut search = GlobalSearchState::new(tx, rx);
            search.interaction_target = GlobalSearchInteractionTarget::RenameInput;
            search.rename_state = Some(GlobalSearchRenameState {
                source_index: 1,
                path: "source/file.txt".into(),
                original_name: "file.txt".into(),
                text: "file.txt".into(),
                is_dir: false,
                focus: RenameFocus::SelectName,
            });
            let resume = 8 + duration;
            let expected = if before_first_edit {
                "bc.txt"
            } else {
                "abc.txt"
            };
            let enter = |pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let mut committed = None;
            for step in 0..resume + 4 {
                let events = match step {
                    5 if !before_first_edit => vec![egui::Event::Text("a".into())],
                    n if held_enter && n == resume - 1 => vec![enter(true)],
                    n if held_enter && n == resume => {
                        vec![enter(true), egui::Event::Text("b".into())]
                    }
                    n if held_enter && n == resume + 1 => vec![enter(true), enter(false)],
                    n if n == resume => vec![egui::Event::Text("b".into())],
                    n if n == resume + 2 => vec![egui::Event::Text("c".into())],
                    n if n == resume + 3 => vec![enter(true)],
                    _ => vec![],
                };
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |_| {
                        let covered = (8..resume).contains(&step);
                        if covered {
                            egui::Modal::new(egui::Id::new("operation")).show(&ctx, |ui| {
                                ui.button("Cancel").request_focus();
                            });
                        }
                        keyboard::sync_input_focus(&ctx, &mut search, covered);
                        if !covered {
                            layout::centered_modal_area(ctx.viewport_rect()).show(&ctx, |ui| {
                                if before_first_edit && step < 8 {
                                    return;
                                }
                                let rect = egui::Rect::from_min_size(
                                    ui.cursor().min,
                                    egui::vec2(400., 22.),
                                );
                                let rename = search.rename_state.as_mut().unwrap();
                                let action =
                                    render(ui, rename, rect, egui::FontId::proportional(14.));
                                match action {
                                    RenameInputAction::None => {}
                                    RenameInputAction::Commit(_, text) => {
                                        assert_eq!(step, resume + 3);
                                        assert!(!ui.ctx().egui_wants_keyboard_input());
                                        committed = Some(text);
                                    }
                                    RenameInputAction::Cancel => {
                                        panic!("Unexpected cancellation at {step}")
                                    }
                                }
                            });
                        }
                    },
                );
            }
            assert_eq!(committed.as_deref(), Some(expected));
        }
    }

    #[test]
    fn enter_confirms_after_singleline_input_loses_focus() {
        assert!(enter_confirms_rename(true, false, true));
        assert!(enter_confirms_rename(true, true, false));
        assert!(!enter_confirms_rename(false, false, true));
    }
}

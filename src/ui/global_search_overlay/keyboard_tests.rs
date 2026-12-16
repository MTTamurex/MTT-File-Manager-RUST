use super::*;
use mtt_search_protocol::SearchResultItem;

fn state() -> GlobalSearchState {
    let (tx, _) = std::sync::mpsc::channel();
    let (_, rx) = std::sync::mpsc::channel();
    let mut state = GlobalSearchState::new(tx, rx);
    state.results = [
        r"C:\Folder\file.txt",
        r"D:\Other\file.txt",
        r"C:\Folder\hidden.txt",
    ]
    .into_iter()
    .map(|path| SearchResultItem {
        name: "file.txt".into(),
        full_path: path.into(),
        is_dir: false,
        size: 1,
    })
    .collect();
    state.selected_indices.extend([0, 1, 2]);
    state
}

fn frame(
    modifiers: egui::Modifiers,
    events: Vec<egui::Event>,
    mut check: impl FnMut(&egui::Context),
) {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(
        egui::RawInput {
            modifiers,
            events,
            ..Default::default()
        },
        |ui| check(ui.ctx()),
    );
}

#[test]
fn search_batch_delete_keeps_origins_and_excludes_hidden_selection() {
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
        let mut state = state();
        frame(
            modifiers,
            vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: Some(egui::Key::Delete),
                pressed: true,
                repeat: false,
                modifiers,
            }],
            |ctx| {
                let action = selection_action(
                    &mut state,
                    &ShortcutBindings::default(),
                    ctx,
                    &RowOrder::from(vec![1, 0]),
                );
                let Some(ResultAction::Delete(paths, permanently)) = action else {
                    panic!("expected delete");
                };
                assert_eq!(permanently, modifiers.shift);
                assert_eq!(
                    paths,
                    [
                        PathBuf::from(r"D:\Other\file.txt"),
                        PathBuf::from(r"C:\Folder\file.txt")
                    ]
                );
                assert!(selection_action(
                    &mut state,
                    &ShortcutBindings::default(),
                    ctx,
                    &RowOrder::from(vec![1, 0])
                )
                .is_none());
            },
        );
    }
}

#[test]
fn search_batch_copy_and_cut_include_multiple_origins() {
    for cut in [false, true] {
        let mut state = state();
        frame(
            egui::Modifiers::CTRL,
            vec![if cut {
                egui::Event::Cut
            } else {
                egui::Event::Copy
            }],
            |ctx| {
                let action = selection_action(
                    &mut state,
                    &ShortcutBindings::default(),
                    ctx,
                    &RowOrder::from(vec![0, 1]),
                );
                let paths = match (cut, action) {
                    (true, Some(ResultAction::Cut(paths)))
                    | (false, Some(ResultAction::Copy(paths))) => paths,
                    _ => panic!("expected clipboard operation"),
                };
                assert_eq!(paths.len(), 2);
                assert_ne!(paths[0].parent(), paths[1].parent());
            },
        );
    }
}

#[test]
fn search_delete_never_falls_back_to_first_result_without_selection() {
    let mut state = state();
    state.selected_indices.clear();
    frame(egui::Modifiers::SHIFT, vec![egui::Event::Cut], |ctx| {
        assert!(selection_action(
            &mut state,
            &ShortcutBindings::default(),
            ctx,
            &RowOrder::from(vec![0, 1])
        )
        .is_none());
    });
}

#[test]
fn search_shift_delete_native_event_does_not_cut_files() {
    let mut state = state();
    frame(egui::Modifiers::SHIFT, vec![egui::Event::Cut], |ctx| {
        assert!(matches!(
            selection_action(
                &mut state,
                &ShortcutBindings::default(),
                ctx,
                &RowOrder::from(vec![0, 1])
            ),
            Some(ResultAction::Delete(_, true))
        ));
    });
}

#[test]
fn interrupted_query_recovers_focus_without_stealing_it_from_results() {
    for typing in [true, false] {
        let ctx = egui::Context::default();
        let mut search = state();
        search.focus_request = true;
        for step in 0..16 {
            let events = match step {
                4 => vec![egui::Event::Text("a".into())],
                12 => vec![egui::Event::Text("b".into())],
                15 => vec![egui::Event::Text("c".into())],
                _ => Vec::new(),
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| {
                    let interrupted = (6..=11).contains(&step);
                    if interrupted {
                        egui::Modal::new(egui::Id::new("operation")).show(&ctx, |ui| {
                            ui.button("Cancel").request_focus();
                        });
                    }
                    sync_input_focus(&ctx, &mut search, interrupted);
                    if interrupted {
                        return;
                    }
                    super::super::layout::centered_modal_area(ctx.viewport_rect()).show(
                        &ctx,
                        |ui| {
                            let input = ui.add(
                                egui::TextEdit::singleline(&mut search.query)
                                    .id_source("global_search_input"),
                            );
                            track_query_focus(&mut search, &input);
                            if !typing && step == 5 {
                                search.interaction_target = GlobalSearchInteractionTarget::Results;
                                input.surrender_focus();
                            }
                        },
                    );
                },
            );
        }
        assert_eq!(search.query, if typing { "abc" } else { "a" });
    }
}

#[test]
fn search_file_shortcuts_do_not_escape_focused_filter_text_fields() {
    let mut state = state();
    let mut text = String::new();
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
    });
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: Some(egui::Key::Delete),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            assert!(selection_action(
                &mut state,
                &ShortcutBindings::default(),
                ui.ctx(),
                &RowOrder::from(vec![0, 1])
            )
            .is_none());
        },
    );
}

#[test]
fn virtual_selection_actions_wait_until_every_selected_row_is_loaded() {
    let (tx, _) = std::sync::mpsc::channel();
    let (_, rx) = std::sync::mpsc::channel();
    let mut state = GlobalSearchState::new(tx, rx);
    state.everything_view =
        crate::app::global_search_state::everything_view::test_view(5_000, 0..10);
    // Row 4,000 was selected by range but never scrolled through.
    state.selected_indices.extend([3, 4_000]);
    assert!(!state.selection_loaded());
    let order = RowOrder::Rows(5_000);
    let key = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(egui::Modifiers::NONE, vec![key(egui::Key::Delete)], |ctx| {
        assert!(selection_action(&mut state, &ShortcutBindings::default(), ctx, &order).is_none());
        // The key is still consumed: it must not reach the main window.
        assert!(!ctx.input(|input| input.key_pressed(egui::Key::Delete)));
    });
    state.selected_indices.remove(&4_000);
    assert!(state.selection_loaded());
    frame(egui::Modifiers::NONE, vec![key(egui::Key::Delete)], |ctx| {
        assert!(matches!(
            selection_action(&mut state, &ShortcutBindings::default(), ctx, &order),
            Some(ResultAction::Delete(paths, false)) if paths.len() == 1
        ));
    });
}

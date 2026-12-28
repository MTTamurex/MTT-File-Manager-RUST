use super::*;
use crate::app::global_search_state::GlobalSearchTagFilter;
use crate::workers::global_search_worker::GlobalSearchRequest;
use mtt_search_protocol::search_pattern::SearchMode;
use std::sync::mpsc;

mod interaction;

fn state() -> (GlobalSearchState, mpsc::Receiver<GlobalSearchRequest>) {
    let (sender, requests) = mpsc::channel();
    let (_, receiver) = mpsc::channel();
    let mut search = GlobalSearchState::new(sender, receiver);
    search.active = true;
    search.query = "file".into();
    (search, requests)
}

#[test]
fn enter_saves_only_a_named_query() {
    for (name, query, expected) in [
        ("Files", "file", true),
        ("  ", "file", false),
        ("Files", "", false),
    ] {
        let ctx = settings_ui::context_with_icon_font();
        let (mut search, _) = state();
        search.query = query.into();
        search.saved.focus = true;
        search.saved.name = name.into();
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(form::render(ui, &mut search, &Tags::default(), 300.0), None);
        });
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                repeat: false,
                physical_key: None,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert_eq!(
                form::render(ui, &mut search, &Tags::default(), 300.0),
                expected.then_some(Command::Save)
            );
        });
    }
}

#[test]
fn committing_ime_text_and_holding_enter_do_not_save_the_search() {
    let ctx = settings_ui::context_with_icon_font();
    let (mut search, _) = state();
    search.saved.focus = true;
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Enter,
        pressed,
        repeat: false,
        physical_key: None,
        modifiers: egui::Modifiers::NONE,
    };
    let mut frame = |events| {
        let mut saved = false;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            saved = form::render(ui, &mut search, &Tags::default(), 300.0) == Some(Command::Save);
        });
        saved
    };
    assert!(!frame(vec![]));
    assert!(!frame(vec![
        key(true),
        egui::Event::Ime(egui::ImeEvent::Commit("字".into()))
    ]));
    assert!(!frame(vec![key(true)]));
    assert!(frame(vec![key(false), key(true)]));
    assert_eq!(search.saved.name, "字");
}

#[test]
fn back_first_cancels_removal_then_restores_the_query_editor() {
    let (mut search, _) = state();
    let ctx = egui::Context::default();
    search.saved.popup = Some(SavedPopup::Menu);
    search.saved.confirm_remove = Some(1);
    search.focus_request = false;
    search.interaction_target = GlobalSearchInteractionTarget::Results;
    back(&ctx, &mut search);
    assert!(search.saved.confirm_remove.is_none());
    assert_eq!(search.saved.popup, Some(SavedPopup::Menu));
    assert!(!search.focus_request);
    back(&ctx, &mut search);
    assert!(search.saved.popup.is_none());
    assert!(search.focus_request);
    assert_eq!(
        search.interaction_target,
        GlobalSearchInteractionTarget::SearchInput
    );
    assert_eq!(search.query, "file");
}

#[test]
fn an_unavailable_search_can_request_removal_but_needs_a_separate_confirmation() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut saved = SavedSearches::default();
    saved.entries.push(Entry {
        id: 1,
        name: "A".repeat(80),
        search: None,
    });
    let remove = std::cell::Cell::new(egui::Pos2::ZERO);
    let mut requested = false;
    let mut row = |ui: &mut egui::Ui| {
        ui.set_width(320.0);
        let top_left = ui.next_widget_position();
        remove.set(top_left + egui::vec2(320.0 - ToolButton::ICON_BUTTON_WIDTH / 2.0, 15.0));
        match list::row(ui, &saved, &Tags::default(), 0, true, false).0 {
            Some(Command::AskRemove(0)) => requested = true,
            Some(other) => panic!("unexpected command {other:?}"),
            None => {}
        }
        assert!(ui.min_rect().width() <= 321.0);
    };
    let _ = ctx.run_ui(Default::default(), &mut row);
    let click = |pos, pressed| egui::RawInput {
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    for pressed in [true, false] {
        let _ = ctx.run_ui(click(remove.get(), pressed), &mut row);
    }
    assert!(requested);
    saved.confirm_remove = Some(1);
    for (button, expected) in [
        (t!("tabs.save_group_cancel"), Command::Back),
        (t!("search.remove_saved"), Command::Remove(1)),
    ] {
        let output = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(320.0);
            assert_eq!(menu::render(ui, &mut saved, &Tags::default(), 340.0), None);
        });
        let position = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == button => {
                    Some(shape.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        let mut decision = None;
        for pressed in [true, false] {
            let _ = ctx.run_ui(click(position, pressed), |ui| {
                ui.set_width(320.0);
                decision = menu::render(ui, &mut saved, &Tags::default(), 340.0);
            });
        }
        assert_eq!(decision, Some(expected));
    }
}

#[test]
fn date_inputs_use_the_current_format_and_keep_both_local_day_boundaries() {
    use super::super::date_filter::{
        date_input_to_unix_ts, date_input_to_unix_ts_end_of_day, DateInputOrder,
    };
    let (mut search, _) = state();
    let order = DateInputOrder::YearMonthDay;
    search.created_after = date_input_to_unix_ts("2024-02-29", order);
    search.created_before = date_input_to_unix_ts_end_of_day("2024-03-03", order);
    let saved = SavedSearch::capture(&search);
    search.reset_advanced_filters();
    run(&mut search, &saved);
    assert!(search.created_after.is_some() && search.created_before.is_some());
    assert_eq!(
        date_input_to_unix_ts(
            &search.created_after_text,
            search.created_after_input_format
        ),
        saved.filters.created_after
    );
    assert_eq!(
        date_input_to_unix_ts_end_of_day(
            &search.created_before_text,
            search.created_before_input_format
        ),
        saved.filters.created_before
    );
}

#[test]
fn reapplying_a_search_cancels_stale_work_and_dispatches_from_the_start() {
    let (mut search, requests) = state();
    search.search_mode = SearchMode::Regex;
    search.drive_filter = 'D'.into();
    search.drive_filter.set('E', true);
    search.tag_filter = GlobalSearchTagFilter::Any;
    let saved = SavedSearch::capture(&search);
    search.reset_advanced_filters();
    search.search_mode = SearchMode::Text;
    search.select_single_result(2);
    search.scroll_offset_y = 123.0;
    search.regex_error = Some(RegexSearchError::InvalidPattern);
    let old = search.search_cancellation.clone();
    run(&mut search, &saved);
    assert!(old.is_cancelled());
    assert!(search.selected_indices.is_empty());
    assert!(search.regex_error.is_none());
    assert_eq!(search.scroll_offset_y, 0.0);
    assert_eq!(search.tag_filter, GlobalSearchTagFilter::Any);
    let ctx = egui::Context::default();
    for _ in 0..3 {
        query_dispatch::refilter_if_changed(&mut search, &ctx);
        query_dispatch::dispatch_if_due(&mut search, &ctx);
    }
    assert!(matches!(requests.try_recv().unwrap(),
        GlobalSearchRequest::Search { mode: SearchMode::Regex, filter, offset: 0, page: None, .. }
            if filter.drives.letters() == ['D', 'E']));
    assert!(requests.try_recv().is_err());
}

#[test]
fn reusing_a_filtered_everything_regex_dispatches_only_the_restored_options() {
    use crate::workers::global_search_worker::{SearchEngine, SearchSource};
    let (mut search, requests) = state();
    let ctx = egui::Context::default();
    search.engine = SearchEngine::Everything;
    search.search_mode = SearchMode::Regex;
    search.min_size_mb = Some(2);
    search.created_after = Some(1_700_000_000);
    let saved = SavedSearch::capture(&search);
    search.reset_advanced_filters();
    search.engine = SearchEngine::Mtt;
    search.query = "previous".into();
    query_dispatch::query_edited(&mut search);
    run(&mut search, &saved);
    for _ in 0..3 {
        query_dispatch::refilter_if_changed(&mut search, &ctx);
        query_dispatch::dispatch_if_due(&mut search, &ctx);
    }
    assert_eq!(SavedSearch::capture(&search), saved);
    assert!(
        matches!(requests.try_recv().unwrap(), GlobalSearchRequest::Search {
        source: SearchSource::Everything, query, mode: SearchMode::Regex, filter, offset: 0, ..
    } if query == "file" && filter.min_size_bytes == Some(2 * 1024 * 1024)
        && filter.created == (saved.filters.created_after, None))
    );
    assert!(requests.try_recv().is_err());
}

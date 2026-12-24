use super::*;
use crate::ui::components::cleanup_review_list::category_description;

#[test]
fn clicking_headers_changes_the_display_only_and_clicking_a_row_changes_that_file() {
    for size in [vec2(400., 260.), vec2(960., 720.)] {
        let mut state = review(6);
        let mut items = state.selection.candidates().to_vec();
        for (i, item) in items.iter_mut().enumerate() {
            item.size = (i + 1) as u64;
            item.modified_unix += (6 - i as u64) * 3600;
        }
        state.accept_scan_result(items, false);
        state.active_category = Some(Category::CrashDumps);
        let mut view = View::new(&state, size, 2.);
        let first = |view: &View| {
            view.texts()
                .filter(|(s, _)| s.ends_with(".tmp"))
                .min_by(|a, b| a.1.top().total_cmp(&b.1.top()))
                .unwrap()
                .0
                .to_owned()
        };
        assert_eq!(first(&view), "file00005.tmp");
        for (header, expected) in [
            (t!("list_view.name"), "file00002.tmp"),
            (t!("list_view.name"), "file00005.tmp"),
            (t!("export_listing.modified"), "file00002.tmp"),
            (t!("export_listing.modified"), "file00005.tmp"),
            (t!("list_view.size_col"), "file00005.tmp"),
            (t!("list_view.size_col"), "file00002.tmp"),
        ] {
            let actions = view.click(&state, view.find(&header).center());
            assert!(!actions.confirm && !actions.list.changes_selection());
            actions.list.apply(&mut state);
            view.frame(&state, vec![]);
            assert_eq!(first(&view), expected);
            assert_eq!(state.selection.selected_bytes(), 21);
        }
        let row = view.find("file00002.tmp");
        view.click(&state, row.center()).list.apply(&mut state);
        assert_eq!(state.selection.selected_bytes(), 18);
        assert!(state.selection.selected_items().iter().all(|c| c.size != 3));
        for category in [Category::UserTemp, Category::CrashDumps] {
            state.active_category = Some(category);
            view.frame(&state, vec![]);
        }
        assert_eq!(first(&view), "file00002.tmp");
    }
}

#[test]
fn hovering_an_inactive_category_explains_it_without_changing_the_active_description() {
    let mut state = review(2);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let active = category_description(Category::UserTemp);
    let other = category_description(Category::SystemTemp);
    view.find(&active);
    assert!(!view.texts().any(|(text, _)| text == other));
    let pos = view.find(&category_info(Category::SystemTemp).1).center();
    view.frame(&state, vec![Event::PointerMoved(pos)]);
    for _ in 0..4 {
        view.frame(&state, vec![]);
    }
    view.find(&active);
    view.find(&other);
    view.click(&state, pos).list.apply(&mut state);
    view.frame(&state, vec![Event::PointerGone]);
    view.frame(&state, vec![]);
    view.find(&other);
    view.find(&t!("cleanup.empty_category"));
    assert!(!view.texts().any(|(text, _)| text == active));
    assert_eq!(state.selection.selected_count(), 2);
}

#[test]
fn accessible_headers_announce_the_current_order_and_sort_without_toggling_items() {
    use egui::accesskit::{Action, ActionRequest, Role, SortDirection, TreeId};
    let mut state = review(2);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.ctx.enable_accesskit();
    view.frame(&state, vec![]);
    let update = view
        .output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap();
    let description = category_description(Category::UserTemp);
    assert!(update
        .nodes
        .iter()
        .any(|(_, node)| node.description() == Some(description.as_ref())));
    assert!(update.nodes.iter().any(|(_, node)| {
        node.role() == Role::Button && node.sort_direction() == Some(SortDirection::Descending)
    }));
    let hint = format!(
        "{} {} · {}",
        t!("export_listing.sort_by"),
        t!("list_view.name"),
        t!("search.sort_ascending")
    );
    let target = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(&hint))
        .unwrap()
        .0;
    let click = Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    });
    let action = view.frame(&state, vec![click]);
    assert!(!action.confirm && !action.list.changes_selection());
    action.list.apply(&mut state);
    view.frame(&state, vec![]);
    let update = view
        .output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap();
    assert!(update.nodes.iter().any(|(id, node)| {
        *id == target && node.sort_direction() == Some(SortDirection::Ascending)
    }));
    assert_eq!(state.selection.selected_count(), 2);
}

#[test]
fn scanning_distinguishes_reviewed_items_from_indexed_and_filtered_entries() {
    let mut state = CleanupState::new();
    state.begin_scan(0);
    state.review_categories = Category::ALL.to_vec();
    state.scan_started -= std::time::Duration::from_secs(65);
    {
        let mut p = state.scan_progress.lock().unwrap();
        p.category_index = Some(6);
        p.category_start = 40;
        p.category_indexed = Some(4000);
        p.examined = 125;
        p.entries_seen = 2;
        p.bytes_found = 4096;
    }
    let mut view = View::new(&state, vec2(800., 520.), 1.);
    view.find(&t!(
        "cleanup.scan_category",
        index = 7,
        total = 10,
        name = category_info(Category::DevelopmentCaches).1
    ));
    let checked = t!("cleanup.scan_checked", count = 125);
    let indexed = t!("cleanup.scan_indexed", count = 85, total = 4000);
    let found = t!("cleanup.scan_progress", count = 2, size = format_size(4096));
    let elapsed = t!("copy_engine.elapsed");
    let details = format!("{checked}\n{indexed}\n{found}\n{elapsed}: 1 ");
    assert!(view.texts().any(|(text, _)| text.starts_with(&details)));
    for estimate in [None, Some(10)] {
        state.scan_progress.lock().unwrap().category_indexed = estimate;
        view.frame(&state, vec![]);
        let actual = format!("{checked}\n{found}\n{elapsed}: ");
        assert!(view.texts().any(|(text, _)| text.starts_with(&actual)));
    }
    view.size = vec2(400., 260.);
    state.scan_progress.lock().unwrap().category_indexed = Some(4000);
    view.enlarge_text(&state);
    let cancel = view.find(&t!("cleanup.cancel"));
    assert!(cancel.bottom() < view.size.y);
    assert!(view.click(&state, cancel.center()).close);
}

use super::*;

fn copy_label(number: usize, total: usize) -> String {
    t!(
        "disk_analysis.dup_review_copy_number",
        number = number,
        total = total
    )
    .to_string()
}

#[test]
fn reopening_a_scrolled_comparison_shows_the_new_pair_from_the_top() {
    let mut view = View::new();
    view.size = vec2(780.0, 345.0);
    view.scan();
    let compare = t!("disk_analysis.dup_compare");
    view.click(&compare, 0);
    view.finish();
    let selector = copy_label(1, 3);
    let pos = view.rects(&selector)[0].center();
    view.scroll(pos, -700.0);
    assert!(view.rects(&selector).is_empty());
    assert_eq!(view.rects(&t!("disk_analysis.dup_delete_file")).len(), 2);
    view.state.duplicates.review.close();
    view.frame(vec![]);
    view.frame(vec![]);
    view.click(&compare, 1);
    view.finish();
    assert_eq!(view.state.duplicates.review.active_group, Some(1));
    assert_eq!(view.rects(&copy_label(1, 2)).len(), 1);
    assert_eq!(view.rects(&copy_label(2, 2)).len(), 1);
}

#[test]
fn the_remaining_pair_is_visible_when_the_worker_replaces_the_report() {
    let mut view = View::new();
    view.size = vec2(780.0, 345.0);
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    view.scroll(view.rects(&copy_label(1, 3))[0].center(), -700.0);
    assert_eq!(view.rects(&t!("disk_analysis.dup_delete_file")).len(), 2);

    // Simulate the worker's updated report and automatic reopening of the
    // surviving group without performing a file operation.
    let mut updated = (*report).clone();
    updated.groups[0].members = report.groups[0].members[1..].to_vec();
    let updated = Arc::new(updated);
    view.state.duplicates.report = Some(updated.clone());
    assert!(view.state.duplicates.review.open_group(&updated, 0));
    view.frame(vec![]);
    view.finish();
    assert_eq!(view.rects(&copy_label(1, 2)).len(), 1);
    assert_eq!(view.rects(&copy_label(2, 2)).len(), 1);
}

#[test]
fn the_last_copy_in_a_scrolled_selector_stays_selectable() {
    let mut view = View::with_sizes([4096; 32]);
    let report = view.scan();
    let group = &report.groups[0];
    let model = view.state.model.clone().unwrap();
    let option = |n: usize| {
        let idx = group.members[n - 1].idx;
        format!("{n} · {}", model.nodes[idx as usize].name)
    };
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    view.click(&copy_label(1, 32), 0);
    assert!(view.rects(&option(32)).is_empty());
    view.scroll(view.rects(&option(3))[0].center(), -1500.0);
    assert!(view.rects(&option(1)).is_empty());
    view.click(&option(32), 0);
    view.finish();
    assert_eq!(view.rects(&copy_label(32, 32)).len(), 1);
    assert!(view.state.duplicates.review.current(group.members[31].idx));
    view.click(&copy_label(32, 32), 0);
    assert_eq!(view.rects(&option(32)).len(), 1);
    view.click(&copy_label(32, 32), 0);
    view.click(&copy_label(2, 32), 0);
    assert_eq!(view.rects(&option(1)).len(), 1);
}

#[test]
fn opening_another_group_resets_the_scrolled_copy_list() {
    let mut view = View::with_sizes([8192; 24].into_iter().chain([4096; 24]));
    let report = view.scan();
    let model = view.state.model.clone().unwrap();
    let first = |group: usize| {
        let idx = report.groups[group].members[0].idx;
        format!("1 · {}", model.nodes[idx as usize].name)
    };
    for group in 0..2 {
        view.click(&t!("disk_analysis.dup_compare"), group);
        view.finish();
        view.click(&copy_label(1, 24), 0);
        assert_eq!(view.rects(&first(group)).len(), 1);
        view.scroll(view.rects(&first(group))[0].center(), -1200.0);
        assert!(view.rects(&first(group)).is_empty());
        view.click(&copy_label(1, 24), 0);
        view.state.duplicates.review.close();
        view.frame(vec![]);
        view.frame(vec![]);
    }
}

#[test]
fn both_selectors_match_the_paths_on_the_frame_that_swaps_the_pair() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let idx = report.groups[0].members[1].idx;
    let model = view.state.model.clone().unwrap();
    view.click(&copy_label(1, 3), 0);
    let option = format!("2 · {}", model.nodes[idx as usize].name);
    let pos = view.rects(&option)[0].center();
    for pressed in [true, false] {
        view.frame(pointer(pos, pressed));
    }
    let left = view.rects(&copy_label(2, 3));
    let right = view.rects(&copy_label(1, 3));
    assert_eq!((left.len(), right.len()), (1, 1));
    assert!(left[0].right() < right[0].left());
    assert!(view.rects(&model.path_of(idx))[0].left() < right[0].left());
    assert_eq!(view.rects(&t!("disk_analysis.dup_review_loading")).len(), 2);
}

#[test]
fn a_press_on_one_copy_cannot_activate_an_action_on_another() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let group = &report.groups[0];
    matrix_frame(&mut view, false, vec![]);
    let pos = view.rects(&t!("disk_analysis.copy_path"))[0].center();
    matrix_frame(&mut view, false, pointer(pos, true));
    assert!(view
        .state
        .duplicates
        .review
        .select_copy(0, group.members[2].idx));
    assert!(matrix_frame(&mut view, false, pointer(pos, false)).is_none());
}

#[test]
fn a_moved_delete_button_cannot_be_activated_at_its_old_position() {
    let mut view = View::new();
    view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let delete = t!("disk_analysis.dup_delete_file");
    matrix_frame(&mut view, false, vec![]);
    // The second column moves horizontally when the window narrows.
    let pos = view.rects(&delete)[1].center();
    matrix_frame(&mut view, false, pointer(pos, true));
    view.size.x = 760.0;
    let action = matrix_frame(&mut view, false, pointer(pos, false));
    assert!(view.rects(&delete)[1].right() < pos.x);
    assert!(action.is_none());
}

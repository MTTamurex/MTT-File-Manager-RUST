use super::*;

#[test]
fn a_wrapped_toolbar_with_an_invalid_limit_still_leaves_results_reachable() {
    let mut view = View::new();
    view.scan();
    view.state.duplicates.min_size_text = "0".into();
    view.size = vec2(760.0, 146.0);
    view.ctx.global_style_mut(|style| {
        for font in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style.text_styles.get_mut(&font).unwrap().size = 22.0;
        }
    });
    view.frame(vec![]);
    view.frame(vec![]);
    let read = view.rects(&t!("disk_analysis.dup_read_mode"))[0];
    let start = view.rects(&t!("disk_analysis.dup_start"))[0];
    assert!(read.bottom() < start.top());
    view.scroll(egui::pos2(360.0, 134.0), -700.0);
    let compare = t!("disk_analysis.dup_compare");
    let last = view.output.shapes.iter().rev().find_map(|shape| {
        let egui::Shape::Text(text) = &shape.shape else {
            return None;
        };
        (text.galley.text() == compare).then(|| {
            (
                shape.clip_rect,
                text.galley.rect.translate(text.pos.to_vec2()),
            )
        })
    });
    let (clip, label) = last.unwrap();
    assert!(clip.contains_rect(label), "{clip:?} clips {label:?}");
    view.click(&compare, view.rects(&compare).len() - 1);
    assert_eq!(view.state.duplicates.review.active_group, Some(1));
}

#[test]
fn reused_indices_from_another_snapshot_do_not_reopen_an_unrelated_group() {
    let mut first = View::new();
    first.scan();
    first.click(&t!("disk_analysis.dup_copies", count = 3), 0);
    let column = t!("disk_analysis.col_name");
    assert_eq!(first.rects(&column).len(), 1);
    let mut next = View::new();
    next.ctx = first.ctx;
    next.scan();
    assert!(next.rects(&column).is_empty());
}

#[test]
fn expansion_follows_the_group_when_a_new_minimum_changes_its_position() {
    let mut view = View::with_sizes([4096, 4096, 4096, 4096, 8192, 8192]);
    let report = view.scan();
    assert_eq!(report.groups[1].logical_size, 8192);
    let header = t!("disk_analysis.col_name");
    view.click(&t!("disk_analysis.dup_copies", count = 2), 0);
    view.click(&t!("disk_analysis.dup_copies", count = 4), 0);
    assert_eq!(view.rects(&header).len(), 2);
    view.click(&t!("disk_analysis.dup_copies", count = 4), 0);
    assert_eq!(view.rects(&header).len(), 1);
    view.state.duplicates.min_size_text = "8192".into();
    view.click(&t!("disk_analysis.dup_start"), 0);
    view.finish();
    assert_eq!(
        view.state.duplicates.report.as_ref().unwrap().groups.len(),
        1
    );
    assert_eq!(view.rects(&header).len(), 1);
    assert_eq!(view.rects("file-4.bin").len(), 1);
}

#[test]
fn expanded_row_keeps_its_context_actions_and_full_path() {
    let mut view = View::new();
    let report = view.scan();
    let group = &report.groups[0];
    view.click(
        &t!("disk_analysis.dup_copies", count = group.members.len()),
        0,
    );
    let idx = group.members[1].idx;
    let path = view.state.model.as_ref().unwrap().path_of(idx);
    let pos = view.rects(&path)[0].center();
    for pressed in [true, false] {
        view.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    view.frame(vec![]);
    view.frame(vec![]);
    assert_eq!(view.rects(&t!("disk_analysis.open_in_main_app")).len(), 1);
    assert_eq!(view.rects(&t!("disk_analysis.copy_path")).len(), 1);
    assert!(view.state.duplicates.review.active_group.is_none());
    assert!(view.state.selected.is_none());
}

#[test]
#[ignore = "large report: creates over two thousand temporary files"]
fn large_report_paints_only_visible_groups_and_members() {
    let sizes = (1..=1024)
        .flat_map(|n| [n, n])
        .chain(std::iter::repeat_n(4096, 256));
    let mut view = View::with_sizes(sizes);
    view.size = vec2(920.0, 380.0);
    let report = view.scan();
    assert_eq!(report.groups.len(), 1025);
    let compare = t!("disk_analysis.dup_compare");
    assert!((2..10).contains(&view.rects(&compare).len()));
    let header = t!(
        "disk_analysis.dup_copies",
        count = report.groups[0].members.len()
    );
    view.click(&header, 0);
    let visible = |view: &View| {
        view.output
            .shapes
            .iter()
            .filter(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().starts_with("file-"),
                _ => false,
            })
            .count()
    };
    assert!((2..12).contains(&visible(&view)));
    view.scroll(view.rects(&header)[0].center(), -700.0);
    assert!(view.rects(&header).is_empty());
    assert!((5..16).contains(&visible(&view)));
    assert!(Arc::ptr_eq(
        view.state.duplicates.report.as_ref().unwrap(),
        &report
    ));
}

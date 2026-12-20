use super::super::tests::{pointer, View};
use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::domain::icon_area::IconAreas;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::ui::{icon_pack, theme};

mod interaction;
mod keyboard;

// Render actions up to the UI boundary, without opening programs, writing
// the system clipboard, or dispatching a file operation.
fn matrix_frame(view: &mut View, busy: bool, events: Vec<egui::Event>) -> Option<matrix::Action> {
    let mut action = None;
    view.output = view.ctx.run_ui(view.input(events), |ui| {
        let state = &mut view.state;
        action = matrix::render(
            ui,
            &mut state.duplicates.review,
            busy,
            state.duplicates.report.as_ref().unwrap(),
            state.model.as_ref().unwrap(),
            false,
        );
    });
    action
}

#[test]
fn comparison_is_centered_on_open_and_reopen_without_pinning_its_position() {
    let ctx = egui::Context::default();
    for frame in 0..3 {
        let _ = ctx.run_ui(Default::default(), |ui| {
            let window = comparison_window(ui.ctx(), frame == 0)
                .show(ui.ctx(), |ui| {
                    ui.label("Example copy");
                })
                .unwrap();
            assert!(
                window
                    .response
                    .rect
                    .center()
                    .distance(ctx.viewport_rect().center())
                    < 2.0
            );
            assert!(window.inner.is_some());
        });
    }
    let moved = ctx.viewport_rect().center() + egui::vec2(80.0, 60.0);
    let _ = ctx.run_ui(Default::default(), |ui| {
        comparison_window(ui.ctx(), false)
            .movable(false)
            .current_pos(moved)
            .show(ui.ctx(), |ui| {
                ui.label("Example copy");
            });
    });
    let _ = ctx.run_ui(Default::default(), |ui| {
        let window = comparison_window(ui.ctx(), false)
            .show(ui.ctx(), |ui| {
                ui.label("Example copy");
            })
            .unwrap();
        assert!(window.response.rect.center().distance(moved) < 2.0);
    });
    for _ in 0..2 {
        let _ = ctx.run_ui(Default::default(), |_| {});
    }
    let _ = ctx.run_ui(Default::default(), |ui| {
        let window = comparison_window(ui.ctx(), true)
            .show(ui.ctx(), |ui| {
                ui.label("Example copy");
            })
            .unwrap();
        assert!(
            window
                .response
                .rect
                .center()
                .distance(ctx.viewport_rect().center())
                < 2.0
        );
    });
}

#[test]
fn matrix_keeps_long_paths_and_properties_aligned_across_themes_and_packs() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let group = &report.groups[0];
    let paths = [0, 1].map(|i| {
        view.state
            .model
            .as_ref()
            .unwrap()
            .path_of(group.members[i].idx)
    });
    for (width, dpi) in [(920.0, 1.0), (620.0, 1.5), (340.0, 2.0)] {
        view.size = vec2(width, 1800.0);
        view.dpi = dpi;
        for mode in [
            ThemeMode::Light,
            ThemeMode::Dark,
            ThemeMode::DarkDeep,
            ThemeMode::GitHubDark,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
            ThemeMode::System,
        ] {
            theme::apply_viewer_visuals(&view.ctx, mode);
            for pack in IconPack::ALL {
                icon_pack::remember(
                    &view.ctx,
                    IconStyle {
                        pack,
                        ..Default::default()
                    },
                    IconAreas::ALL,
                );
                matrix_frame(&mut view, false, vec![]);
                let [left, right] = paths.each_ref().map(|p| view.rects(p)[0]);
                let status = view.rects(&t!("disk_analysis.dup_review_current"));
                let open = view.rects(&t!("disk_analysis.open_in_main_app"));
                let delete = view.rects(&t!("disk_analysis.dup_delete_file"));
                assert_eq!(view.ctx.pixels_per_point(), dpi);
                assert_eq!(left.top(), right.top());
                assert!(left.right() < right.left() && right.right() <= width);
                assert_eq!(status.len(), 2);
                assert_eq!(status[0].top(), status[1].top());
                assert!(left.bottom().max(right.bottom()) < status[0].top());
                assert_eq!(
                    view.rects(&t!("disk_analysis.dup_review_modified")).len(),
                    1
                );
                assert!(view.rects(&t!("disk_analysis.dup_review_different")).len() >= 2);
                assert_eq!((open.len(), delete.len()), (2, 2));
                let button = |label: egui::Rect| {
                    view.output
                        .shapes
                        .iter()
                        .rev()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r)
                                if r.stroke.width > 0.0 && r.rect.contains(label.center()) =>
                            {
                                Some(r.rect)
                            }
                            _ => None,
                        })
                        .expect("button border")
                };
                for slot in 0..2 {
                    let open = button(open[slot]);
                    let delete = button(delete[slot]);
                    assert!(open.bottom() < delete.top());
                    assert_eq!(open.x_range(), delete.x_range());
                }
                assert!(button(delete[0]).right() < button(delete[1]).left());
                assert!(button(delete[1]).right() <= width);
                assert!(!view.state.duplicates.review.is_pending());
            }
        }
    }
}

#[test]
fn resizing_keeps_warnings_visible_while_long_values_scroll() {
    let mut view = View::new();
    view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    for (width, height) in [(790.0, 520.0), (370.0, 470.0), (760.0, 600.0)] {
        view.size = vec2(width, height);
        view.frame(vec![]);
        view.frame(vec![]);
        let first = view.rects(&t!("disk_analysis.dup_review_freshness"))[0];
        let second = view.rects(&t!("disk_analysis.dup_review_allocation_note"))[0];
        assert!(first.bottom() < second.top());
        assert!(second.bottom() <= height && first.right().max(second.right()) <= width);
        assert!(!view.state.duplicates.review.is_pending());
    }
}

#[test]
fn timestamps_in_the_same_minute_show_which_seconds_differ() {
    use crate::infrastructure::windows::formatting::format_date;
    use std::time::{Duration, UNIX_EPOCH};

    let dir = tempfile::tempdir().unwrap();
    let minute = 1_700_000_040;
    let names = vec!["first.bin".to_string(), "second.bin".to_string()];
    for (name, seconds) in names.iter().zip([10, 20]) {
        let file = std::fs::File::create(dir.path().join(name)).unwrap();
        file.set_len(4096).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(minute + seconds))
            .unwrap();
    }
    let mut view = View::from_files(dir, names);
    view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    for seconds in [10, 20] {
        assert_eq!(
            view.rects(&format!("{}:{seconds}", format_date(minute)))
                .len(),
            1
        );
    }
}

#[test]
fn selectors_swap_members_and_refresh_reports_real_changes_only_on_request() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let group = &report.groups[0];
    let model = view.state.model.clone().unwrap();
    let entries = |view: &View| {
        view.state
            .duplicates
            .review
            .entries
            .each_ref()
            .map(|e| e.as_ref().unwrap().idx)
    };
    let [first, second, third] = [0, 1, 2].map(|i| group.members[i].idx);
    assert_eq!(entries(&view), [first, second]);
    for key in [
        "disk_analysis.dup_review_freshness",
        "disk_analysis.dup_review_allocation_note",
    ] {
        assert_eq!(view.rects(&t!(key)).len(), 1);
    }
    for (from, to, expected) in [(1, 3, [third, second]), (2, 3, [second, third])] {
        view.click(
            &t!(
                "disk_analysis.dup_review_copy_number",
                number = from,
                total = group.members.len()
            ),
            0,
        );
        let idx = group.members[to - 1].idx;
        view.click(&format!("{to} · {}", model.nodes[idx as usize].name), 0);
        view.finish();
        assert_eq!(entries(&view), expected);
    }
    std::fs::rename(model.path_of(second), view.dir.path().join("moved.bin")).unwrap();
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(model.path_of(third))
        .unwrap()
        .write_all(&[1])
        .unwrap();
    view.frame(vec![]);
    assert!(view.state.duplicates.review.current(second));
    assert!(view.state.duplicates.review.current(third));
    view.click(&t!("disk_analysis.dup_review_refresh"), 0);
    assert!(view.state.duplicates.review.is_pending());
    assert_eq!(view.rects(&t!("disk_analysis.dup_review_loading")).len(), 2);
    view.finish();
    let missing = view.rects(&t!("disk_analysis.dup_review_missing"))[0];
    let changed = view.rects(&t!("disk_analysis.dup_review_changed"))[0];
    assert!(missing.right() < changed.left());
    assert!(Arc::ptr_eq(
        view.state.duplicates.report.as_ref().unwrap(),
        &report
    ));
}

#[test]
fn each_action_targets_its_column_without_dispatching_external_operations() {
    let mut view = View::new();
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    let group = &report.groups[0];
    let model = view.state.model.clone().unwrap();
    for busy in [false, true] {
        matrix_frame(&mut view, busy, vec![]);
        for label in [
            t!("disk_analysis.open_in_main_app"),
            t!("disk_analysis.copy_path"),
            t!("disk_analysis.dup_delete_file"),
        ] {
            let buttons = view.rects(&label);
            assert_eq!(buttons.len(), 2);
            for (slot, button) in buttons.into_iter().enumerate() {
                let idx = group.members[slot].idx;
                let expected = if label == t!("disk_analysis.open_in_main_app") {
                    Some(matrix::Action::Open(model.path_of(idx)))
                } else if label == t!("disk_analysis.copy_path") {
                    Some(matrix::Action::CopyPath(model.path_of(idx)))
                } else {
                    (!busy).then_some(matrix::Action::Delete(idx))
                };
                matrix_frame(&mut view, busy, pointer(button.center(), true));
                assert!(matrix_frame(&mut view, busy, pointer(button.center(), false)) == expected);
            }
        }
    }
    assert!(!view.state.duplicates.deletion.is_open());
}

#[test]
fn linked_images_keep_their_previews_and_warnings_and_cannot_delete_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let names: Vec<_> = (0..3).map(|i| format!("image-{i}.png")).collect();
    let [first, linked, independent] = [0, 1, 2].map(|i| dir.path().join(&names[i]));
    image::RgbaImage::new(24, 16).save(&first).unwrap();
    std::fs::hard_link(&first, linked).unwrap();
    std::fs::copy(first, independent).unwrap();
    let mut view = View::from_files(dir, names);
    let report = view.scan();
    view.click(&t!("disk_analysis.dup_compare"), 0);
    view.finish();
    assert!(report.groups[0].has_hardlinks);
    assert_eq!(view.rects(&t!("disk_analysis.dup_review_preview")).len(), 1);
    assert_eq!(
        view.rects(&t!("disk_analysis.dup_review_hardlinks")).len(),
        3
    );
    let textures = |v: &View| {
        v.state
            .duplicates
            .review
            .entries
            .each_ref()
            .map(|e| e.as_ref().unwrap().texture.as_ref().unwrap().id())
    };
    let before = textures(&view);
    matrix_frame(&mut view, false, vec![]);
    let pos = view.rects(&t!("disk_analysis.dup_delete_file"))[0].center();
    for pressed in [true, false] {
        let action = matrix_frame(&mut view, false, pointer(pos, pressed));
        assert!(action.is_none());
    }
    assert_eq!(textures(&view), before);

    // One copy has a third path in the report. Its warning follows that
    // column when the two visible members swap; the group note stays put.
    let members = &report.groups[0].members;
    for (slot, linked_slot) in [(1, 0), (0, 1)] {
        assert!(view
            .state
            .duplicates
            .review
            .select_copy(slot, members[2].idx));
        view.frame(vec![]);
        view.finish();
        let notes = view.rects(&t!("disk_analysis.dup_review_hardlinks"));
        assert_eq!(notes.len(), 2);
        let statuses = view.rects(&t!("disk_analysis.dup_review_current"));
        assert_eq!(notes[0].left(), statuses[linked_slot].left());
        assert!(notes[0].bottom() < statuses[linked_slot].top());
        assert!(notes[1].top() > statuses[linked_slot].bottom());
    }
}

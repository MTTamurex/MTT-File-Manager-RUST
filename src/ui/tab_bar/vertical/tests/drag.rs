use super::*;

#[test]
fn drag_uses_row_midpoints_and_an_outside_release_detaches_the_tab() {
    for compact in [true, false] {
        let mut f = Fixture::new(4);
        f.compact = compact;
        f.frame(vec![]);
        let start = f.row(0).center();
        let end = f.row(2).center() + vec2(0.0, 6.0);
        for outside in [false, true] {
            f.frame(vec![Event::PointerMoved(start)]);
            f.frame(vec![pointer(start, PointerButton::Primary, true)]);
            f.frame(vec![Event::PointerMoved(end)]);
            f.frame(vec![]);
            crate::ui::tab_bar::detach::set_test_pointer(&f.ctx, outside, false);
            let action = f.frame(vec![pointer(end, PointerButton::Primary, false)]);
            assert!(matches!(
                (outside, action),
                (false, TabBarAction::MoveTab { from: 0, gap: 3 })
                    | (true, TabBarAction::DetachTab(0))
            ));
        }
    }
}

#[test]
fn folder_drops_use_the_hovered_location_or_open_new_tabs_in_free_space() {
    for compact in [false, true] {
        let mut f = Fixture::new(2);
        f.compact = compact;
        f.manager.tabs[1].path = r"D:\".into();
        f.dragging = true;
        f.frame(vec![]);
        let start = pos2(350.0, 125.0);
        let row = f.row(1).center();
        for end in [row, row + vec2(0.0, ROW + GAP), row + vec2(0.0, 180.0)] {
            f.frame(vec![
                Event::PointerMoved(start),
                pointer(start, PointerButton::Primary, true),
            ]);
            f.frame(vec![Event::PointerMoved(end)]);
            let action = f.frame(vec![pointer(end, PointerButton::Primary, false)]);
            if end == row {
                assert!(
                    matches!(action, TabBarAction::DropItemsTo(ref path) if path == r"D:\"),
                    "{action:?}"
                );
            } else {
                assert!(
                    matches!(action, TabBarAction::OpenDraggedFolders),
                    "{action:?}"
                );
            }
        }
    }
}

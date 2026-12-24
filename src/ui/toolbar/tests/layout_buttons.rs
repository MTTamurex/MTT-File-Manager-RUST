use super::*;
use crate::app::sidebar_mode::SidebarMode;

const SIDEBAR: Pos2 = Pos2::new(28.0, 15.0);
/// The details button ends 4 px from the edge of the 1000 px toolbar.
const DETAILS: Pos2 = Pos2::new(982.0, 15.0);
const DUAL_PANEL: Pos2 = Pos2::new(946.0, 15.0);

fn buttons() -> Option<LayoutButtons> {
    Some(LayoutButtons {
        sidebar_mode: SidebarMode::Normal,
        dual_panel: false,
    })
}

fn click(state: &mut ToolbarTestState, pos: Pos2) -> Option<ToolbarAction> {
    state.render(vec![Event::PointerMoved(pos)]);
    let mut action = None;
    for pressed in [true, false] {
        action = state.render(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    action
}

#[test]
fn layout_buttons_work_from_the_navigation_bar_only_when_it_owns_them() {
    let mut state = ToolbarTestState {
        layout_buttons: buttons(),
        ..Default::default()
    };
    state.render(Vec::new());
    assert!(matches!(
        click(&mut state, SIDEBAR),
        Some(ToolbarAction::CycleSidebarMode)
    ));
    assert!(matches!(
        click(&mut state, DUAL_PANEL),
        Some(ToolbarAction::ToggleDualPanel)
    ));
    assert!(matches!(
        click(&mut state, DETAILS),
        Some(ToolbarAction::TogglePreviewPanel)
    ));

    state.layout_buttons = None;
    state.render(Vec::new());
    for pos in [SIDEBAR, DUAL_PANEL] {
        assert!(!matches!(
            click(&mut state, pos),
            Some(ToolbarAction::CycleSidebarMode | ToolbarAction::ToggleDualPanel)
        ));
    }
    assert!(matches!(
        click(&mut state, DETAILS),
        Some(ToolbarAction::TogglePreviewPanel)
    ));
}

#[test]
fn a_layout_button_click_also_dismisses_the_address_editor() {
    for (pos, sidebar) in [(SIDEBAR, true), (DUAL_PANEL, false)] {
        let mut state = ToolbarTestState {
            layout_buttons: buttons(),
            path_input: r"C:\Folder".into(),
            is_editing_path: true,
            address_bar_focus_request: true,
            ..Default::default()
        };
        state.render(Vec::new());
        state.render(vec![Event::PointerMoved(pos)]);
        let actions: Vec<_> = [true, false]
            .into_iter()
            .filter_map(|pressed| {
                state.render(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }])
            })
            .collect();
        assert!(
            actions.iter().any(|action| if sidebar {
                matches!(action, ToolbarAction::CycleSidebarMode)
            } else {
                matches!(action, ToolbarAction::ToggleDualPanel)
            }),
            "{actions:?}"
        );
    }
}

#[test]
fn moving_the_layout_buttons_keeps_focus_and_typing_in_the_search_field() {
    let mut state = ToolbarTestState::default();
    state.render(Vec::new());
    click(&mut state, Pos2::new(800.0, 15.0));
    state.render(vec![Event::Text("a".into())]);
    assert_eq!(state.search_query, "a");
    let focused = state.ctx.memory(|memory| memory.focused());
    assert!(focused.is_some());

    for (layout_buttons, typed) in [(buttons(), "ab"), (None, "abc")] {
        state.layout_buttons = layout_buttons;
        state.render(Vec::new());
        assert_eq!(state.ctx.memory(|memory| memory.focused()), focused);
        state.render(vec![Event::Text(typed[typed.len() - 1..].into())]);
        assert_eq!(state.search_query, typed);
    }
}

#[test]
fn layout_buttons_share_the_row_height_and_centre_of_the_other_buttons() {
    let mut state = ToolbarTestState::default();
    let hover = |state: &mut ToolbarTestState, pos: Pos2| {
        // A hovered button paints its background over its own bounds.
        state.render(vec![Event::PointerMoved(pos)]);
        state.render(Vec::new());
        state
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(pos) && rect.rect.width() == rect.rect.height() =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("hovered button background")
    };
    state.render(Vec::new());
    let details = hover(&mut state, DETAILS);

    state.layout_buttons = buttons();
    state.render(Vec::new());
    assert_eq!(hover(&mut state, DETAILS), details);
    assert_eq!(hover(&mut state, DUAL_PANEL).y_range(), details.y_range());
    let sidebar = hover(&mut state, SIDEBAR);
    assert_eq!(sidebar.center(), SIDEBAR);
    assert_eq!(sidebar.center().y, details.center().y);
}

/// Where the navigation buttons end, and where the address field starts.
fn navigation_end_and_address_start(state: &mut ToolbarTestState, width: f32) -> (f32, f32) {
    state.width = width;
    state.render(Vec::new());
    // The first separator closes the navigation group.
    let end = state.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => Some(points[0].x),
        _ => None,
    });
    // Both text fields are 26 px high, with the address on the left.
    let start = state
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.rect.height() == 26.0 => Some(rect.rect.left()),
            _ => None,
        })
        .reduce(f32::min);
    (end.expect("separator"), start.expect("address field"))
}

#[test]
fn layout_buttons_never_push_the_address_field_over_the_navigation_buttons() {
    // From the centre of a separator to the widget after it.
    const GAP: f32 = 11.0;
    let mut without = ToolbarTestState::default();
    let mut with = ToolbarTestState {
        layout_buttons: buttons(),
        ..Default::default()
    };
    // An 800 px window has only 400 points at the largest interface scale.
    for width in (384..=1000).map(|width| width as f32) {
        let (end, start) = navigation_end_and_address_start(&mut without, width);
        let (moved_end, moved_start) = navigation_end_and_address_start(&mut with, width);
        assert!(
            moved_start - moved_end >= (start - end).min(GAP),
            "{width}: address at {moved_start}, navigation until {moved_end}"
        );
        if width >= 600.0 {
            assert!(moved_end > end, "{width}: buttons left out of a wide bar");
        }
    }
}

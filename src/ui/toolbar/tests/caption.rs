use super::*;
use crate::ui::tab_bar::{TabBarAction, CAPTION_TEST};

#[test]
fn integrated_address_and_search_fit_before_caption_controls() {
    let _guard = CAPTION_TEST.lock();
    for (width, scale) in [
        (400.0, 2.0),
        (520.0, 1.75),
        (640.0, 1.25),
        (800.0, 1.0),
        (1024.0, 1.25),
        (1200.0, 1.5),
        (1440.0, 2.0),
        (1920.0, 1.0),
    ] {
        let mut state = ToolbarTestState {
            integrated: true,
            width,
            scale,
            ..Default::default()
        };
        state.render(vec![]);
        let mut fields = state
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.rect.height() == INPUT_HEIGHT => Some(r.rect),
                _ => None,
            })
            .collect::<Vec<_>>();
        fields.dedup();
        let [search, address] = fields[..] else {
            panic!("Unexpected fields at {width}: {fields:?}")
        };
        assert!(
            address.left() >= 40.0 && address.width() >= 63.0,
            "{width}: {address:?}"
        );
        assert!(address.right() < search.left());
        assert_eq!(address.center().y, 23.0);
        assert_eq!(search.center().y, 23.0);
        assert!(
            search.right() <= width - 3.0 * 30.0 - 24.0 - 3.0 * 28.0,
            "{width}: {fields:?}"
        );
        assert!((86.0..=240.0).contains(&search.width()));
        if width >= 1200.0 {
            assert!(search.width() >= 180.0);
        }
        if width >= 1440.0 {
            assert!(address.width() > search.width());
        }
        click(&mut state, search.center());
        state.render(vec![Event::Text("query".into())]);
        assert_eq!(state.search_query, "query", "width {width}");
        assert!(matches!(
            click(&mut state, search.right_center() - egui::vec2(14., 0.)),
            Some(ToolbarAction::ToggleSearchSubfolders)
        ));
        assert!(matches!(
            click(&mut state, search.right_center() - egui::vec2(38., 0.)),
            Some(ToolbarAction::Search(text)) if text.is_empty()
        ));
        assert!(matches!(state.window_action, Some(TabBarAction::None)));
    }
}

#[test]
fn large_font_editors_fit_the_caption_at_minimum_width() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        integrated: true,
        width: 400.0,
        scale: 2.0,
        search_query: "query".into(),
        path_input: r"C:\Folder\Subfolder".into(),
        ..Default::default()
    };
    let mut fonts = crate::app::init_workers::font_definitions_with_embedded_icons();
    crate::ui::fonts::install_system_fonts(&mut fonts);
    crate::ui::fonts::sizing::apply(&mut fonts, crate::ui::fonts::sizing::MAX);
    state.ctx.set_fonts(fonts);
    focus_local_search(&state.ctx);
    for editing in [false, true] {
        state.is_editing_path = editing;
        state.address_bar_focus_request = editing;
        state.render(vec![]);
        let id = state.ctx.memory(|m| m.focused()).unwrap();
        let rect = state.ctx.read_response(id).unwrap().rect;
        assert!(rect.top() >= 7.0 && rect.bottom() <= 39.0, "{rect:?}");
        assert!(rect.width() >= 24.0);
        assert_eq!(id == egui::Id::new("address_edit"), editing);
    }
}

#[test]
fn changing_tab_orientation_preserves_address_focus_and_selection() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        is_editing_path: true,
        address_bar_focus_request: true,
        path_input: r"C:\".into(),
        ..Default::default()
    };
    state.render(vec![]);
    let focused = state.ctx.memory(|m| m.focused()).unwrap();
    let selection = state.selection();
    for (integrated, width) in [(true, 800.0), (true, 400.0), (false, 800.0)] {
        state.integrated = integrated;
        state.width = width;
        assert!(state.render(vec![]).is_none());
        assert!(state.ctx.memory(|m| m.has_focus(focused)));
        assert_eq!(state.selection(), selection);
        assert_eq!(state.path_input, r"C:\");
    }
}

#[test]
fn the_integrated_row_keeps_sidebar_and_dual_pane_when_the_command_bar_is_hidden() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        integrated: true,
        width: 800.0,
        layout_buttons: Some(LayoutButtons {
            sidebar_mode: crate::app::sidebar_mode::SidebarMode::Normal,
            dual_panel: false,
        }),
        ..Default::default()
    };
    state.render(vec![]);
    assert!(matches!(
        click(&mut state, Pos2::new(28.0, 23.0)),
        Some(ToolbarAction::CycleSidebarMode)
    ));
    assert!(matches!(
        click(&mut state, Pos2::new(592.0, 23.0)),
        Some(ToolbarAction::ToggleDualPanel)
    ));
    assert!(matches!(state.window_action, Some(TabBarAction::None)));
}

#[test]
fn window_controls_remain_reachable_beyond_commands_and_drag_strip() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        integrated: true,
        ..Default::default()
    };
    state.render(vec![]);
    assert!(click(&mut state, Pos2::new(830.0, 23.0)).is_none());
    assert!(matches!(state.window_action, Some(TabBarAction::None)));
    for (x, index) in [(885.0, 1), (931.0, 2), (977.0, 3)] {
        click(&mut state, Pos2::new(x, 23.0));
        assert!(matches!(
            (index, &state.window_action),
            (1, Some(TabBarAction::Minimize))
                | (2, Some(TabBarAction::ToggleMaximize))
                | (3, Some(TabBarAction::CloseApp))
        ));
    }
}

#[test]
fn win32_caption_and_resize_borders_exclude_all_navigation_controls() {
    use crate::infrastructure::windows::window_subclass::{clear_caption_drag_region, test_hit};
    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HTCAPTION, HTCLIENT, HTRIGHT, HTTOP, WS_POPUP,
    };

    let _guard = CAPTION_TEST.lock();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut state = ToolbarTestState {
            integrated: true,
            scale,
            ..Default::default()
        };
        // A hidden borderless window on the negative side of the desktop.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("Test"),
                WS_POPUP,
                -2300,
                -900,
                (state.width * scale) as i32,
                800,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        state.render(vec![]);
        for (x, y, expected) in [
            (20, 23, HTCLIENT),
            (305, 23, HTCLIENT),
            (690, 23, HTCLIENT),
            (779, 23, HTCLIENT),
            (830, 23, HTCAPTION),
            (885, 23, HTCLIENT),
            (931, 23, HTCLIENT),
            (977, 23, HTCLIENT),
            (830, 1, HTTOP),
            (830, 48, HTCLIENT),
            (999, 23, HTRIGHT),
        ] {
            let mut point = POINT {
                x: (x as f32 * scale) as i32,
                y: (y as f32 * scale) as i32,
            };
            assert!(unsafe { ClientToScreen(hwnd, &mut point) }.as_bool());
            let pos = LPARAM(((point.y as u16 as isize) << 16) | point.x as u16 as isize);
            assert_eq!(
                test_hit(hwnd, pos).0,
                expected as isize,
                "{x} {y} at {scale}"
            );
        }
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }
    clear_caption_drag_region();
}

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
            vertical: true,
            integrated: true,
            width,
            scale,
            ..Default::default()
        };
        state.render(vec![]);
        let (address, search) = state.address_and_search();
        assert!(
            address.left() >= 40.0 && address.width() >= 63.0,
            "{width}: {address:?}"
        );
        assert_eq!(address.center().y, 23.0);
        assert_eq!(search.center().y, 23.0);
        assert!(
            search.right() <= width - 3.0 * 30.0 - 24.0 - 3.0 * 28.0,
            "{width}: {search:?}"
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
fn integrated_commands_use_the_full_navigation_row_with_horizontal_tabs() {
    let _guard = CAPTION_TEST.lock();
    for width in [400.0, 640.0, 800.0, 1440.0] {
        let mut state = ToolbarTestState {
            integrated: true,
            width,
            ..Default::default()
        };
        let mut search = |vertical| {
            state.vertical = vertical;
            state.render(vec![]);
            assert_eq!(state.window_action.is_some(), vertical);
            let (_, rect) = state.address_and_search();
            assert_eq!(rect.center().y, 23.);
            rect
        };
        let horizontal = search(false);
        let vertical = search(true);
        // On wide windows the reclaimed space all goes to the address field.
        if width == 1440.0 {
            assert!(horizontal.right() - vertical.right() > 200.);
        }
        assert_eq!(search(false), horizontal);
        assert!(matches!(
            click(&mut state, horizontal.right_center() - egui::vec2(14., 0.)),
            Some(ToolbarAction::ToggleSearchSubfolders)
        ));
    }
}

#[test]
fn large_font_editors_fit_the_caption_at_minimum_width() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        vertical: true,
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
    for (vertical, integrated, width) in [
        (false, true, 800.0),
        (true, true, 400.0),
        (true, false, 400.0),
        (false, false, 800.0),
    ] {
        state.vertical = vertical;
        state.integrated = integrated;
        state.width = width;
        assert!(state.render(vec![]).is_none());
        assert!(state.ctx.memory(|m| m.has_focus(focused)));
        assert_eq!(state.selection(), selection);
        assert_eq!(state.path_input, r"C:\");
    }
}

#[test]
fn both_layouts_keep_sidebar_and_dual_pane_when_the_command_bar_is_hidden() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        layout_buttons: Some(LayoutButtons {
            sidebar_mode: crate::app::sidebar_mode::SidebarMode::Normal,
            dual_panel: false,
        }),
        ..Default::default()
    };
    for integrated in [false, true] {
        state.integrated = integrated;
        for (vertical, width, dual_x) in [
            (true, 800., 592.),
            (true, 400., 270.),
            (false, 400., 378.),
            (false, 800., 778.),
        ] {
            state.vertical = vertical;
            state.width = width;
            state.render(vec![]);
            let (address, search) = state.address_and_search();
            assert!(address.width() >= 64. && search.width() >= 86.);
            assert!(search.right() <= dual_x - 14.);
            assert!(matches!(
                click(&mut state, Pos2::new(28., 23.)),
                Some(ToolbarAction::CycleSidebarMode)
            ));
            assert!(matches!(
                click(&mut state, Pos2::new(dual_x, 23.)),
                Some(ToolbarAction::ToggleDualPanel)
            ));
            assert!(matches!(
                state.window_action,
                None | Some(TabBarAction::None)
            ));
        }
    }
}

#[test]
fn window_controls_remain_reachable_beyond_commands_and_drag_strip() {
    let _guard = CAPTION_TEST.lock();
    let mut state = ToolbarTestState {
        vertical: true,
        ..Default::default()
    };
    for integrated in [true, false] {
        state.integrated = integrated;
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
    assert!(matches!(
        click(&mut state, Pos2::new(779.0, 23.0)),
        Some(ToolbarAction::ToggleSearchSubfolders)
    ));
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
    for (scale, integrated) in [1.0, 1.25, 1.5, 2.0]
        .into_iter()
        .flat_map(|scale| [(scale, true), (scale, false)])
    {
        let mut state = ToolbarTestState {
            vertical: true,
            integrated,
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
                "{x} {y} at {scale}, integrated: {integrated}"
            );
        }
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }
    clear_caption_drag_region();
}

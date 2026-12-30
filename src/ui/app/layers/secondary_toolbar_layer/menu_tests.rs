use eframe::egui;

#[test]
fn entering_an_inherited_lock_shows_its_criteria_without_the_previous_shortcuts() {
    use crate::app::quick_sort::QuickSortPreferences;
    use crate::domain::{
        file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode},
        folder_lock::{FolderLock, FolderLockScope},
        list_columns::{ColumnId, MediaColumn},
    };
    let resolution = ColumnId::Media(MediaColumn::Resolution);
    let prefs = QuickSortPreferences {
        enabled: true,
        buttons: vec![SortMode::Name, SortMode::Column(resolution)],
    };
    let mut panel = crate::tabs::test_panel_snapshot(r"C:\Folder\Child");
    panel.sort_mode = SortMode::Column(resolution);
    panel.group_mode = GroupMode::Column(resolution);
    let lock = FolderLock {
        scope: FolderLockScope::Descendants,
        sort_mode: SortMode::Date,
        sort_descending: true,
        group_mode: GroupMode::Type,
        group_descending: false,
        view_mode: ViewMode::Grid,
        grid_layout: None,
        folders_position: FoldersPosition::First,
    };
    let locks = std::collections::HashMap::from([(r"C:\Folder".into(), lock)]);
    assert!(panel.apply_folder_lock(&locks));
    assert!(prefs
        .buttons_for(panel.view_mode, panel.current_folder_locked)
        .is_empty());
    let sort = super::column_options::sort_label(panel.sort_mode, &[]);
    let group = super::column_options::group_label(panel.group_mode, &[]);
    let ctx = egui::Context::default();
    let output = ctx.run_ui(Default::default(), |ui| {
        ui.horizontal(|ui| {
            super::sort_controls::locked_label(
                ui,
                sort.clone(),
                Some(panel.sort_descending),
                140.0,
            );
            super::sort_controls::locked_label(
                ui,
                group.clone(),
                Some(panel.group_descending),
                180.0,
            );
        });
    });
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| {
            if let egui::Shape::Text(text) = &shape.shape {
                Some(text.galley.text())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        labels,
        [
            format!(
                "↓ {}",
                super::column_options::sort_label(SortMode::Date, &[])
            ),
            format!(
                "↑ {}",
                super::column_options::group_label(GroupMode::Type, &[])
            ),
        ]
    );
    panel.path = r"C:\Other".into();
    panel.apply_folder_lock(&locks);
    assert_eq!(
        prefs.buttons_for(panel.view_mode, panel.current_folder_locked),
        prefs.buttons
    );
}

fn has_scrollbar(output: &egui::FullOutput) -> bool {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
}

#[test]
fn overflowing_menus_keep_a_working_scrollbar() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::ui::theme::apply_scroll_style(&ctx);
    let mut viewport = egui::Rect::NOTHING;
    let mut first_row = egui::Rect::NOTHING;
    let mut initial_top = 0.0;
    for frame in 0..12 {
        let events = if frame > 8 {
            vec![
                egui::Event::PointerMoved(viewport.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: egui::vec2(0.0, -60.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        } else {
            vec![]
        };
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                time: Some(frame as f64 * 0.1),
                events,
                ..Default::default()
            },
            |ui| {
                let combo = egui::ComboBox::from_id_salt("long_menu_test")
                    .popup_style(super::menu_popup_style.into())
                    .selected_text("Option");
                if frame == 0 {
                    egui::Popup::open_id(
                        ui.ctx(),
                        ui.make_persistent_id(egui::IdSalt::new("long_menu_test"))
                            .with("popup"),
                    );
                }
                combo.show_ui(ui, |ui| {
                    viewport = ui.max_rect().intersect(ui.clip_rect());
                    for index in 0..32 {
                        let row = ui.selectable_label(index == 0, format!("Option {index}"));
                        if index == 0 {
                            first_row = row.rect;
                        }
                    }
                });
            },
        );
        if frame == 8 {
            initial_top = first_row.top();
            assert!(has_scrollbar(&output), "test must detect a real scrollbar");
            let bar = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
                .unwrap()
                .1
                .bounds()
                .unwrap();
            assert!(
                f64::from(first_row.right()) <= bar.x0 - 4.0,
                "menu items must not overlap the scrollbar's expanded hit target"
            );
        }
    }
    assert!(
        first_row.top() < initial_top,
        "wheel must scroll overflowing options"
    );
}

#[test]
fn short_menus_do_not_scroll_at_fractional_text_and_display_scales() {
    use crate::app::navigation_state::ThemeMode;

    for (mode, text_scale) in [ThemeMode::Dark, ThemeMode::GitHubDark, ThemeMode::WarmIvory]
        .into_iter()
        .flat_map(|mode| [1.0, 1.05, 1.2].map(|text_scale| (mode, text_scale)))
    {
        for dpi in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            ctx.set_pixels_per_point(dpi);
            crate::ui::theme::apply_theme_visuals(&ctx, mode);
            let mut fonts = egui::FontDefinitions::default();
            crate::ui::fonts::install_system_fonts(&mut fonts);
            crate::ui::fonts::sizing::apply(&mut fonts, text_scale);
            ctx.set_fonts(fonts);
            let mut pointer = egui::Pos2::ZERO;
            let mut previous_rows = Vec::new();
            for frame in 0..16 {
                let mut rows = Vec::new();
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 600.0),
                        )),
                        time: Some(frame as f64 * 0.1),
                        events: vec![egui::Event::PointerMoved(pointer)],
                        ..Default::default()
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                        let combo = egui::ComboBox::from_id_salt("sort_test")
                            .popup_style(super::menu_popup_style.into())
                            .selected_text("Name");
                        if frame == 0 {
                            egui::Popup::open_id(
                                ui.ctx(),
                                ui.make_persistent_id(egui::IdSalt::new("sort_test"))
                                    .with("popup"),
                            );
                        }
                        combo.show_ui(ui, |ui| {
                            for label in ["Name", "Date", "Size", "Type"] {
                                rows.push(ui.selectable_label(label == "Name", label).rect);
                            }
                        });
                    },
                );
                assert_eq!(rows.len(), 4, "popup must be open");
                pointer = rows[1].right_center() - egui::vec2(2.0, 0.0);
                if frame > 8 {
                    assert!(
                        !has_scrollbar(&output),
                        "unnecessary scrollbar in {mode:?} at text={text_scale}, dpi={dpi}"
                    );
                    assert_eq!(rows, previous_rows, "hover must not move menu items");
                }
                previous_rows = rows;
            }
        }
    }
}

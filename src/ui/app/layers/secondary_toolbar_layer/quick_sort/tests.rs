use super::*;
use crate::domain::list_columns::{ColumnId, ColumnPreferences, ColumnScope, MediaColumn};
use column_options::{quick_sort::button_choices, FILE_SORT_MODES};
use SortMode::{Date, DriveLetter, Name, Size, Type};

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    ctx.enable_accesskit();
    ctx
}

fn choices() -> Vec<(SortMode, String)> {
    FILE_SORT_MODES
        .into_iter()
        .zip(["Name", "Date", "Size", "Type"].map(String::from))
        .collect()
}

#[test]
fn only_available_favorites_appear_in_saved_order_and_empty_uses_the_dropdown() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let favorites = [Size, DriveLetter, Name, Type];
        let prefs = ColumnPreferences::default();
        let files = button_choices(ColumnScope::Files, &prefs, &[], &favorites);
        let bar = Bar::fit(ui, files, Date, true, 0.0).unwrap();
        assert_eq!(
            bar.buttons
                .iter()
                .map(|button| button.mode)
                .collect::<Vec<_>>(),
            [Size, Name, Type]
        );
        assert!(bar.overflow.is_none());
        let drives =
            |buttons: &[SortMode]| button_choices(ColumnScope::Computer, &prefs, &[], buttons);
        let bar = Bar::fit(ui, drives(&favorites), Name, false, 0.0).unwrap();
        assert_eq!(
            bar.buttons
                .iter()
                .map(|button| button.mode)
                .collect::<Vec<_>>(),
            [DriveLetter, Name]
        );
        assert!(bar.overflow.is_none());
        assert!(Bar::fit(ui, drives(&[Size, Type]), Name, false, 0.0).is_none());
        assert!(Bar::fit(ui, vec![], Name, true, 0.0).is_none());
    });
}

#[test]
fn hidden_media_columns_without_buttons_stay_out_of_the_bar_and_overflow() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let resolution = SortMode::Column(ColumnId::Media(MediaColumn::Resolution));
        let width = SortMode::Column(ColumnId::Media(MediaColumn::Width));
        let configured = [Name, Date, Type, Size, resolution];
        let prefs = ColumnPreferences::default();
        let choices = || button_choices(ColumnScope::Files, &prefs, &[], &configured);
        for active in [resolution, width] {
            let wide = Bar::fit(ui, choices(), active, true, 0.0).unwrap();
            assert!(wide.overflow.is_none());
            assert_eq!(
                wide.buttons.iter().map(|b| b.mode).collect::<Vec<_>>(),
                configured
            );
            let narrow =
                Bar::fit(ui, choices(), active, true, ui.available_width() - 130.0).unwrap();
            let hidden = narrow.overflow.unwrap().choices;
            let visible: Vec<_> = narrow.buttons.iter().map(|b| b.mode).collect();
            let expected: Vec<_> = choices()
                .into_iter()
                .filter(|(mode, _)| !visible.contains(mode))
                .collect();
            assert_eq!(hidden, expected);
        }
    });
}

#[test]
fn resolution_from_details_stays_accessible_when_the_sort_changes_and_space_runs_out() {
    let ctx = context();
    let mut prefs = ColumnPreferences::default();
    let id = ColumnId::Media(MediaColumn::Resolution);
    let resolution = SortMode::Column(id);
    prefs.files.set_visible(id, true);
    let choices = || button_choices(ColumnScope::Files, &prefs, &[], &FILE_SORT_MODES);
    let output = ctx.run_ui(Default::default(), |ui| {
        let bar = Bar::fit(ui, choices(), resolution, true, 0.0).unwrap();
        assert!(bar.overflow.is_none());
        let button = bar.buttons.last().unwrap();
        assert_eq!(button.mode, resolution);
        let available = button.width + GAP + (text_width(ui, MORE) + 12.0).max(HEIGHT);
        let narrow = Bar::fit(
            ui,
            choices(),
            resolution,
            true,
            ui.available_width() - available,
        )
        .unwrap();
        assert!(narrow.buttons.iter().any(|b| b.mode == resolution));
        assert!(!narrow
            .overflow
            .unwrap()
            .choices
            .iter()
            .any(|(m, _)| *m == resolution));
        let other = Bar::fit(ui, choices(), Name, false, ui.available_width() - 70.0).unwrap();
        assert!(other
            .overflow
            .unwrap()
            .choices
            .iter()
            .any(|(m, _)| *m == resolution));
        ui.horizontal(|ui| bar.show(ui, false));
    });
    let label = format!("{} ↓", MediaColumn::Resolution.label());
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape, egui::Shape::Text(text) if text.galley.text() == label
    )));
}

#[test]
fn a_narrower_bar_prioritizes_the_active_button_and_keeps_overflow_in_saved_order() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let wide = Bar::fit(ui, choices(), Type, false, 0.0).unwrap();
        assert!(wide.overflow.is_none());
        let available = wide.row_width - 1.0;
        let bar = Bar::fit(ui, choices(), Type, false, ui.available_width() - available).unwrap();
        assert!(bar.buttons.iter().any(|button| button.mode == Type));
        let overflow = bar.overflow.unwrap();
        assert!(!overflow.choices.is_empty());
        assert_eq!(bar.buttons.len() + overflow.choices.len(), 4);
        assert!(bar.row_width <= ui.available_width());
        let smallest = Bar::fit(ui, choices(), Type, true, ui.available_width() - 40.0).unwrap();
        assert!(smallest.buttons.is_empty());
        let overflow = smallest.overflow.unwrap();
        assert!(overflow.selected);
        assert_eq!(overflow.choices, choices());
    });
}

#[test]
fn switching_direction_or_criterion_keeps_the_button_positions_at_fractional_scales() {
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let ctx = context();
        ctx.set_pixels_per_point(dpi);
        let mut reference = None;
        for mode in FILE_SORT_MODES {
            for descending in [false, true] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(550.0, 32.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let bar = Bar::fit(ui, choices(), mode, descending, 0.0).unwrap();
                            let expected = bar.row_width;
                            let response = ui.scope(|ui| bar.show(ui, false)).response;
                            assert!(response.rect.height() <= 32.0);
                            assert!(
                                (response.rect.width() - expected).abs() <= 1.0,
                                "{dpi}: {:?}, expected {expected}",
                                response.rect
                            );
                            assert_eq!(reference.get_or_insert(response.rect), &response.rect);
                        },
                    );
                });
            }
        }
    }
}

#[test]
fn only_the_four_default_criteria_use_icons_regardless_of_button_order_or_label_length() {
    let ctx = context();
    let extra = SortMode::Column(crate::domain::list_columns::ColumnId::Tags);
    let long = "Long localized label ".repeat(20);
    let output = ctx.run_ui(Default::default(), |ui| {
        ui.horizontal(|ui| {
            let mut menu = choices();
            menu[0].1 = long.clone();
            menu.insert(0, (extra, "Tags".into()));
            let bar = Bar::fit(ui, menu, Name, false, 0.0).unwrap();
            assert!(bar.overflow.is_none());
            assert!(bar.buttons[0].icon.is_none());
            assert!(bar.buttons[1..]
                .iter()
                .all(|button| { button.icon.is_some() && button.width == icons::WIDTH }));
            bar.show(ui, false);
        });
    });
    let visible = |text: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(text)))
    };
    assert!(visible("Tags"));
    for label in [long.as_str(), "Date", "Size", "Type"] {
        assert!(!visible(label));
    }
}

fn accessible_center(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    let tree = output.platform_output.accesskit_update.as_ref()?;
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
        })?
        .1
        .bounds()?;
    Some(egui::pos2(
        bounds.x0.midpoint(bounds.x1) as f32,
        bounds.y0.midpoint(bounds.y1) as f32,
    ))
}

#[test]
fn each_icon_exposes_its_action_and_shows_a_localized_tooltip() {
    for (mode, action) in [
        (Name, t!("command_palette.sort_name")),
        (Date, t!("command_palette.sort_date")),
        (Size, t!("command_palette.sort_size")),
        (Type, t!("command_palette.sort_type")),
    ] {
        let ctx = context();
        ctx.global_style_mut(|style| {
            style.animation_time = 0.0;
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        let bar = Bar::fit(ui, choices(), Name, true, 0.0).unwrap();
                        bar.show(ui, false);
                    });
                },
            )
        };
        let (label, tooltip) = if mode == Name {
            let label = format!("{action} ({})", t!("grouping.descending"));
            let tooltip = format!("{label}\n{}", t!("secondary_toolbar.reverse_order"));
            (label, tooltip)
        } else {
            (action.to_string(), action.into_owned())
        };
        let pos = accessible_center(&frame(vec![]), &label).expect("accessible sort button");
        frame(vec![egui::Event::PointerMoved(pos)]);
        let output = frame(vec![]);
        assert!(
            output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == tooltip)
            }),
            "missing tooltip: {tooltip}"
        );
    }
}

#[test]
fn media_recycle_bin_and_long_group_labels_reduce_the_available_space() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let base = other_controls_width(ui, 7.0, false, "Group by: None");
        let media = other_controls_width(ui, 7.0, true, "Group by: None");
        let recycle = other_controls_width(ui, 8.0, true, "Group by: None");
        let long = other_controls_width(ui, 8.0, true, "Group by: A very long property name");
        assert!(base < media && media < recycle && recycle < long);
    });
}

fn frame(
    ctx: &egui::Context,
    locked: bool,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<SortMode>) {
    let mut result = None;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            ui.horizontal(|ui| {
                // Only the first two icons and the overflow button fit.
                let bar =
                    Bar::fit(ui, choices(), Name, true, ui.available_width() - 110.0).unwrap();
                result = bar.show(ui, locked);
            });
        },
    );
    (output, result)
}

fn click(ctx: &egui::Context, locked: bool, text: &str) -> Option<SortMode> {
    let (output, _) = frame(ctx, locked, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(label) if label.galley.text() == text => {
                Some(label.pos + label.galley.size() * 0.5)
            }
            _ => None,
        })
        .or_else(|| accessible_center(&output, text))
        .unwrap_or_else(|| panic!("missing sort control: {text}"));
    let button = |pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    assert_eq!(frame(ctx, locked, button(true)).1, None);
    frame(ctx, locked, button(false)).1
}

#[test]
fn clicks_reach_the_requested_button_or_menu_entry_and_locks_block_both() {
    let ctx = context();
    let date = t!("command_palette.sort_date");
    let name = format!(
        "{} ({})",
        t!("command_palette.sort_name"),
        t!("grouping.descending")
    );
    assert_eq!(click(&ctx, false, &date), Some(Date));
    assert_eq!(click(&ctx, false, &name), Some(Name));
    assert_eq!(click(&ctx, false, MORE), None);
    assert_eq!(click(&ctx, false, "Type"), Some(Type));
    assert_eq!(click(&ctx, true, &date), None);
    assert_eq!(click(&ctx, true, MORE), None);
    assert!(!egui::Popup::is_any_open(&ctx));
}

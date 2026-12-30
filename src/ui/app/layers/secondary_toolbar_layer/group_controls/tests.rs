use super::*;
use crate::app::column_state::choices::quick_sort;
use crate::domain::list_columns::{ColumnId, ColumnPreferences, ColumnScope, PropertyId};
use crate::infrastructure::windows::column_properties::PropertyColumn;

fn position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| {
        let egui::Shape::Text(text) = &shape.shape else {
            return None;
        };
        let center = text.pos + text.galley.size() * 0.5;
        (text.galley.text() == label && shape.clip_rect.contains(center)).then_some(center)
    })
}

#[test]
fn reopening_group_by_shows_and_selects_a_new_quick_sort_property() {
    for (previous, label) in [
        (0, "Length"),
        (6, "Length"),
        (24, "Duration of the original media presentation"),
    ] {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_scroll_style(&ctx);
        let scope = ColumnScope::Files;
        let mut columns = ColumnPreferences::default();
        let mut catalog = Vec::new();
        let id = |pid| ColumnId::Property(PropertyId { fmtid: 1, pid });
        for pid in 0..previous {
            columns.files.set_visible(id(pid), true);
            catalog.push(PropertyColumn {
                id: id(pid),
                label: format!("Property {pid}"),
                canonical_name: format!("System.Example{pid}"),
            });
        }
        let duration = id(previous);
        catalog.push(PropertyColumn {
            id: duration,
            label: label.into(),
            canonical_name: "System.Media.Duration".into(),
        });
        let frame = |columns: &ColumnPreferences, events| {
            let mut picked = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                        picked = dropdown(
                            ui,
                            "Group by: None".into(),
                            GroupMode::None,
                            &columns.files,
                            || column_options::group_options(scope, columns, &catalog),
                        );
                    });
                },
            );
            (output, picked)
        };
        let click = |columns: &ColumnPreferences, label| {
            let pos = position(&frame(columns, vec![]).0, label)
                .unwrap_or_else(|| panic!("{label} missing with {previous} other properties"));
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
            frame(columns, button(true));
            frame(columns, button(false)).1
        };

        click(&columns, "Group by: None");
        assert!(egui::Popup::is_any_open(&ctx));
        assert!(position(&frame(&columns, vec![]).0, label).is_none());
        click(&columns, "Group by: None");
        assert!(!egui::Popup::is_any_open(&ctx));

        let mut buttons = column_options::FILE_SORT_MODES.to_vec();
        let added = quick_sort::candidates(scope, &catalog, &buttons, "duration")[0].mode;
        buttons.push(added);
        quick_sort::sync_details(&mut columns, &catalog, &buttons);
        assert!(column_options::group_options(scope, &columns, &catalog)
            .contains(&(GroupMode::Column(duration), label.into())));
        click(&columns, "Group by: None");
        assert!(egui::Popup::is_any_open(&ctx));
        let (opened, _) = frame(&columns, vec![]);
        if previous == 24 {
            assert!(position(&opened, label).is_none());
            let pointer = position(&opened, "Property 0").unwrap();
            for _ in 0..8 {
                frame(
                    &columns,
                    vec![
                        egui::Event::PointerMoved(pointer),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            phase: egui::TouchPhase::Move,
                            delta: egui::vec2(0.0, -100.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        }
        assert_eq!(
            click(&columns, label),
            Some(Action::Select(GroupMode::Column(duration)))
        );
        assert!(!egui::Popup::is_any_open(&ctx));
    }
}

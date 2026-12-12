use super::*;
use crate::domain::{
    date_format::DateFormat,
    file_entry::{FoldersPosition, SortMode},
    list_columns::ColumnId,
};

fn column(id: ColumnId, label: &str, enabled: bool, group: ColumnGroup) -> ExportColumn {
    ExportColumn {
        field: Field::Column(id),
        label: label.into(),
        enabled,
        group,
    }
}

fn state() -> FolderExportState {
    FolderExportState {
        options: Options {
            root: std::path::PathBuf::from("folder"),
            selection: None,
            recursive: false,
            contents: Contents::Both,
            format: Format::Csv,
            csv_separator: CsvSeparator::Semicolon,
            calculate_sizes: false,
            folder_sizes: Default::default(),
            tree: true,
            columns: vec![
                column(ColumnId::Name, "Name", true, ColumnGroup::General),
                column(ColumnId::Size, "Size", true, ColumnGroup::General),
                column(ColumnId::Date, "Modified", false, ColumnGroup::Dates),
            ],
            sort: SortMode::Name,
            descending: false,
            folders: FoldersPosition::First,
            date_format: DateFormat::YearMonthDay,
            tags: Default::default(),
            tag_names: Default::default(),
        },
        selected_paths: vec!["file.txt".into()],
        selected_only: false,
        clipboard: false,
        column_query: String::new(),
        job: None,
        status: None,
    }
}

/// Every text painted by one frame of the dialog, with its position.
fn render(state: &mut FolderExportState, size: egui::Vec2) -> Vec<(String, egui::Pos2)> {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut draw = || {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| {
                contents(ui, state);
            },
        )
    };
    // The first frame measures text; the second lays out with those sizes.
    draw();
    draw()
        .shapes
        .into_iter()
        .filter_map(|shape| match shape.shape {
            egui::Shape::Text(text) => Some((text.galley.job.text.clone(), text.pos)),
            _ => None,
        })
        .collect()
}

fn find<'a>(texts: &'a [(String, egui::Pos2)], text: &str) -> Option<&'a egui::Pos2> {
    texts
        .iter()
        .find(|(painted, _)| painted == text)
        .map(|(_, position)| position)
}

#[test]
fn wide_dialog_shows_three_panels_side_by_side() {
    let texts = render(&mut state(), egui::vec2(1000.0, 680.0));
    let settings = find(&texts, &t!("export_listing.settings")).unwrap();
    let available = find(&texts, &t!("export_listing.available")).unwrap();
    let order = find(&texts, &t!("export_listing.order")).unwrap();
    assert!((settings.y - available.y).abs() < 2.0);
    assert!((available.y - order.y).abs() < 2.0);
    assert!(settings.x + 200.0 < available.x);
    assert!(available.x + 200.0 < order.x);
}

#[test]
fn narrow_dialog_stacks_export_order_below_available_columns() {
    let texts = render(&mut state(), egui::vec2(600.0, 680.0));
    let available = find(&texts, &t!("export_listing.available")).unwrap();
    let order = find(&texts, &t!("export_listing.order")).unwrap();
    assert!(order.y > available.y + 100.0);
    assert!((order.x - available.x).abs() < 2.0);
}

#[test]
fn export_order_lists_only_selected_columns_in_order() {
    let mut state = state();
    state.options.move_exported(1, 0);
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    let order_x = find(&texts, &t!("export_listing.order")).unwrap().x;
    let in_order = |label: &str| {
        texts
            .iter()
            .find(|(text, position)| text == label && position.x >= order_x - 1.0)
            .map(|(_, position)| position.y)
    };
    assert!(in_order("Size").unwrap() < in_order("Name").unwrap());
    assert!(in_order("Modified").is_none());
}

#[test]
fn search_filters_available_columns_but_not_the_export_order() {
    let mut state = state();
    state.column_query = "modif".into();
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    let available_x = find(&texts, &t!("export_listing.available")).unwrap().x;
    let order_x = find(&texts, &t!("export_listing.order")).unwrap().x;
    let in_available = |label: &str| {
        texts
            .iter()
            .any(|(text, position)| text == label && (available_x..order_x).contains(&position.x))
    };
    assert!(in_available("Modified"));
    assert!(!in_available("Size"));
    assert!(texts
        .iter()
        .any(|(text, position)| text == "Size" && position.x >= order_x));
}

#[test]
fn primary_action_follows_the_destination() {
    let mut state = state();
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    assert!(find(&texts, &t!("export_listing.export_report")).is_some());
    state.clipboard = true;
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    assert!(find(&texts, &t!("export_listing.copy_report")).is_some());
    assert!(find(&texts, &t!("export_listing.export_report")).is_none());
}

#[test]
fn footer_reports_ready_or_the_last_result() {
    let mut state = state();
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    assert!(find(&texts, &t!("export_listing.ready")).is_some());
    state.status = Some(ExportStatus::Failed(ExportError::Write));
    let texts = render(&mut state, egui::vec2(1000.0, 680.0));
    assert!(find(&texts, &t!("export_listing.failed")).is_some());
    assert!(find(&texts, &t!("export_listing.ready")).is_none());
}

#[test]
fn preview_shows_the_real_csv_header() {
    let texts = render(&mut state(), egui::vec2(1000.0, 680.0));
    assert!(find(&texts, "\"Name\";\"Size\"").is_some());
}

#[test]
fn content_fits_the_dialog_without_horizontal_overflow() {
    for width in [600.0, 1000.0] {
        let texts = render(&mut state(), egui::vec2(width, 680.0));
        let close = find(&texts, &t!("export_listing.close")).unwrap();
        assert!(close.x < width, "footer button pushed outside at {width}");
    }
}

#[test]
fn drag_left_over_from_a_closed_dialog_is_discarded() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    ctx.data_mut(|data| data.insert_temp(order::drag_id(), 0usize));
    let mut state = state();
    let _ = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 680.0),
            )),
            ..Default::default()
        },
        |ui| {
            contents(ui, &mut state);
        },
    );
    assert_eq!(
        ctx.data(|data| data.get_temp::<usize>(order::drag_id())),
        None
    );
    assert_eq!(state.options.exported_indices(), [0, 1]);
}

#[test]
fn backdrop_makes_the_dialog_the_modal_layer() {
    let ctx = egui::Context::default();
    for _ in 0..2 {
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| chrome::backdrop(ui.ctx()));
    }
    let layer = ctx.memory(|memory| memory.top_modal_layer());
    assert_eq!(layer.map(|layer| layer.order), Some(egui::Order::Middle));
}

#[test]
fn footer_buttons_share_one_size_whatever_their_labels() {
    for clipboard in [false, true] {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut state = state();
        state.clipboard = clipboard;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(900.0);
            footer::render(ui, &state);
        });
        let fill = crate::ui::theme::settings_colors(&ctx).accent;
        let sizes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.width() >= 90.0
                        && (rect.fill == fill || rect.stroke.width > 0.0) =>
                {
                    Some(rect.rect.size())
                }
                _ => None,
            })
            .collect();
        assert_eq!(sizes.len(), 2, "expected both footer buttons: {sizes:?}");
        assert!((sizes[0] - sizes[1]).length() < 1.0, "{sizes:?}");
    }
}

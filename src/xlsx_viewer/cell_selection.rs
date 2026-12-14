use betteroffice_xlsx::{CellRange, CellRef, Sheet, SheetId, Workbook, MAX_COLS, MAX_ROWS};
use xlsx_model::value::CellValue;
use xlsx_render::display_text;

const MAX_SELECTION_CELLS: u64 = 100_000;

fn copy_bounds(sheet: &Sheet, ranges: &[CellRange]) -> Option<CellRange> {
    let mut start = CellRef::new(MAX_ROWS, MAX_COLS);
    let mut end = CellRef::new(0, 0);
    for range in ranges {
        let full_column = range.start.row == 0 && range.end.row == MAX_ROWS - 1;
        let full_row = range.start.col == 0 && range.end.col == MAX_COLS - 1;
        // Explicit endpoints (including gaps between Ctrl selections) stay fixed.
        // Only a header's unbounded axis is trimmed to the selected data.
        if !full_column {
            start.row = start.row.min(range.start.row);
            end.row = end.row.max(range.end.row);
        }
        if !full_row {
            start.col = start.col.min(range.start.col);
            end.col = end.col.max(range.end.col);
        }
        if full_column || full_row {
            for (at, cell) in sheet.cells_in_range(*range) {
                if matches!(cell.value, CellValue::Empty)
                    || matches!(&cell.value, CellValue::Text { value } if value.is_empty())
                {
                    continue;
                }
                start.row = start.row.min(at.row);
                start.col = start.col.min(at.col);
                end.row = end.row.max(at.row);
                end.col = end.col.max(at.col);
            }
        }
    }
    (start.row <= end.row && start.col <= end.col).then(|| CellRange::new(start, end))
}

pub(super) fn copy_ranges(
    workbook: &Workbook,
    sheet_index: usize,
    mut ranges: Vec<CellRange>,
) -> Result<String, String> {
    let sheet_id = SheetId(sheet_index as u32);
    let sheet = workbook
        .sheet(sheet_id)
        .map_err(|error| error.to_string())?;
    let model = workbook.model();
    // A merged cell has only one displayed value, stored in its top-left cell.
    if let [range] = ranges.as_mut_slice() {
        if sheet.merges.contains(range) {
            range.end = range.start;
        }
    }
    let range = copy_bounds(sheet, &ranges)
        .ok_or_else(|| rust_i18n::t!("xlsxviewer.selection_missing").to_string())?;
    let row_count = u64::from(range.end.row - range.start.row) + 1;
    let col_count = u64::from(range.end.col - range.start.col) + 1;
    if row_count.saturating_mul(col_count) > MAX_SELECTION_CELLS {
        return Err(rust_i18n::t!("xlsxviewer.selection_too_large").to_string());
    }

    // Only populate selected positions. Gaps must not leak unselected values.
    let width = col_count as usize;
    let mut cells = vec![None; width * row_count as usize];
    for mut selected in ranges {
        selected.start.row = selected.start.row.max(range.start.row);
        selected.start.col = selected.start.col.max(range.start.col);
        selected.end.row = selected.end.row.min(range.end.row);
        selected.end.col = selected.end.col.min(range.end.col);
        for (at, cell) in sheet.cells_in_range(selected) {
            let index =
                (at.row - range.start.row) as usize * width + (at.col - range.start.col) as usize;
            cells[index] = Some(cell);
        }
    }
    let mut text = String::new();
    let mut has_value = false;
    for (index, cell) in cells.into_iter().enumerate() {
        if index > 0 {
            text.push(if index % width == 0 { '\n' } else { '\t' });
        }
        if let Some(cell) = cell {
            let value = display_text(&model.styles, model.date_system, cell);
            has_value |= !value.is_empty();
            if value.contains(['\t', '\r', '\n']) || value.starts_with('"') {
                text.push('"');
                text.push_str(&value.replace('"', "\"\""));
                text.push('"');
            } else {
                text.push_str(&value);
            }
        }
    }
    if !has_value {
        return Err(rust_i18n::t!("xlsxviewer.selection_missing").to_string());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::copy_ranges;
    use betteroffice_xlsx::{CellRange, CellRef, Sheet, Workbook, WorkbookModel};

    #[test]
    fn merged_values_and_sparse_header_copies_use_only_the_selected_data() {
        let mut sheet = Sheet::new("Sheet");
        let range = |s| CellRange::parse_a1(s).unwrap();
        sheet.merges.push(range("A1:C1"));
        sheet.set_cell(range("D1").start, Default::default());
        sheet.set_cell(range("D900000").start, Default::default());
        for (address, value) in [("A1", "a \"quoted\" value"), ("D200001", "other")] {
            sheet.set_cell(
                range(address).start,
                xlsx_model::workbook::Cell {
                    value: xlsx_model::value::CellValue::Text {
                        value: value.to_owned(),
                    },
                    ..Default::default()
                },
            );
        }
        let mut model = WorkbookModel::default();
        model.sheets.push(sheet);
        let workbook = Workbook::from_model(model).unwrap();
        for address in ["A1:C1", "A1:A1048576", "A1:XFD1"] {
            assert_eq!(
                copy_ranges(&workbook, 0, vec![range(address)]).unwrap(),
                "a \"quoted\" value"
            );
        }
        assert!(copy_ranges(&workbook, 0, vec![range("A1"), range("D200001")]).is_err());
        for address in ["D1:D1048576", "A200001:XFD200001"] {
            assert_eq!(
                copy_ranges(&workbook, 0, vec![range(address)]).unwrap(),
                "other"
            );
        }
        assert!(copy_ranges(&workbook, 0, vec![range("A2:C3")]).is_err());
    }

    #[test]
    fn selected_cells_are_exported_as_a_tab_delimited_rectangle() {
        let mut sheet = Sheet::new("Sheet");
        sheet.set_cell(
            CellRef::new(0, 0),
            xlsx_model::workbook::Cell {
                value: xlsx_model::value::CellValue::Text {
                    value: "alpha".to_owned(),
                },
                ..Default::default()
            },
        );
        sheet.set_cell(
            CellRef::new(0, 2),
            xlsx_model::workbook::Cell {
                value: xlsx_model::value::CellValue::Number { value: 42.0 },
                ..Default::default()
            },
        );
        sheet.set_cell(
            CellRef::new(1, 0),
            xlsx_model::workbook::Cell {
                value: xlsx_model::value::CellValue::Text {
                    value: "beta".to_owned(),
                },
                ..Default::default()
            },
        );
        let mut model = WorkbookModel::default();
        model.sheets.push(sheet);
        let workbook = Workbook::from_model(model).unwrap();
        let copy = |addresses: &[&str]| {
            let ranges = addresses
                .iter()
                .map(|s| CellRange::parse_a1(s).unwrap())
                .collect::<Vec<_>>();
            copy_ranges(&workbook, 0, ranges).unwrap()
        };
        assert_eq!(copy(&["A1:C2"]), "alpha\t\t42\nbeta\t\t");
        assert_eq!(copy(&["A1"]), "alpha");
        assert_eq!(copy(&["C1", "A2"]), "\t\t42\nbeta\t\t");
        assert_eq!(copy(&["A1:A1048576"]), "alpha\nbeta");
        assert_eq!(copy(&["A1:XFD1"]), "alpha\t\t42");
        assert_eq!(
            copy(&["A1:A1048576", "C1:C1048576"]),
            "alpha\t\t42\nbeta\t\t"
        );
    }
}

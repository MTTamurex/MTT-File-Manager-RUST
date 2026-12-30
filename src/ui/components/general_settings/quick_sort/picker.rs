use super::{Criterion, Edit};
use crate::domain::list_columns::ColumnScope;
use crate::infrastructure::windows::column_properties::PropertyColumn;
use crate::ui::components::catalog_picker::criteria::{self, Catalog};
use eframe::egui;

pub(super) fn show(
    ui: &mut egui::Ui,
    criteria: &[Criterion],
    scope: ColumnScope,
    catalog: &[PropertyColumn],
    loaded: bool,
    failed: bool,
) -> Option<Edit> {
    let mode = criteria::quick_sort(
        ui,
        criteria,
        Catalog {
            scope,
            properties: catalog,
            loaded,
            failed,
        },
    )?;
    Some(if criteria.iter().any(|c| c.mode == mode) {
        Edit::Remove(mode)
    } else {
        Edit::Add(mode)
    })
}

#[cfg(test)]
mod tests;

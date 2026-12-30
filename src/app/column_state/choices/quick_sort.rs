//! The button catalog and the extra Details columns shared by sorting and grouping.
use super::{base_modes, sort_label};
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::{ColumnId, ColumnPreferences, ColumnScope, MediaColumn};
use crate::infrastructure::windows::column_properties::PropertyColumn;
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;

fn builtins(scope: ColumnScope) -> impl Iterator<Item = SortMode> {
    let extra = match scope {
        ColumnScope::SearchResults => Some(ColumnId::Location),
        ColumnScope::RecycleBin => Some(ColumnId::OriginalLocation),
        _ => None,
    };
    base_modes(scope)
        .chain(MediaColumn::for_scope(scope).map(|field| SortMode::Column(ColumnId::Media(field))))
        .chain((scope != ColumnScope::Computer).then_some(SortMode::Column(ColumnId::Tags)))
        .chain(extra.map(SortMode::Column))
}

fn property_available(scope: ColumnScope, name: &str) -> bool {
    // The built-in Date means deletion time in the Recycle Bin, modification
    // time elsewhere. Do not offer the same key twice under different names.
    if name == "System.DateModified" {
        return scope == ColumnScope::RecycleBin;
    }
    if name.starts_with("System.Recycle.") {
        return scope == ColumnScope::RecycleBin
            && !matches!(
                name,
                "System.Recycle.DateDeleted" | "System.Recycle.DeletedFrom"
            );
    }
    let drive = name.starts_with("System.Volume.")
        || name.starts_with("System.Computer.")
        || name.starts_with("System.Storage.")
        || matches!(
            name,
            "System.FileSystem" | "System.PercentFull" | "System.VolumeId"
        );
    drive == (scope == ColumnScope::Computer)
}

pub(crate) fn available(mode: SortMode, scope: ColumnScope, catalog: &[PropertyColumn]) -> bool {
    if let SortMode::Column(id @ ColumnId::Property(_)) = mode {
        return catalog
            .iter()
            .find(|column| column.id == id)
            .is_some_and(|column| property_available(scope, &column.canonical_name));
    }
    builtins(scope).any(|candidate| candidate == mode)
}

/// Rebuild only on startup, a catalog result or a button edit. The same buttons
/// apply to both panes, but each location keeps its own layout and manual choices.
pub(crate) fn sync_details(
    preferences: &mut ColumnPreferences,
    catalog: &[PropertyColumn],
    buttons: &[SortMode],
) {
    for scope in [
        ColumnScope::Files,
        ColumnScope::SearchResults,
        ColumnScope::RecycleBin,
        ColumnScope::Computer,
    ] {
        let linked = buttons.iter().copied().filter_map(|mode| match mode {
            SortMode::Column(id) if available(mode, scope, catalog) => Some(id),
            _ => None,
        });
        preferences.layout_mut(scope).link_quick_sort(linked);
    }
}

/// Keep saved buttons in their chosen order, followed by the active pane's
/// extra Details columns in header order. Do not pin a column by displaying it.
pub(crate) fn button_choices(
    scope: ColumnScope,
    preferences: &ColumnPreferences,
    catalog: &[PropertyColumn],
    buttons: &[SortMode],
) -> Vec<(SortMode, String)> {
    let mut configured = buttons
        .iter()
        .copied()
        .filter(|&mode| available(mode, scope, catalog))
        .peekable();
    // Without any applicable buttons, the dropdown already offers all columns.
    if configured.peek().is_none() {
        return Vec::new();
    }
    let details = super::additional_columns(preferences.layout(scope))
        .filter(|column| column.visible)
        .map(|column| SortMode::Column(column.id));
    let mut seen = FxHashSet::default();
    configured
        .chain(details)
        .filter(|mode| seen.insert(*mode))
        .map(|mode| (mode, sort_label(mode, catalog)))
        .collect()
}

pub(crate) struct Candidate<'a> {
    pub mode: SortMode,
    pub label: Cow<'a, str>,
    pub canonical: &'a str,
}

pub(crate) fn candidates<'a>(
    scope: ColumnScope,
    catalog: &'a [PropertyColumn],
    buttons: &[SortMode],
    query: &str,
) -> Vec<Candidate<'a>> {
    let mut seen = FxHashSet::default();
    let query = query.trim().to_lowercase();
    let native = catalog
        .iter()
        .filter(|column| matches!(column.id, ColumnId::Property(_)))
        .filter(|column| property_available(scope, &column.canonical_name))
        .map(|column| Candidate {
            mode: SortMode::Column(column.id),
            label: Cow::Borrowed(&column.label),
            canonical: &column.canonical_name,
        });
    let mut results: Vec<_> = builtins(scope)
        .map(|mode| Candidate {
            mode,
            label: Cow::Owned(sort_label(mode, catalog)),
            canonical: "",
        })
        .chain(native)
        .filter(|candidate| seen.insert(candidate.mode))
        .filter(|candidate| {
            query.is_empty()
                || candidate.label.to_lowercase().contains(&query)
                || candidate.canonical.to_lowercase().contains(&query)
        })
        .collect();
    // Checked criteria follow the saved button order. Keep the remaining
    // choices in catalog order, including when filtering by canonical name.
    let positions: FxHashMap<_, _> = buttons.iter().copied().zip(0..).collect();
    results.sort_by_key(|choice| positions.get(&choice.mode).copied().unwrap_or(usize::MAX));
    results
}

#[cfg(test)]
mod tests;

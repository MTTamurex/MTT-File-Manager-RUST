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

/// Hide the manual column only in this layout. Return whether the shared
/// buttons also need saving, even if their Windows catalog is still loading.
pub(crate) fn remove_criterion(
    mode: SortMode,
    scope: ColumnScope,
    preferences: &mut ColumnPreferences,
    catalog: &[PropertyColumn],
    buttons: &mut Vec<SortMode>,
) -> bool {
    if let SortMode::Column(id) = mode {
        preferences.layout_mut(scope).set_visible(id, false);
    }
    let Some(index) = buttons.iter().position(|&button| button == mode) else {
        return false;
    };
    buttons.remove(index);
    sync_details(preferences, catalog, buttons);
    true
}

#[derive(Clone, Copy)]
pub(crate) struct Criterion {
    pub mode: SortMode,
    /// Only saved buttons can be reordered independently of the Details header.
    pub saved_index: Option<usize>,
}

/// Both the toolbar and its editor show saved buttons first, then the active
/// pane's extra Details columns in header order. Displaying a column never pins it.
pub(crate) fn criteria<'a>(
    scope: ColumnScope,
    preferences: &'a ColumnPreferences,
    catalog: &'a [PropertyColumn],
    buttons: &'a [SortMode],
) -> impl Iterator<Item = Criterion> + 'a {
    let configured = buttons
        .iter()
        .copied()
        .enumerate()
        .filter(move |&(_, mode)| available(mode, scope, catalog))
        .map(|(index, mode)| Criterion {
            mode,
            saved_index: Some(index),
        });
    let details = super::additional_columns(preferences.layout(scope))
        .filter(|column| column.visible)
        .map(|column| Criterion {
            mode: SortMode::Column(column.id),
            saved_index: None,
        });
    let mut seen = FxHashSet::default();
    configured
        .chain(details)
        .filter(move |criterion| seen.insert(criterion.mode))
}

pub(crate) fn button_choices(
    scope: ColumnScope,
    preferences: &ColumnPreferences,
    catalog: &[PropertyColumn],
    buttons: &[SortMode],
) -> Vec<(SortMode, String)> {
    let mut choices = criteria(scope, preferences, catalog, buttons).peekable();
    // With no applicable saved buttons, the toolbar uses the dropdown.
    if choices
        .peek()
        .is_none_or(|first| first.saved_index.is_none())
    {
        return Vec::new();
    }
    choices
        .map(|choice| (choice.mode, sort_label(choice.mode, catalog)))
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
    // Checked criteria follow the editor order. Keep the remaining
    // choices in catalog order, including when filtering by canonical name.
    if !buttons.is_empty() {
        let positions: FxHashMap<_, _> = buttons.iter().copied().zip(0..).collect();
        results.sort_by_key(|choice| positions.get(&choice.mode).copied().unwrap_or(usize::MAX));
    }
    results
}

#[cfg(test)]
mod tests;

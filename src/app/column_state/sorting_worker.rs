//! Native property reads and typed comparisons stay on the sorting worker's COM thread.
use super::media::{Cell, Listing};
use crate::domain::file_entry::{FileEntry, FoldersPosition};
use crate::domain::list_columns::ColumnId;
use crate::infrastructure::windows::column_properties::{
    PropertyReadError, PropertyReader, PropertyValue,
};
use eframe::egui;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub(super) struct SortRequest {
    pub signature: u64,
    pub items: Arc<Vec<FileEntry>>,
    pub column: ColumnId,
    pub media: super::media::Cache,
    pub descending: bool,
    pub folders: FoldersPosition,
    pub tags: Arc<rustc_hash::FxHashMap<String, Vec<i64>>>,
    pub definitions: rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
    pub cancelled: Arc<AtomicBool>,
    pub ctx: egui::Context,
}

#[derive(Default)]
pub(super) struct SortResult {
    pub ranks: HashMap<PathBuf, usize>,
    pub partial: bool,
    pub deferred: bool,
    /// Only a complete pass can establish that the column has no values.
    pub missing_column: Option<ColumnId>,
}

pub(super) enum Value {
    Property(PropertyValue),
    Pixels(u64),
    Text(String),
    Missing,
}
impl Value {
    pub(super) fn compare(&self, other: &Self, descending: bool) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        let result = match (self, other) {
            (Self::Missing, Self::Missing) => Equal,
            (Self::Missing, _) => return Greater,
            (_, Self::Missing) => return Less,
            (Self::Property(a), Self::Property(b)) => a.compare(b),
            (Self::Pixels(a), Self::Pixels(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => natord::compare_ignore_case(a, b),
            _ => Equal,
        };
        if descending {
            result.reverse()
        } else {
            result
        }
    }
}

#[cfg(test)]
pub(super) fn run(request: &SortRequest) -> Option<SortResult> {
    run_with_progress(request, |_| {})
}

pub(super) fn run_with_progress(
    request: &SortRequest,
    mut publish: impl FnMut(SortResult),
) -> Option<SortResult> {
    if let ColumnId::Media(field) = request.column {
        let rank = |listing: &Listing, partial| {
            let values: Vec<_> = listing
                .cells
                .iter()
                .map(|cell| match cell {
                    Cell::Size(size) => Value::Pixels(field.sort_key(*size)),
                    Cell::Missing | Cell::Pending => Value::Missing,
                })
                .collect();
            rank_values(request, &values, listing.deferred, partial)
        };
        let listing = request
            .media
            .scan(&request.items, &request.cancelled, |listing| {
                if let Some(result) = rank(listing, true) {
                    publish(result);
                }
            })?;
        return rank(&listing, false);
    }
    let _com = if matches!(request.column, ColumnId::Property(_)) {
        Some(crate::infrastructure::windows::metadata::utils::ComGuard::new()?)
    } else {
        None
    };
    let mut deferred = false;
    let mut values = Vec::with_capacity(request.items.len());
    for item in request.items.iter() {
        if request.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let value = match request.column {
            ColumnId::Property(id) => match PropertyReader::open(&item.path) {
                Ok(reader) => reader
                    .read(id)
                    .map(Value::Property)
                    .unwrap_or(Value::Missing),
                Err(PropertyReadError::Deferred) => {
                    deferred = true;
                    Value::Missing
                }
                Err(PropertyReadError::Unavailable) => Value::Missing,
            },
            ColumnId::OriginalLocation => item
                .recycle_original_path()
                .and_then(|path| path.parent())
                .map(|path| Value::Text(path.to_string_lossy().into_owned()))
                .unwrap_or(Value::Missing),
            ColumnId::Location => item
                .path
                .parent()
                .map(|path| Value::Text(path.to_string_lossy().into_owned()))
                .unwrap_or(Value::Missing),
            ColumnId::Tags => {
                let names = crate::domain::file_tag::tag_ids_for_path(&request.tags, &item.path)
                    .into_iter()
                    .flatten()
                    .filter_map(|id| request.definitions.get(id))
                    .map(|tag| tag.name.as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                if names.is_empty() {
                    Value::Missing
                } else {
                    Value::Text(names)
                }
            }
            _ => Value::Missing,
        };
        values.push(value);
    }
    rank_values(request, &values, deferred, false)
}

fn rank_values(
    request: &SortRequest,
    values: &[Value],
    deferred: bool,
    partial: bool,
) -> Option<SortResult> {
    // rank_order::apply keeps unranked paths together at the end, in their
    // current order. Avoid cloning the whole unread tail for every update.
    // With folders last, missing files still need ranks ahead of the folders.
    let mut indices: Vec<usize> = if partial && request.folders != FoldersPosition::Last {
        (0..request.items.len())
            .filter(|&index| {
                let item = &request.items[index];
                !matches!(values[index], Value::Missing)
                    || (request.folders == FoldersPosition::First
                        && item.is_dir
                        && !item.is_archive())
            })
            .collect()
    } else {
        (0..request.items.len()).collect()
    };
    let by_column = |&a: &usize, &b: &usize| {
        let (a_item, b_item) = (&request.items[a], &request.items[b]);
        let a_dir = a_item.is_dir && !a_item.is_archive();
        let b_dir = b_item.is_dir && !b_item.is_archive();
        if a_dir != b_dir && request.folders != FoldersPosition::Mixed {
            return if request.folders == FoldersPosition::First {
                b_dir.cmp(&a_dir)
            } else {
                a_dir.cmp(&b_dir)
            };
        }
        values[a].compare(&values[b], request.descending)
    };
    let by_name = |&a: &usize, &b: &usize| {
        let (a_item, b_item) = (&request.items[a], &request.items[b]);
        natord::compare_ignore_case(&a_item.name, &b_item.name)
            .then_with(|| a_item.path.cmp(&b_item.path))
    };
    if matches!(request.column, ColumnId::Media(_)) {
        // Stable pixel sorting preserves any existing name order within a
        // resolution. In a name-sorted folder each tie then takes a linear pass.
        indices.sort_by(by_column);
        for tied in indices.chunk_by_mut(|a, b| by_column(a, b).is_eq()) {
            if request.cancelled.load(Ordering::Relaxed) {
                return None;
            }
            if tied.len() > 1 && !(partial && matches!(values[tied[0]], Value::Missing)) {
                tied.sort_by(by_name);
            }
        }
    } else {
        indices.sort_by(|a, b| by_column(a, b).then_with(|| by_name(a, b)));
    }
    if request.cancelled.load(Ordering::Relaxed) {
        return None;
    }
    Some(SortResult {
        ranks: indices
            .into_iter()
            .enumerate()
            .map(|(rank, index)| (request.items[index].path.clone(), rank))
            .collect(),
        partial,
        deferred: !partial && deferred,
        // With all values missing the natural name and path tie-breaks above
        // already give us ascending name order, including folder placement.
        missing_column: (!partial
            && !deferred
            && values.iter().all(|v| matches!(v, Value::Missing)))
        .then_some(request.column),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::column_state::rank_order;
    use crate::domain::list_columns::MediaColumn;

    #[test]
    fn partial_media_orders_preserve_folders_and_every_unread_item() {
        let items = Arc::new(vec![
            FileEntry::from_path("pending.png".into(), false),
            FileEntry::from_path("folder".into(), true),
            FileEntry::from_path("large.png".into(), false),
            FileEntry::from_path("small.png".into(), false),
            FileEntry::from_path("file.txt".into(), false),
        ]);
        let values = [
            Value::Missing,
            Value::Missing,
            Value::Pixels(32),
            Value::Pixels(8),
            Value::Missing,
        ];
        for (folders, expected) in [
            (FoldersPosition::First, [1, 3, 2, 0, 4]),
            (FoldersPosition::Last, [3, 2, 0, 4, 1]),
            (FoldersPosition::Mixed, [3, 2, 0, 1, 4]),
        ] {
            let request = SortRequest {
                signature: 1,
                items: items.clone(),
                column: ColumnId::Media(MediaColumn::Width),
                media: Default::default(),
                descending: false,
                folders,
                tags: Default::default(),
                definitions: Default::default(),
                cancelled: Default::default(),
                ctx: Default::default(),
            };
            let result = rank_values(&request, &values, false, true).unwrap();
            assert!(result.partial && result.missing_column.is_none());
            let mut visible = items.as_ref().clone();
            rank_order::apply(&mut visible, &result.ranks);
            for (item, index) in visible.iter().zip(expected) {
                assert_eq!(item.path, items[index].path);
            }
        }
    }
}

use crate::domain::file_entry::{FileEntry, FoldersPosition, SortMode};
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

#[cfg(test)]
#[path = "equivalence_tests.rs"]
mod equivalence_tests;
#[path = "mixed_dates.rs"]
mod mixed_dates;
#[cfg(test)]
#[path = "work_tests.rs"]
mod work_tests;

type ParsedDate = (u32, u32, u32, u32, u32, u32);

/// Parse canonical ISO or legacy DMY recycle bin dates (optionally with seconds) into
/// sortable tuple `(year, month, day, hour, minute, second)`.
#[inline]
fn parse_recycle_date_sort_key(date: &str) -> Option<ParsedDate> {
    let trimmed = date.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut parts = trimmed.split_whitespace();
    let date_part = parts.next()?;
    let time_part = parts.next().unwrap_or("00:00:00");

    let mut date_it = date_part.split(['/', '-', '.']);
    let first = date_it.next()?;
    let first_number = first.parse::<u32>().ok()?;
    let month = date_it.next()?.parse::<u32>().ok()?;
    let last = date_it.next()?.parse::<u32>().ok()?;
    // Stored fallback dates are canonical ISO or legacy DMY, never the UI preference.
    let (year, day) = if first.len() == 4 {
        (first_number, last)
    } else {
        (last, first_number)
    };
    if !(1..=31).contains(&day) || !(1..=12).contains(&month) || year < 1601 {
        return None;
    }

    let mut time_it = time_part.split(':');
    let hour = time_it
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let minute = time_it
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let second = time_it
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    Some((year, month, day, hour, minute, second))
}

fn numeric_date_order(a: &FileEntry, b: &FileEntry) -> Ordering {
    (!a.is_recycle_item(), a.modified).cmp(&(!b.is_recycle_item(), b.modified))
}

struct Properties {
    folder: bool,
    size: Option<u64>,
}

impl Properties {
    fn metadata(item: &FileEntry) -> Self {
        Self {
            folder: item.is_dir,
            size: Some(item.size),
        }
    }
}

fn stable_sort<T: Send>(items: &mut [T], compare: impl Fn(&T, &T) -> Ordering + Sync) {
    const PARALLEL_THRESHOLD: usize = 5000;
    if items.len() > PARALLEL_THRESHOLD {
        items.par_sort_by(compare);
    } else {
        items.sort_by(compare);
    }
}

pub(super) fn sort_items(
    items: &mut [FileEntry],
    mode: SortMode,
    descending: bool,
    folders_position: FoldersPosition,
    folder_sizes: Option<&HashMap<PathBuf, u64>>,
) {
    sort(
        items,
        mode,
        descending,
        folders_position,
        folder_sizes,
        #[cfg(test)]
        &work_tests::Work::default(),
    );
}

fn sort(
    items: &mut [FileEntry],
    mode: SortMode,
    descending: bool,
    folders_position: FoldersPosition,
    folder_sizes: Option<&HashMap<PathBuf, u64>>,
    #[cfg(test)] work: &work_tests::Work,
) {
    if items.len() < 2 {
        return;
    }
    let group_folders = folders_position != FoldersPosition::Mixed;
    let folder_sizes = folder_sizes.filter(|_| mode == SortMode::Size);

    let is_archive = |item: &FileEntry| {
        #[cfg(test)]
        work.archive_check();
        item.is_archive()
    };

    if mode == SortMode::Date
        && items
            .iter()
            .any(|item| item.modified == 0 && item.is_recycle_item())
    {
        mixed_dates::sort(
            items,
            descending,
            folders_position,
            is_archive,
            #[cfg(test)]
            work,
        );
        return;
    }

    enum Keys<'a> {
        Metadata,
        Folders(bool, bool),
        WithSizes(&'a Properties, &'a Properties),
    }
    let compare = |a: &FileEntry, b: &FileEntry, keys: Keys<'_>| {
        #[cfg(test)]
        work.comparison();
        if group_folders {
            let (left, right) = match keys {
                Keys::Metadata => (a.is_dir, b.is_dir),
                Keys::Folders(left, right) => (left, right),
                Keys::WithSizes(a, b) => (a.folder, b.folder),
            };
            if left != right {
                return if folders_position == FoldersPosition::First {
                    right.cmp(&left)
                } else {
                    left.cmp(&right)
                };
            }
        }

        let ordering = match mode {
            // Shell properties are sorted asynchronously by the application worker.
            SortMode::Name | SortMode::Column(_) => natord::compare_ignore_case(&a.name, &b.name),
            SortMode::Date => numeric_date_order(a, b),
            SortMode::Size => {
                let sizes = match keys {
                    Keys::WithSizes(a, b) => (a.size, b.size),
                    _ => (Some(a.size), Some(b.size)),
                };
                match sizes {
                    (Some(a_size), Some(b_size)) => a_size
                        .cmp(&b_size)
                        .then_with(|| natord::compare_ignore_case(&a.name, &b.name)),
                    // Unknown sizes stay after known sizes in either direction.
                    (None, Some(_)) => return Ordering::Greater,
                    (Some(_), None) => return Ordering::Less,
                    (None, None) => natord::compare_ignore_case(&a.name, &b.name),
                }
            }
            SortMode::Type => {
                // Extract extension from the cached `name` field (a &str) to avoid
                // OsString allocation from path.extension().to_ascii_lowercase().
                let ext_a = a.name.rsplit_once('.').map(|(_, e)| e);
                let ext_b = b.name.rsplit_once('.').map(|(_, e)| e);
                let ext_ord = match (ext_a, ext_b) {
                    (Some(ea), Some(eb)) => {
                        // Case-insensitive byte-by-byte comparison, zero allocations.
                        ea.as_bytes()
                            .iter()
                            .map(|b| b.to_ascii_lowercase())
                            .cmp(eb.as_bytes().iter().map(|b| b.to_ascii_lowercase()))
                    }
                    (Some(_), None) => Ordering::Greater,
                    (None, Some(_)) => Ordering::Less,
                    (None, None) => Ordering::Equal,
                };
                match ext_ord {
                    Ordering::Equal => natord::compare_ignore_case(&a.name, &b.name),
                    other => other,
                }
            }
            SortMode::DriveTotalSpace => {
                let total_a = a.drive_info.as_ref().map(|d| d.total_space).unwrap_or(0);
                let total_b = b.drive_info.as_ref().map(|d| d.total_space).unwrap_or(0);
                total_a.cmp(&total_b)
            }
            SortMode::DriveFreeSpace => {
                let free_a = a.drive_info.as_ref().map(|d| d.free_space).unwrap_or(0);
                let free_b = b.drive_info.as_ref().map(|d| d.free_space).unwrap_or(0);
                free_a.cmp(&free_b)
            }
            SortMode::DriveLetter => {
                let letter_a = crate::infrastructure::windows::extract_drive_letter(&a.path);
                let letter_b = crate::infrastructure::windows::extract_drive_letter(&b.path);
                letter_a.cmp(&letter_b)
            }
        };

        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };

    let sorted = if let Some(sizes) = folder_sizes {
        let properties_override = |item: &FileEntry| {
            if !item.is_dir {
                return None;
            }
            let lookup = !item.is_recycle_item() && item.drive_info.is_none();
            if !group_folders && !lookup {
                return None;
            }
            if is_archive(item) {
                return group_folders.then_some(Properties {
                    folder: false,
                    size: Some(item.size),
                });
            }
            lookup.then(|| {
                #[cfg(test)]
                work.lookup();
                Properties {
                    folder: true,
                    size: sizes.get(&item.path).copied(),
                }
            })
        };
        sort_with_overrides(
            items,
            properties_override,
            Properties::metadata,
            |a, b, left, right| compare(a, b, Keys::WithSizes(left, right)),
            #[cfg(test)]
            work,
        )
    } else {
        // A navigable archive only changes grouping. Keep sizes out of both
        // the index and the stable sort's scratch space in this case.
        group_folders
            && sort_with_overrides(
                items,
                |item| (item.is_dir && is_archive(item)).then_some(false),
                |item| item.is_dir,
                |a, b, &left, &right| compare(a, b, Keys::Folders(left, right)),
                #[cfg(test)]
                work,
            )
    };
    if !sorted {
        stable_sort(items, |a, b| compare(a, b, Keys::Metadata));
    }
}

// Return false to use the direct sort if no entry overrides its metadata.
fn sort_with_overrides<K: Send>(
    items: &mut [FileEntry],
    properties_override: impl Fn(&FileEntry) -> Option<K>,
    metadata: impl Fn(&FileEntry) -> K,
    compare: impl Fn(&FileEntry, &FileEntry, &K, &K) -> Ordering + Sync,
    #[cfg(test)] work: &work_tests::Work,
) -> bool {
    let mut order = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let properties = properties_override(item);
        if order.is_empty() {
            if properties.is_none() {
                continue;
            }
            // Backfill earlier rows without inspecting their extensions again.
            order.reserve_exact(items.len());
            order.extend((0..index).map(|i| (i, metadata(&items[i]))));
        }
        order.push((index, properties.unwrap_or_else(|| metadata(item))));
    }

    if order.is_empty() {
        return false;
    }

    #[cfg(test)]
    work.record_order(&order);
    stable_sort(&mut order, |(i, left), (j, right)| {
        compare(&items[*i], &items[*j], left, right)
    });
    apply_order(items, &mut order);
    true
}

// Each destination points to its original source. Follow each cycle once,
// marking completed destinations as fixed points in the same buffer.
fn apply_order<K>(items: &mut [FileEntry], order: &mut [(usize, K)]) {
    for start in 0..order.len() {
        if order[start].0 == start {
            continue;
        }
        let mut dest = start;
        loop {
            let source = std::mem::replace(&mut order[dest].0, dest);
            if source == start {
                break;
            }
            items.swap(dest, source);
            dest = source;
        }
    }
}

#[cfg(test)]
mod date_tests {
    use super::parse_recycle_date_sort_key;

    #[test]
    fn stored_recycle_dates_sort_independently_of_display_order() {
        assert_eq!(
            parse_recycle_date_sort_key("2026-02-03 10:20"),
            Some((2026, 2, 3, 10, 20, 0))
        );
        assert_eq!(
            parse_recycle_date_sort_key("03/02/2026 10:20"),
            Some((2026, 2, 3, 10, 20, 0))
        );
        assert!(
            parse_recycle_date_sort_key("2025-12-31 23:59")
                < parse_recycle_date_sort_key("2026-01-01 00:00")
        );
    }
}

use super::super::size_tests::entry;
use super::super::{sort_items, sort_items_with_folder_sizes};
use super::{FileEntry, FoldersPosition, HashMap, PathBuf, SortMode};
use crate::domain::file_entry::{DriveInfo, RecycleBinMeta};
use crate::domain::list_columns::ColumnId;
use crate::infrastructure::windows::{extract_drive_letter, DriveType};

pub(super) const MODES: [SortMode; 8] = [
    SortMode::Name,
    SortMode::Column(ColumnId::Tags),
    SortMode::Type,
    SortMode::Date,
    SortMode::Size,
    SortMode::DriveLetter,
    SortMode::DriveTotalSpace,
    SortMode::DriveFreeSpace,
];
pub(super) const POSITIONS: [FoldersPosition; 3] = [
    FoldersPosition::First,
    FoldersPosition::Last,
    FoldersPosition::Mixed,
];

fn drive(root: &str, total_space: u64, free_space: u64) -> FileEntry {
    let mut item = entry(root, true, 13);
    item.drive_info = Some(DriveInfo {
        file_system: String::new(),
        total_space,
        free_space,
        drive_type: DriveType::Fixed,
        model: None,
        serial_number: None,
        firmware_revision: None,
        bus_type: None,
        health: None,
    });
    item
}

pub(super) fn row(index: usize) -> FileEntry {
    let mut item = match index % 14 {
        0 => entry("item10.txt", false, 7),
        1 => drive("Z:", 40, 10),
        2 => entry("pasta10", true, 9),
        3 => entry("ação.ZiP", true, 7),
        4 => entry("待機10", true, 1),
        5 => entry("pasta2", true, 9),
        6 => entry("item2.TXT", false, 7),
        7 => entry("待機2", true, 2),
        8 => entry("arquivo.TaR.Xz", true, 5),
        9 => entry("vazia", true, 99),
        10 => drive("C:", 20, 15),
        11 => {
            let mut item = entry("reciclada", true, 4);
            item.recycle_bin = Some(Box::new(RecycleBinMeta {
                deletion_date: "2026-01-02".into(),
                original_path: "original".into(),
            }));
            item
        }
        12 => entry("limite", true, 0),
        _ => entry("ITEM2.txt", false, 7),
    };
    item.modified = (index % 4 + 1) as u64;
    // Repeated names and paths deliberately tie. Only this marker identifies the row.
    item.created = Some(index as u64);
    item
}

pub(super) fn sizes() -> HashMap<PathBuf, u64> {
    [
        ("pasta10", 7),
        ("pasta2", 7),
        ("vazia", 0),
        ("limite", u64::MAX),
        ("ação.ZiP", 1),
        ("arquivo.TaR.Xz", 1),
        ("Z:", 1),
        ("reciclada", 1),
        ("item2.TXT", 1),
    ]
    .map(|(name, size)| (PathBuf::from(name), size))
    .into()
}

// Use separate stable passes for direction, pending sizes and folder priority.
fn reference(
    items: &[FileEntry],
    mode: SortMode,
    descending: bool,
    position: FoldersPosition,
    sizes: Option<&HashMap<PathBuf, u64>>,
) -> Vec<usize> {
    let folder = |item: &FileEntry| {
        item.is_dir && !matches!(item.name.as_str(), "ação.ZiP" | "arquivo.TaR.Xz")
    };
    let size = |item: &FileEntry| match sizes {
        Some(map) if folder(item) && item.drive_info.is_none() && !item.is_recycle_item() => {
            map.get(&item.path).copied()
        }
        _ => Some(item.size),
    };
    let extension = |item: &FileEntry| {
        item.name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
    };
    let date = |item: &FileEntry| (!item.is_recycle_item(), item.modified);
    let total = |item: &FileEntry| item.drive_info.as_ref().map_or(0, |d| d.total_space);
    let free = |item: &FileEntry| item.drive_info.as_ref().map_or(0, |d| d.free_space);
    let mut order: Vec<_> = (0..items.len()).collect();
    order.sort_by(|&i, &j| {
        let (a, b) = if descending {
            (&items[j], &items[i])
        } else {
            (&items[i], &items[j])
        };
        let name = || natord::compare_ignore_case(&a.name, &b.name);
        match mode {
            SortMode::Name | SortMode::Column(_) => name(),
            SortMode::Size => size(a).cmp(&size(b)).then_with(name),
            SortMode::Type => extension(a).cmp(&extension(b)).then_with(name),
            SortMode::Date => date(a).cmp(&date(b)),
            SortMode::DriveLetter => {
                extract_drive_letter(&a.path).cmp(&extract_drive_letter(&b.path))
            }
            SortMode::DriveTotalSpace => total(a).cmp(&total(b)),
            SortMode::DriveFreeSpace => free(a).cmp(&free(b)),
        }
    });
    if mode == SortMode::Size {
        order.sort_by_key(|&i| size(&items[i]).is_none());
    }
    if position != FoldersPosition::Mixed {
        order.sort_by_key(|&i| folder(&items[i]) == (position == FoldersPosition::Last));
    }
    order
}

fn check(len: usize, mode: SortMode, sizes: Option<&HashMap<PathBuf, u64>>) {
    for position in POSITIONS {
        for descending in [false, true] {
            let mut items: Vec<_> = (0..len).map(row).collect();
            let expected = reference(&items, mode, descending, position, sizes);
            match sizes {
                Some(map) => {
                    sort_items_with_folder_sizes(&mut items, mode, descending, position, map)
                }
                None => sort_items(&mut items, mode, descending, position),
            }
            for (actual, index) in items.iter().zip(expected) {
                let original = row(index);
                assert_eq!(
                    actual.created, original.created,
                    "{mode:?} {position:?} desc={descending}"
                );
                assert_eq!(actual.path, original.path);
                assert_eq!(actual.name, original.name);
                assert_eq!(actual.is_dir, original.is_dir);
                assert_eq!(actual.size, original.size);
                assert_eq!(actual.modified, original.modified);
                assert_eq!(actual.folder_cover, original.folder_cover);
                assert_eq!(actual.drive_info, original.drive_info);
                assert_eq!(actual.sync_status, original.sync_status);
                assert_eq!(actual.is_hidden, original.is_hidden);
                assert_eq!(actual.recycle_bin, original.recycle_bin);
            }
        }
    }
}

#[test]
fn both_apis_match_stable_reference_in_every_mode() {
    let map = sizes();
    for mode in MODES {
        check(42, mode, None);
        check(42, mode, Some(&map));
    }
    check(42, SortMode::Size, Some(&HashMap::new()));
}

#[test]
fn parallel_size_sort_preserves_ties_across_the_listing() {
    check(5001, SortMode::Size, Some(&sizes()));
}

#[test]
fn date_sort_preserves_ties_on_both_sides_of_the_parallel_threshold() {
    for len in [5000, 5001] {
        check(len, SortMode::Date, None);
    }
}

fn recycled(name: &str, folder: bool, modified: u64, date: &str) -> FileEntry {
    let mut item = entry(name, folder, 0);
    item.modified = modified;
    item.recycle_bin = Some(Box::new(RecycleBinMeta {
        deletion_date: date.into(),
        original_path: name.into(),
    }));
    item
}

#[test]
fn grouped_recycle_dates_keep_legacy_and_numeric_ties_in_input_order() {
    let listing = [
        entry("file", false, 0),
        recycled("later", false, 2, "2026-02-01 00:00:01"),
        recycled("folder", true, 0, "2026-01-01"),
        recycled("ação.ZiP", true, 0, "31/01/2026 23:59:59"),
        recycled("tie", false, 1, "2026-01-31 23:59:59"),
        recycled("unknown", false, 0, "unknown"),
    ];
    for (position, descending, expected) in [
        (
            FoldersPosition::First,
            false,
            ["folder", "ação.ZiP", "tie", "later", "unknown", "file"],
        ),
        (
            FoldersPosition::Last,
            true,
            ["file", "unknown", "later", "ação.ZiP", "tie", "folder"],
        ),
    ] {
        let mut items = listing.clone();
        sort_items(&mut items, SortMode::Date, descending, position);
        assert_eq!(items.each_ref().map(FileEntry::name), expected);
    }
}

#[test]
fn cyclic_recycle_dates_keep_numeric_order_and_stable_runs() {
    // Numerically A < B, but the display dates give B < C < A.
    let listing = [
        recycled("B", false, 2, "2026-01-01"),
        recycled("C1", false, 0, "01/02/2026"),
        recycled("A1", false, 1, "2026-03-01"),
        recycled("A2", false, 1, "2026-03-01"),
        recycled("C2", false, 0, "2026-02-01"),
        recycled("T1", false, 0, "?"),
        recycled("T2", false, 0, "?"),
    ];
    for (descending, expected) in [
        (false, ["C1", "C2", "A1", "A2", "B", "T1", "T2"]),
        (true, ["T1", "T2", "C1", "C2", "B", "A1", "A2"]),
    ] {
        let mut items = listing.clone();
        for _ in 0..2 {
            sort_items(
                &mut items,
                SortMode::Date,
                descending,
                FoldersPosition::Mixed,
            );
            assert_eq!(items.each_ref().map(FileEntry::name), expected);
        }
    }
}

#[test]
fn minute_only_ties_cannot_reverse_distinct_timestamps() {
    let minute = "2026-02-01 10:20";
    let listing = [
        recycled("later", false, 2, minute),
        recycled("missing", false, 0, minute),
        recycled("earlier", false, 1, minute),
    ];
    for (descending, expected) in [
        (false, ["missing", "earlier", "later"]),
        (true, ["later", "missing", "earlier"]),
    ] {
        let mut items = listing.clone();
        sort_items(
            &mut items,
            SortMode::Date,
            descending,
            FoldersPosition::Mixed,
        );
        assert_eq!(items.each_ref().map(FileEntry::name), expected);
    }
}

#[test]
fn calendar_and_text_cycles_without_any_timestamp_keep_calendar_order() {
    // The text lies between the DMY strings in the opposite order to their dates.
    let mut items = [
        recycled("feb", false, 0, "01/02/2026"),
        recycled("text", false, 0, "20"),
        recycled("jan", false, 0, "31/01/2026"),
    ];
    sort_items(&mut items, SortMode::Date, false, FoldersPosition::Mixed);
    assert_eq!(
        items.each_ref().map(FileEntry::name),
        ["text", "jan", "feb"]
    );
    sort_items(&mut items, SortMode::Date, true, FoldersPosition::Mixed);
    assert_eq!(
        items.each_ref().map(FileEntry::name),
        ["text", "feb", "jan"]
    );
}

#[test]
fn mixed_date_runs_preserve_consistent_ties_across_the_parallel_threshold() {
    for (len, position, descending) in [
        (5000, FoldersPosition::First, false),
        (5001, FoldersPosition::Last, true),
        (5001, FoldersPosition::Mixed, false),
    ] {
        let mut items: Vec<_> = (0..len)
            .map(|i| {
                let mut item = match i % 7 {
                    0 => recycled("same", false, 9, "2026-02-01 10:20:00"),
                    1 => recycled("ação.ZiP", true, 0, "01/02/2026 10:20"),
                    2 => recycled("text", false, 0, "unknown"),
                    3 => entry("ordinary", false, 0),
                    4 => recycled("folder", true, 0, "2026-02-01 10:20"),
                    5 => recycled("later", false, 10, "2026-02-01 10:20:01"),
                    _ => recycled("numeric", false, 11, "unknown"),
                };
                item.created = Some(i);
                item
            })
            .collect();
        let mut expected: Vec<_> = (0..len).collect();
        expected.sort_by_key(|&i| {
            let folder = i % 7 == 4;
            let second =
                position != FoldersPosition::Mixed && folder == (position == FoldersPosition::Last);
            let rank = match i % 7 {
                0 | 1 | 4 => 0,
                5 => 1,
                2 | 6 => 2,
                _ => 3,
            };
            (second, if descending { 3 - rank } else { rank })
        });
        sort_items_with_folder_sizes(
            &mut items,
            SortMode::Date,
            descending,
            position,
            &HashMap::new(),
        );
        assert!(items.iter().map(|item| item.created.unwrap()).eq(expected));
    }
}

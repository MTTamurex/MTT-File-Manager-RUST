use super::{grouping_worker, media, sorting_worker};
use crate::domain::{
    file_entry::{FileEntry, FoldersPosition},
    list_columns::{ColumnId, MediaColumn},
};
use std::{path::Path, sync::Arc};

/// One uncompressed 32 × 16 BGR frame. Exercise the native video reader without
/// requiring an encoder, a codec pack or a checked-in video.
fn write_avi(path: &Path) {
    fn chunk(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        [kind.as_slice(), &(bytes.len() as u32).to_le_bytes(), bytes].concat()
    }
    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    const FRAME: u32 = 32 * 16 * 3;
    let main = words(&[1_000_000, FRAME, 0, 16, 1, 0, 1, FRAME, 32, 16, 0, 0, 0, 0]);
    let stream = words(&[
        u32::from_le_bytes(*b"vids"),
        u32::from_le_bytes(*b"DIB "),
        0,
        0,
        0,
        1,
        1,
        0,
        1,
        FRAME,
        u32::MAX,
        0,
        0,
        32 | (16 << 16),
    ]);
    let bitmap = words(&[40, 32, 16, 1 | (24 << 16), 0, FRAME, 0, 0, 0, 0]);
    let mut strl = b"strl".to_vec();
    strl.extend(chunk(b"strh", &stream));
    strl.extend(chunk(b"strf", &bitmap));
    let mut hdrl = b"hdrl".to_vec();
    hdrl.extend(chunk(b"avih", &main));
    hdrl.extend(chunk(b"LIST", &strl));
    let mut movi = b"movi".to_vec();
    movi.extend(chunk(b"00db", &[0; FRAME as usize]));
    let index = words(&[u32::from_le_bytes(*b"00db"), 16, 4, FRAME]);
    let mut avi = b"AVI ".to_vec();
    avi.extend(chunk(b"LIST", &hdrl));
    avi.extend(chunk(b"LIST", &movi));
    avi.extend(chunk(b"idx1", &index));
    std::fs::write(path, chunk(b"RIFF", &avi)).unwrap();
}

fn image(dir: &Path, name: &str, width: u32, height: u32) -> FileEntry {
    let path = dir.join(name);
    image::RgbImage::new(width, height).save(&path).unwrap();
    FileEntry::from_path(path, false)
}

#[test]
fn images_and_video_sort_by_pixels_with_natural_ties_and_missing_last() {
    use MediaColumn::*;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file2.avi");
    write_avi(&path);
    let items = Arc::new(vec![
        image(dir.path(), "file10.png", 16, 32),
        FileEntry::from_path(path, false),
        image(dir.path(), "wide.bmp", 48, 8),
        image(dir.path(), "square.png", 24, 24),
        FileEntry::from_path(dir.path().join("file.txt"), false),
        FileEntry::from_path(dir.path().to_owned(), true),
    ]);
    let cache = media::Cache::default();
    for (field, ascending, descending) in [
        (Resolution, [2, 1, 0, 3], [3, 1, 0, 2]),
        (Width, [0, 3, 1, 2], [2, 1, 3, 0]),
        (Height, [2, 1, 3, 0], [0, 3, 1, 2]),
    ] {
        for (reverse, order) in [(false, ascending), (true, descending)] {
            let request = sorting_worker::SortRequest {
                signature: 1,
                items: items.clone(),
                column: ColumnId::Media(field),
                media: cache.clone(),
                descending: reverse,
                folders: if reverse {
                    FoldersPosition::Last
                } else {
                    FoldersPosition::First
                },
                tags: Arc::default(),
                definitions: Default::default(),
                cancelled: Default::default(),
                ctx: Default::default(),
            };
            let result = sorting_worker::run(&request).unwrap();
            assert!(!result.deferred);
            assert_eq!(result.missing_column, None);
            assert_eq!(cache.peek(&items[1]), Some([32, 16]));
            let mut indices = (0..items.len()).collect::<Vec<_>>();
            indices.sort_by_key(|&i| result.ranks[&items[i].path]);
            let mut expected = order.to_vec();
            expected.push(4);
            expected.insert(if reverse { 5 } else { 0 }, 5);
            assert_eq!(indices, expected, "{field:?}, descending: {reverse}");
        }
    }
    assert_eq!(Resolution.sort_key([100_000, 100_000]), 10_000_000_000);
}

#[test]
fn resolution_groups_keep_exact_dimensions_and_sort_by_area() {
    use MediaColumn::*;
    let dir = tempfile::tempdir().unwrap();
    let items = Arc::new(vec![
        image(dir.path(), "first.png", 40, 20),
        image(dir.path(), "second.png", 20, 40),
        image(dir.path(), "third.bmp", 40, 20),
        image(dir.path(), "wide.png", 50, 10),
        image(dir.path(), "small.png", 20, 10),
        FileEntry::from_path(dir.path().join("file.txt"), false),
    ]);
    let cache = media::Cache::default();
    for (field, labels) in [
        (Resolution, vec!["20 × 10", "50 × 10", "20 × 40", "40 × 20"]),
        (Width, vec!["20", "40", "50"]),
        (Height, vec!["10", "20", "40"]),
    ] {
        let request = grouping_worker::GroupRequest {
            signature: 1,
            items: items.clone(),
            column: ColumnId::Media(field),
            media: cache.clone(),
            tags: Arc::default(),
            definitions: Default::default(),
            cancelled: Default::default(),
            ctx: Default::default(),
        };
        let result = grouping_worker::run(&request).unwrap();
        assert!(!result.deferred);
        assert_eq!(result.missing_column, None);
        assert_eq!(
            result.assignments[&items[0].path],
            result.assignments[&items[2].path]
        );
        for reverse in [false, true] {
            let projection = result.project(&items, request.column, reverse);
            let (missing, sections) = projection.sections.split_last().unwrap();
            assert_eq!(missing.item_indices.as_ref(), [5]);
            let mut actual: Vec<_> = sections
                .iter()
                .map(|section| crate::application::grouping::group_label(&section.key))
                .collect();
            if reverse {
                actual.reverse();
            }
            assert_eq!(actual, labels);
        }
    }
}

#[test]
fn a_directory_without_dimensions_does_not_hide_a_later_valid_or_deferred_image() {
    let dir = tempfile::tempdir().unwrap();
    let column = ColumnId::Media(MediaColumn::Resolution);
    let cache = media::Cache::default();
    let items = vec![
        FileEntry::from_path(dir.path().join("file.txt"), false),
        FileEntry::from_path(dir.path().join("folder"), true),
    ];
    let check = |items: Vec<FileEntry>, deferred, missing, sections| {
        let items = Arc::new(items);
        let sorted = sorting_worker::run(&sorting_worker::SortRequest {
            signature: 1,
            items: items.clone(),
            column,
            media: cache.clone(),
            descending: true,
            folders: FoldersPosition::Last,
            tags: Default::default(),
            definitions: Default::default(),
            cancelled: Default::default(),
            ctx: Default::default(),
        })
        .unwrap();
        let groups = grouping_worker::run(&grouping_worker::GroupRequest {
            signature: 1,
            items: items.clone(),
            column,
            media: cache.clone(),
            tags: Default::default(),
            definitions: Default::default(),
            cancelled: Default::default(),
            ctx: Default::default(),
        })
        .unwrap();
        assert_eq!(sorted.deferred, deferred);
        assert_eq!(groups.deferred, deferred);
        assert_eq!(sorted.missing_column, missing);
        assert_eq!(groups.missing_column, missing);
        assert_eq!(
            groups.project(&items, column, true).sections.len(),
            sections
        );
    };
    check(items.clone(), false, Some(column), 0);
    let mut mixed = items.clone();
    let picture = image(dir.path(), "image.png", 24, 12);
    mixed.push(picture.clone());
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&picture.path)
        .unwrap();
    check(mixed.clone(), true, None, 0);
    drop(writer);
    assert!(cache.invalidate(&picture.path));
    check(mixed, false, None, 2);
    check(items, false, Some(column), 0);
}

/// Measure the real column workers separately from fixture creation and UI publication.
#[test]
#[ignore = "local I/O benchmark; timings depend on the filesystem and Windows handlers"]
fn resolution_listing_timings() {
    use std::time::Instant;
    let column = ColumnId::Media(MediaColumn::Resolution);
    for (extension, count) in [("png", 2048), ("avi", 256), ("jpg", 256)] {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("photo.jpg");
        if extension == "jpg" {
            // Distinct paths share one compressed photo to bound temporary disk usage.
            let mut seed = 1_u32;
            image::RgbImage::from_fn(2048, 1536, |_, _| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let [_, r, g, b] = seed.to_le_bytes();
                image::Rgb([r, g, b])
            })
            .save(&photo)
            .unwrap();
            eprintln!("JPEG bytes per file: {}", photo.metadata().unwrap().len());
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let path = dir.path().join(format!("file{i}.{extension}"));
            if extension == "avi" {
                write_avi(&path);
            } else if extension == "jpg" {
                std::fs::hard_link(&photo, &path).unwrap();
            } else {
                image::RgbImage::new(16 + (i % 8) as u32, 16)
                    .save(&path)
                    .unwrap();
            }
            entries.push(FileEntry::from_path(path, false));
        }
        let items = Arc::new(entries);
        let cache_dir = tempfile::tempdir().unwrap();
        let open_cache = || {
            let disk = crate::infrastructure::disk_cache::ThumbnailDiskCache::new(
                cache_dir.path().to_owned(),
            )
            .unwrap();
            media::Cache::with_disk(Arc::new(disk))
        };
        let mut sort = sorting_worker::SortRequest {
            signature: 1,
            items: items.clone(),
            column,
            media: open_cache(),
            descending: false,
            folders: FoldersPosition::First,
            tags: Default::default(),
            definitions: Default::default(),
            cancelled: Default::default(),
            ctx: Default::default(),
        };
        let mut group = grouping_worker::GroupRequest {
            signature: 1,
            items: items.clone(),
            column,
            media: sort.media.clone(),
            tags: Default::default(),
            definitions: Default::default(),
            cancelled: Default::default(),
            ctx: Default::default(),
        };
        for pass in ["first", "cached", "reopened"] {
            if pass == "reopened" {
                sort.media.shutdown();
                sort.media = open_cache();
                group.media = sort.media.clone();
            }
            let start = Instant::now();
            let mut first_update = None;
            let sorted = sorting_worker::run_with_progress(&sort, |_| {
                first_update.get_or_insert_with(|| start.elapsed());
            })
            .unwrap();
            let sort_time = start.elapsed();
            let mut visible = items.as_ref().clone();
            let start = Instant::now();
            super::rank_order::apply(&mut visible, &sorted.ranks);
            let apply_time = start.elapsed();
            let start = Instant::now();
            let groups = grouping_worker::run(&group).unwrap();
            let group_time = start.elapsed();
            let start = Instant::now();
            let projection = groups.project(&visible, column, false);
            let project_time = start.elapsed();
            assert_eq!(projection.item_count(), count);
            assert_eq!(groups.assignments.len(), count);
            eprintln!(
                "{count} {extension} {pass}: first update {first_update:?}, \
                 sort {sort_time:?}, apply {apply_time:?}, \
                 group after sort {group_time:?}, project {project_time:?}"
            );
        }
        let other = tempfile::tempdir().unwrap();
        group.media = media::Cache::with_disk(Arc::new(
            crate::infrastructure::disk_cache::ThumbnailDiskCache::new(other.path().to_owned())
                .unwrap(),
        ));
        let start = Instant::now();
        let mut first_update = None;
        let groups = grouping_worker::run_with_progress(&group, |_| {
            first_update.get_or_insert_with(|| start.elapsed());
        })
        .unwrap();
        eprintln!(
            "{count} {extension} first group: {:?}, first update {first_update:?}",
            start.elapsed()
        );
        assert_eq!(groups.assignments.len(), count);
    }
}

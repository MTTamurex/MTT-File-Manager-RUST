use super::super::{directory_path, fast_paths, optimized_tiers, tier3_fallback, Load};
use super::{Batches, IndexAction};
use crate::app::init_workers::folder_load_pool::{FolderLoadJob, FolderLoadLane};
use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::infrastructure::directory_index::{DirectoryIndex, IndexedFile};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_SYSTEM,
};

mod consistency;
mod recovery;

type Receiver = mpsc::Receiver<(usize, Vec<FileEntry>)>;

fn job(indexed: bool) -> (FolderLoadJob, Receiver) {
    let (sender, receiver) = mpsc::channel();
    let path = Path::new("folder");
    let directory_cache = Arc::new(DirectoryCache::new());
    let directory_dirty_registry = Arc::new(DirectoryDirtyRegistry::new());
    let job = FolderLoadJob {
        diagnostic_trace: None,
        lane: FolderLoadLane::LeftPanel,
        my_gen: 1,
        gen_clone: Arc::new(AtomicUsize::new(1)),
        current_path: "folder".into(),
        force_refresh: false,
        file_entry_sender: sender,
        folder_load_failure_sender: mpsc::channel().0,
        ctx: Default::default(),
        app_state_db: Arc::new(AppStateDb::new_in_memory().unwrap()),
        publication_order: directory_cache.publication_order(path),
        observation: directory_dirty_registry.observe(path),
        directory_cache,
        directory_dirty_registry,
        directory_index_opt: indexed
            .then(|| Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap())),
        show_hidden: false,
    };
    (job, receiver)
}

fn subscribe(job: &mut FolderLoadJob) {
    let path = directory_path(&job.current_path);
    job.publication_order = job.directory_cache.publication_order(&path);
    job.observation = job.directory_dirty_registry.observe(&path);
}

fn load(job: &FolderLoadJob) -> Load<'_> {
    Load::new(
        job,
        directory_path(&job.current_path),
        Instant::now(),
        true,
        false,
    )
}

fn entry(i: usize) -> FileEntry {
    let name = format!("file{i}.txt");
    FileEntry {
        path: PathBuf::from("folder").join(&name),
        name,
        is_dir: false,
        size: i as u64,
        modified: 200 + i as u64,
        created: Some(100 + i as u64),
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    }
}

fn assert_end(receiver: &Receiver) {
    let (generation, batch) = receiver.try_recv().unwrap();
    assert_eq!(generation, 1);
    assert!(batch.is_empty());
    assert!(receiver.try_recv().is_err());
}

fn check_scan(count: usize, exact: bool, indexed: bool) {
    let (mut job, receiver) = job(indexed);
    let path = directory_path(&job.current_path);
    job.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut job);
    let scan = load(&job);
    job.directory_cache.put(scan.path.clone(), vec![entry(42)]);
    let mut batches = Batches::disk(&scan, exact.then_some(count));
    let mut copies = 0;
    for start in (0..count).step_by(500) {
        let end = (start + 500).min(count);
        let batch: Vec<_> = (start..end).map(entry).collect();
        let buffer = batch.as_ptr();
        assert!(batches.send(batch));
        let (generation, sent) = receiver.try_recv().unwrap();
        assert_eq!(generation, 1);
        assert_eq!(sent.as_ptr(), buffer);
        assert_eq!(sent.len(), end - start);
        for (i, item) in (start..end).zip(sent) {
            assert_eq!(item.size, i as u64);
        }
        let listing = batches.listing.as_ref().unwrap();
        if let Some(memory) = &listing.memory {
            assert!(memory.capacity() <= 20_000);
            assert_eq!(memory.len(), end);
            copies += end - start;
        }
        match &listing.index {
            IndexAction::Write(rows) => assert_eq!(Some(rows.len()), indexed.then_some(end)),
            IndexAction::Skip => assert!(!indexed),
            IndexAction::Replay(_) => panic!("disk scan cannot replay an index"),
        }
    }
    let memory = batches.listing.as_ref().unwrap().memory.as_ref();
    let allocation = memory.map(Vec::as_ptr);
    let expected = if exact && count > 20_000 {
        0
    } else {
        count.min(20_000)
    };
    assert_eq!(copies, expected);
    assert_eq!(memory.is_some(), count <= 20_000);
    assert!(job.directory_dirty_registry.is_dirty(&path));
    batches.finish();
    assert_end(&receiver);
    assert!(!job.directory_dirty_registry.is_dirty(&path));

    // The old loader cloned every entry for accumulation and again for put.
    // The final buffer must reach the cache by move, or be absent on overflow.
    let cached = job.directory_cache.get(&scan.path);
    assert_eq!(cached.as_ref().map(|entries| entries.as_ptr()), allocation);
    assert_eq!(
        cached.as_ref().map(|entries| entries.len()),
        (count <= 20_000).then_some(count)
    );
    if let Some(index) = job.directory_index_opt.as_ref() {
        let (meta, files) = index.get_directory(&scan.path).unwrap();
        assert_eq!(meta.file_count, count);
        assert_eq!(files.len(), count);
        for file in files {
            assert_eq!(file.name, format!("file{}.txt", file.size));
            assert_eq!(file.modified, file.size + 200);
            assert_eq!(file.created, file.size + 100);
            assert!(!file.is_dir);
        }
    }
    eprintln!(
        "items={count} exact={exact} index={indexed}: FileEntry copies {} -> {copies}",
        2 * count
    );
}

#[test]
fn filtered_counts_bound_copies_and_preserve_all_rows() {
    for indexed in [false, true] {
        for count in [0, 19_999, 20_000, 20_001, 100_000] {
            check_scan(count, true, indexed);
        }
    }
}

#[test]
fn unknown_counts_release_the_prefix_on_overflow() {
    for indexed in [false, true] {
        for count in [19_999, 20_000, 20_001, 100_000] {
            check_scan(count, false, indexed);
        }
    }
}

#[test]
fn large_index_hit_moves_names_into_batches_without_reindexing() {
    let (job, receiver) = job(true);
    let scan = load(&job);
    job.directory_cache.put(scan.path.clone(), vec![entry(1)]);
    let files: Vec<_> = (0..20_001)
        .map(|i| IndexedFile {
            name: format!("file{i}.txt"),
            is_dir: false,
            size: i,
            modified: 200 + i,
            created: 100 + i,
        })
        .collect();
    let first_name = files[0].name.as_ptr();
    fast_paths::send_indexed(&scan, files, 0);
    let mut count = 0;
    while count < 20_001 {
        let (generation, batch) = receiver.try_recv().unwrap();
        assert_eq!(generation, 1);
        assert!(!batch.is_empty() && batch.len() <= 250);
        if count == 0 {
            assert_eq!(batch[0].name.as_ptr(), first_name);
        }
        for item in batch {
            assert_eq!(item.size, count);
            assert_eq!(item.modified, count + 200);
            assert_eq!(item.created, Some(count + 100));
            count += 1;
        }
    }
    assert_eq!(count, 20_001);
    assert_end(&receiver);
    assert_eq!(job.directory_cache.stats(), (0, 0));
    assert_eq!(job.directory_index_opt.unwrap().stats(), Some((0, 0)));
}

#[test]
fn onedrive_filters_before_sizing_and_restores_covers_only_for_display() {
    for show_hidden in [false, true] {
        let (mut job, receiver) = job(true);
        job.show_hidden = show_hidden;
        let mut scan = load(&job);
        scan.view.cloud = true;
        let folder = scan.path.join("child");
        let cover = folder.join("cover.jpg");
        job.app_state_db.set_folder_cover(&folder, &cover);
        let mut entries = vec![
            ("child".into(), FILE_ATTRIBUTE_DIRECTORY.0, 0, 2, Some(1)),
            ("file.zip".into(), FILE_ATTRIBUTE_PINNED.0, 42, 5, Some(3)),
            ("hidden.txt".into(), FILE_ATTRIBUTE_HIDDEN.0, 1, 2, Some(1)),
            ("system.txt".into(), FILE_ATTRIBUTE_SYSTEM.0, 1, 2, Some(1)),
        ];
        entries.extend((2..20_000).map(|i| (format!("file{i}"), 0, 1, 2, Some(1))));
        tier3_fallback::send_onedrive_entries(&scan, entries);
        let (_, first) = receiver.try_recv().unwrap();
        assert_eq!(first[0].folder_cover.as_ref(), Some(&cover));
        assert!(first[1].is_dir && first[1].is_archive());
        assert_eq!(first[1].size, 42);
        assert_eq!(first[1].sync_status, SyncStatus::Pinned);
        assert_eq!(first[2].is_hidden, show_hidden);
        let mut count = first.len();
        while let Ok((_, batch)) = receiver.try_recv() {
            if batch.is_empty() {
                break;
            }
            count += batch.len();
        }
        let index = job.directory_index_opt.as_ref().unwrap();
        if show_hidden {
            assert_eq!(count, 20_001);
            assert_eq!(job.directory_cache.stats(), (0, 0));
            assert_eq!(index.stats(), Some((0, 0)));
        } else {
            assert_eq!(count, 20_000);
            let cached = job.directory_cache.get(&scan.path).unwrap();
            assert_eq!(cached.len(), count);
            assert!(cached[0].folder_cover.is_none());
            assert_eq!(cached[1].sync_status, SyncStatus::Pinned);
            let (_, files) = index.get_directory(&scan.path).unwrap();
            assert_eq!(files.len(), count);
            let archive = files.iter().find(|f| f.name == "file.zip").unwrap();
            assert!(archive.is_dir);
            assert_eq!(
                (archive.size, archive.created, archive.modified),
                (42, 3, 5)
            );
        }
    }
}

#[test]
fn cancellation_drops_pending_batch_and_preserves_existing_listing_and_dirty_version() {
    let (mut job, receiver) = job(true);
    let path = directory_path(&job.current_path);
    job.directory_dirty_registry.mark_dirty(&path);
    subscribe(&mut job);
    let scan = load(&job);
    job.directory_cache.put(path.clone(), vec![entry(42)]);
    let mut batches = Batches::disk(&scan, None);
    assert!(batches.send(vec![entry(1)]));
    assert!(batches.push(entry(2)));
    job.gen_clone.store(2, Ordering::Relaxed);
    batches.finish();
    assert_eq!(receiver.try_recv().unwrap().1[0].size, 1);
    assert!(receiver.try_recv().is_err());
    assert_eq!(job.directory_cache.get(&path).unwrap()[0].size, 42);
    assert_eq!(
        job.directory_dirty_registry.version(&path),
        job.observation.version()
    );
    assert_eq!(job.directory_index_opt.unwrap().stats(), Some((0, 0)));
}

#[test]
fn changed_directory_cannot_publish_even_if_the_new_dirty_version_was_cleared() {
    for started_dirty in [false, true] {
        let (mut job, receiver) = job(true);
        let path = directory_path(&job.current_path);
        if started_dirty {
            job.directory_dirty_registry.mark_dirty(&path);
            subscribe(&mut job);
        }
        let scan = load(&job);
        let mut batches = Batches::disk(&scan, None);
        assert!(batches.push(entry(1)));
        let newer = job.directory_dirty_registry.mark_dirty(&path);
        if !started_dirty {
            assert!(job
                .directory_dirty_registry
                .clear_dirty_if_version(&path, Some(newer)));
        }
        job.directory_cache.put(path.clone(), vec![entry(42)]);
        batches.finish();
        assert_eq!(receiver.try_recv().unwrap().1.len(), 1);
        assert_end(&receiver);
        assert_eq!(job.directory_cache.get(&path).unwrap()[0].size, 42);
        assert_eq!(
            job.directory_dirty_registry.version(&path),
            started_dirty.then_some(newer)
        );
        assert_eq!(job.directory_index_opt.unwrap().stats(), Some((0, 0)));
    }
}

#[test]
fn older_panel_cannot_overwrite_or_invalidate_a_newer_publication() {
    let (first, _first_receiver) = job(true);
    let (mut second, _second_receiver) = job(false);
    second.my_gen = 2;
    second.gen_clone.store(2, Ordering::Relaxed);
    second.directory_cache = first.directory_cache.clone();
    second.directory_dirty_registry = first.directory_dirty_registry.clone();
    second.directory_index_opt = first.directory_index_opt.clone();
    subscribe(&mut second);
    let old = load(&first);
    let current = load(&second);
    let mut late = Batches::disk(&old, None);
    assert!(late.send(vec![entry(1)]));
    assert!(late.listing.is_some());
    let mut recent = Batches::disk(&current, None);
    assert!(recent.push(entry(42)));
    recent.finish();
    assert!(late.send(vec![entry(2)]));
    assert!(late.listing.is_none());
    late.finish();
    old.publish(None, None);
    old.invalidate_stale(0, true);
    assert_eq!(first.directory_cache.get(&old.path).unwrap()[0].size, 42);
    assert_eq!(current.read_index().unwrap().1[0].size, 42);
}

#[test]
fn disk_readers_publish_the_same_filtered_listing() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("file.txt"), b"data").unwrap();
    std::fs::write(folder.path().join("desktop.ini"), b"ignored").unwrap();
    std::fs::create_dir(folder.path().join("child")).unwrap();
    for optimized in [false, true] {
        let (mut job, receiver) = job(true);
        job.current_path = folder.path().to_string_lossy().into_owned();
        subscribe(&mut job);
        let scan = load(&job);
        if optimized {
            assert!(optimized_tiers::try_handle_optimized_tiers(&scan));
        } else {
            tier3_fallback::run_tier3_fallback(&scan, false);
        }
        let (_, batch) = receiver.try_recv().unwrap();
        assert_end(&receiver);
        assert_eq!(batch.len(), 2);
        let cached = job.directory_cache.get(&scan.path).unwrap();
        assert_eq!(cached.len(), 2);
        let (_, rows, _) = scan.read_index().unwrap();
        assert_eq!(rows.len(), 2);
        for item in &batch {
            let row = rows.iter().find(|row| row.name == item.name).unwrap();
            assert_eq!(row.is_dir, item.name == "child");
            assert_eq!(row.size, if row.is_dir { 0 } else { 4 });
            assert_eq!(item.created, Some(row.created));
            assert_eq!(item.modified, row.modified);
        }
    }
}

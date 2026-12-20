//! Cover resolution, validation and metadata writes belong off the UI thread.
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::windows::{
    get_perceived_type, is_file, is_mpeg_ts_file, mpeg_ts, try_find_folder_preview_item,
    PerceivedType,
};
use eframe::egui;
use std::collections::{hash_map::RandomState, HashSet};
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

mod retries;

const MAX_BATCH: usize = 32;
const COVER_RESOLVER_COUNT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum CoverScan {
    Validate,
    Discover,
}

type Request = (PathBuf, CoverScan);

/// A slow lookup must finish before a later rescan of the same folder can
/// publish a new hint or update SQLite. Unrelated folders can run in parallel.
#[derive(Clone, Default)]
pub(in crate::app) struct CoverRequests {
    resolvers: Vec<mpsc::Sender<Request>>,
    routing: RandomState,
}

impl CoverRequests {
    pub(in crate::app) fn send(
        &self,
        folder: PathBuf,
        scan: CoverScan,
    ) -> Result<(), mpsc::SendError<Request>> {
        if self.resolvers.is_empty() {
            return Err(mpsc::SendError((folder, scan)));
        }
        let index = self.routing.hash_one(&folder) as usize % self.resolvers.len();
        self.resolvers[index].send((folder, scan))
    }
}

pub(in crate::app) fn spawn_cover_worker(
    db: Arc<AppStateDb>,
    ctx: egui::Context,
) -> (CoverRequests, mpsc::Receiver<(PathBuf, Option<PathBuf>)>) {
    let mut requests = CoverRequests::default();
    let (results, received) = mpsc::channel();
    for resolver_id in 0..COVER_RESOLVER_COUNT {
        let (tx, rx) = mpsc::channel();
        let db = db.clone();
        let results = results.clone();
        let ctx = ctx.clone();
        if std::thread::Builder::new()
            .name(format!("folder-covers-{resolver_id}"))
            .spawn(move || {
                crate::infrastructure::io_priority::set_thread_priority(
                    crate::infrastructure::io_priority::IOPriority::Background,
                );
                let mut retries = retries::ScanRetries::default();
                while let Some(first) = retries.receive(&rx) {
                    let (batch, discover) = collect_batch(first, &rx);
                    // Waiting for the reader is safe here. Treating a busy cache as a
                    // miss would cause unnecessary filesystem scans under contention.
                    let cached = db.get_folder_covers(&batch);
                    for folder in batch {
                        let attempts = retries.take(&folder);
                        let result = if attempts > 0 || discover.contains(&folder) {
                            discover_cover(&db, &folder, cached.get(&folder))
                        } else {
                            resolve_cover(&db, &folder, cached.get(&folder))
                        };
                        let Ok(cover) = result else {
                            // Publishing None would erase both the hint and the artwork.
                            retries.schedule(folder, attempts);
                            continue;
                        };
                        if results.send((folder, cover)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .is_err()
        {
            log::warn!("[FOLDER-COVERS] Failed to start resolver {resolver_id}");
        } else {
            requests.resolvers.push(tx);
        }
    }
    (requests, received)
}

fn collect_batch(first: Request, rx: &mpsc::Receiver<Request>) -> (Vec<PathBuf>, HashSet<PathBuf>) {
    let mut seen = HashSet::new();
    let mut discover = HashSet::new();
    let batch = std::iter::once(first)
        .chain(rx.try_iter().take(MAX_BATCH - 1))
        .filter_map(|(path, scan)| {
            // A duplicate validation must not mask a filesystem change.
            if scan == CoverScan::Discover {
                discover.insert(path.clone());
            }
            seen.insert(path.clone()).then_some(path)
        })
        .collect();
    (batch, discover)
}

/// Only direct children can be discovered as covers. A .ts path also needs a
/// content probe, which belongs on the resolver, never on the listing thread.
pub(in crate::app) fn can_restore_folder_cover(folder: &Path, cover: &Path) -> bool {
    cover.parent() == Some(folder)
        && !mpeg_ts::has_ts_extension(cover)
        && cover
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    get_perceived_type(ext),
                    PerceivedType::Image | PerceivedType::Video
                )
            })
}

fn resolve_cover(
    db: &AppStateDb,
    folder: &Path,
    cached: Option<&PathBuf>,
) -> std::io::Result<Option<PathBuf>> {
    if let Some(cover) = cached {
        let valid = if mpeg_ts::has_ts_extension(cover) {
            // The probe itself requires a regular file.
            cover.parent() == Some(folder) && is_mpeg_ts_file(cover)
        } else {
            can_restore_folder_cover(folder, cover) && is_file(cover)
        };
        if valid {
            return Ok(Some(cover.clone()));
        }
    }
    discover_cover(db, folder, cached)
}

fn discover_cover(
    db: &AppStateDb,
    folder: &Path,
    cached: Option<&PathBuf>,
) -> std::io::Result<Option<PathBuf>> {
    let cover = try_find_folder_preview_item(folder)?;
    if cover.as_ref() != cached {
        match &cover {
            Some(cover) => db.set_folder_cover(folder, cover),
            None => db.remove_folder_cover(folder),
        }
    }
    Ok(cover)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_is_bounded_deduplicated_and_preserves_order() {
        let (tx, rx) = mpsc::channel();
        tx.send((PathBuf::from("folder-a"), CoverScan::Discover))
            .unwrap();
        for id in 0..100 {
            tx.send((PathBuf::from(format!("folder-{id}")), CoverScan::Validate))
                .unwrap();
        }
        let (batch, discover) =
            collect_batch((PathBuf::from("folder-a"), CoverScan::Validate), &rx);
        assert_eq!(batch[0], PathBuf::from("folder-a"));
        assert_eq!(discover, HashSet::from([batch[0].clone()]));
        assert_eq!(batch.len(), MAX_BATCH - 1);
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn folder_preview_repeated_lookups_and_rescans_keep_request_order_across_senders() {
        let (left, a) = mpsc::channel();
        let (right, b) = mpsc::channel();
        let requests = CoverRequests {
            resolvers: vec![left, right],
            ..Default::default()
        };
        let folder = PathBuf::from("folder");
        let scans = [
            CoverScan::Validate,
            CoverScan::Discover,
            CoverScan::Validate,
        ];
        for scan in scans {
            requests.clone().send(folder.clone(), scan).unwrap();
        }
        let mut batches = [a, b].into_iter().filter_map(|rx| {
            let first = rx.try_recv().ok()?;
            Some(collect_batch(first, &rx))
        });
        let (batch, discover) = batches.next().unwrap();
        assert_eq!(batch, std::slice::from_ref(&folder));
        assert!(discover.contains(&folder));
        assert!(batches.next().is_none());
    }

    #[test]
    fn folder_preview_explicit_rescan_replaces_a_valid_but_outdated_first_image() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        let images = [folder.join("first.png"), folder.join("second.png")];
        for path in &images {
            std::fs::write(path, b"image").unwrap();
        }
        // Enumeration order is filesystem-dependent.
        let first = try_find_folder_preview_item(&folder).unwrap().unwrap();
        let previous = images.into_iter().find(|path| *path != first).unwrap();
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        db.set_folder_cover(&folder, &previous);
        let (requests, results) = spawn_cover_worker(db.clone(), egui::Context::default());
        for (scan, expected) in [
            (CoverScan::Validate, previous),
            (CoverScan::Discover, first.clone()),
            (CoverScan::Validate, first),
        ] {
            requests.send(folder.clone(), scan).unwrap();
            let result = results
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            assert_eq!(result, (folder.clone(), Some(expected.clone())));
            assert_eq!(
                db.get_folder_covers(std::slice::from_ref(&folder))[&folder],
                expected
            );
        }
    }

    #[test]
    fn folder_preview_failed_scan_preserves_the_known_cover_until_a_successful_rescan() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let cover = folder.join("previous.png");
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_folder_cover(&folder, &cover);
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(&folder)
            .unwrap();
        assert!(std::fs::read_dir(&folder).is_err());
        assert!(discover_cover(&db, &folder, Some(&cover)).is_err());
        assert_eq!(
            db.get_folder_covers(std::slice::from_ref(&folder))
                .get(&folder),
            Some(&cover)
        );
        drop(lock);
        assert_eq!(discover_cover(&db, &folder, Some(&cover)).unwrap(), None);
        assert!(db.get_folder_covers(&[folder]).is_empty());
    }

    #[test]
    fn folder_preview_rediscovery_skips_a_directory_at_the_previous_cover_path() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let old = folder.join("old.jpg");
        std::fs::create_dir(&old).unwrap();
        let replacement = folder.join("photo.jpg");
        std::fs::write(&replacement, b"image").unwrap();
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_folder_cover(folder, &old);
        assert_eq!(
            resolve_cover(&db, folder, Some(&old)).unwrap(),
            Some(replacement.clone())
        );
        assert_eq!(
            db.get_folder_covers(&[folder.to_owned()])[folder],
            replacement
        );
    }

    #[test]
    fn folder_preview_rediscovery_rejects_a_cover_that_moved_out_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let moved = dir.path().join("image.png");
        std::fs::write(&moved, b"image").unwrap();
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_folder_cover(&folder, &moved);
        assert!(!can_restore_folder_cover(&folder, &moved));
        assert_eq!(resolve_cover(&db, &folder, Some(&moved)).unwrap(), None);
        assert!(db.get_folder_covers(&[folder]).is_empty());
    }

    #[test]
    fn folder_preview_deleted_folder_drops_its_cover_without_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        let cover = folder.join("image.png");
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_folder_cover(&folder, &cover);
        assert_eq!(discover_cover(&db, &folder, Some(&cover)).unwrap(), None);
        assert!(db.get_folder_covers(&[folder]).is_empty());
    }

    #[test]
    fn folder_preview_rediscovery_replaces_a_saved_non_visual_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let db = AppStateDb::new_in_memory().unwrap();
        let valid = folder.join("cover.png");
        std::fs::write(&valid, b"image").unwrap();
        for name in ["notes.txt", "audio.mp3", "document"] {
            let invalid = folder.join(name);
            std::fs::write(&invalid, b"other").unwrap();
            db.set_folder_cover(folder, &invalid);
            assert!(!can_restore_folder_cover(folder, &invalid));
            assert_eq!(
                resolve_cover(&db, folder, Some(&invalid)).unwrap(),
                Some(valid.clone())
            );
            assert_eq!(db.get_folder_covers(&[folder.to_owned()])[folder], valid);
        }
    }

    #[test]
    fn cached_typescript_is_rejected_but_real_transport_stream_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let cover = dir.path().join("file.ts");
        std::fs::write(&cover, b"Graph.draw();").unwrap();
        let db = AppStateDb::new_in_memory().unwrap();
        db.set_folder_cover(dir.path(), &cover);
        assert!(resolve_cover(&db, dir.path(), Some(&cover))
            .unwrap()
            .is_none());
        assert!(db.get_folder_covers(&[dir.path().to_path_buf()]).is_empty());
        let mut bytes = [0xff; 188 * 3];
        for packet in bytes.as_chunks_mut::<188>().0 {
            packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
        }
        std::fs::write(&cover, bytes).unwrap();
        assert_eq!(
            resolve_cover(&db, dir.path(), Some(&cover)).unwrap(),
            Some(cover)
        );
    }
}

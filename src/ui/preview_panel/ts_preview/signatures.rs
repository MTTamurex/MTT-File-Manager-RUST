//! Share the TS signature of a visible file with its icon, name and preview.
//! A listing never replaces the selection's supervised metadata request.
use super::{has_ts_extension, is_path_inside_archive, FileEntry, Status, Version};
use crate::workers::global_search_worker::SearchCancellation;
use eframe::egui;
use lru::LruCache;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

mod reader;

#[derive(Clone)]
enum Source {
    Listing(Version),
    Search(SearchCancellation, u64),
}

impl Source {
    fn matches(&self, request: &Self) -> bool {
        match (self, request) {
            (Self::Listing(version), Self::Listing(other)) => version == other,
            // Loading another page changes results_generation, but it does
            // not change the identity of the search or the visible files.
            (Self::Search(query, size), Self::Search(other, new_size)) => {
                size == new_size && query.same_search(other)
            }
            // A new search can discover a rewrite outside the watched folder.
            (Self::Listing(version), Self::Search(_, size)) => version.size == *size,
            (Self::Search(..), Self::Listing(_)) => false,
        }
    }
}

#[derive(Clone)]
struct Entry {
    source: Source,
    result: Arc<OnceLock<Status>>,
    retry_at: Option<Instant>,
    seen_pass: Option<u64>,
}

type Cache = LruCache<PathBuf, Entry>;

fn with_cache<T>(ctx: &egui::Context, f: impl FnOnce(&mut Cache) -> T) -> T {
    ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_insert_with(egui::Id::new("ts_signatures"), || {
            Cache::new(NonZeroUsize::new(1024).unwrap())
        });
        f(cache)
    })
}

fn lookup(ctx: &egui::Context, path: &Path, source: Source) -> Status {
    let pass = ctx.cumulative_pass_nr();
    let cached = with_cache(ctx, |cache| {
        if let Some(entry) = cache.get_mut(path) {
            if entry.source.matches(&source) {
                entry.seen_pass = Some(pass);
                let status = entry.result.get().copied().unwrap_or(Status::Loading);
                if status != Status::Unavailable {
                    return Some(status);
                }
                // A sharing violation or an offline placeholder can clear
                // without a change of file version. Retry on a later visible
                // pass; do not keep waking an idle window to poll the disk.
                let now = Instant::now();
                if now
                    < *entry
                        .retry_at
                        .get_or_insert_with(|| now + super::RETRY_DELAY)
                {
                    return Some(status);
                }
            } else if entry.seen_pass == Some(pass) && matches!(entry.source, Source::Listing(_)) {
                // The two panes and a search can have different snapshots.
                // Do not cancel each other's probes on every repaint or use
                // the first pane's signature to authorize the other version.
                return Some(Status::Loading);
            }
            cache.pop(path);
        } else if cache.len() == cache.cap().get()
            && cache
                .peek_lru()
                .is_some_and(|(_, entry)| entry.seen_pass == Some(pass))
        {
            // A very large viewport must not evict its own first visible row
            // and perpetually re-read the entire viewport.
            return Some(Status::Loading);
        }
        None
    });
    if let Some(status) = cached {
        return status;
    }
    if !path.is_absolute() || is_path_inside_archive(path) {
        return Status::Unavailable;
    }
    if super::waiting_for_write(ctx, path) {
        return Status::Loading;
    }
    let result = match reader::request(ctx, path) {
        Ok(result) => result,
        Err(status) => return status,
    };
    with_cache(ctx, |cache| {
        cache.put(
            path.to_owned(),
            Entry {
                source,
                result,
                retry_at: None,
                seen_pass: Some(pass),
            },
        );
    });
    Status::Loading
}

pub(crate) fn observe(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    if file.is_dir || !has_ts_extension(&file.path) || file.is_recycle_item() {
        return None;
    }
    Some(lookup(ctx, &file.path, Source::Listing(file.into())))
}

pub(crate) fn observe_search_result(
    ctx: &egui::Context,
    path: &Path,
    query: &SearchCancellation,
    size: u64,
) {
    if has_ts_extension(path) {
        lookup(ctx, path, Source::Search(query.clone(), size));
    }
}

/// Path-only consumers (icons) never authorize a launch or a metadata hit.
pub(crate) fn for_path(ctx: &egui::Context, path: &Path) -> Option<Status> {
    if !has_ts_extension(path) {
        return None;
    }
    with_cache(ctx, |cache| {
        cache
            .peek(path)
            .map(|entry| entry.result.get().copied().unwrap_or(Status::Loading))
    })
}

pub(super) fn confirmed(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    with_cache(ctx, |cache| {
        let entry = cache.peek(&file.path)?;
        if !entry.source.matches(&Source::Listing(file.into())) || file.modified == 0 {
            return None;
        }
        entry
            .result
            .get()
            .copied()
            .filter(|status| matches!(status, Status::Text | Status::Video))
    })
}

pub(super) fn remember(ctx: &egui::Context, file: &FileEntry, status: Status) {
    with_cache(ctx, |cache| {
        let seen_pass = cache.peek(&file.path).and_then(|entry| entry.seen_pass);
        cache.put(
            file.path.clone(),
            Entry {
                source: Source::Listing(file.into()),
                result: Arc::new(OnceLock::from(status)),
                retry_at: None,
                seen_pass,
            },
        );
    });
}

pub(super) fn invalidate(ctx: &egui::Context, path: &Path) {
    with_cache(ctx, |cache| {
        cache.pop(path);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview_panel::ts_preview::{classify, retain_selection, row_is_media};

    #[test]
    fn mixed_listing_shares_the_correct_signature_with_the_selection() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("source.TS");
        let video = dir.path().join("clip.ts");
        let mut packet = [0xff; 188];
        packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
        std::fs::write(&text, format!("{:187}\n", "Graph.draw();").repeat(4)).unwrap();
        std::fs::write(&video, packet.repeat(4)).unwrap();
        let text = FileEntry::from_path(text, false);
        let video = FileEntry::from_path(video, false);
        for file in [&text, &video] {
            assert_eq!(observe(&ctx, file), Some(Status::Loading));
            let result = with_cache(&ctx, |cache| cache.get(&file.path).unwrap().result.clone());
            result.wait();
        }
        for (file, status) in [
            (&text, Status::Text),
            (&video, Status::Video),
            (&text, Status::Text),
        ] {
            retain_selection(&ctx, Some(&file.path));
            assert_eq!(for_path(&ctx, &file.path), Some(status));
            assert_eq!(classify(&ctx, file), Some(status));
            assert_eq!(row_is_media(&ctx, file), status == Status::Video);
        }
    }

    #[test]
    fn stale_probe_cannot_promote_replacement_source_to_video() {
        let ctx = egui::Context::default();
        let mut file = FileEntry::from_path("file.ts".into(), false);
        file.modified = 1;
        let late = Arc::new(OnceLock::new());
        with_cache(&ctx, |cache| {
            cache.put(
                file.path.clone(),
                Entry {
                    source: Source::Listing((&file).into()),
                    result: late.clone(),
                    retry_at: None,
                    seen_pass: None,
                },
            );
        });
        invalidate(&ctx, &file.path);
        remember(&ctx, &file, Status::Text);
        late.set(Status::Video).unwrap();
        assert_eq!(confirmed(&ctx, &file), Some(Status::Text));
        file.size += 1;
        assert_eq!(confirmed(&ctx, &file), None);
        remember(&ctx, &file, Status::Video);
        file.created = Some(2);
        assert_eq!(confirmed(&ctx, &file), None);
    }

    #[test]
    fn two_panes_do_not_replace_each_others_probe_on_every_pass() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.TS");
        std::fs::write(&path, b"export const value = 1;").unwrap();
        let current = FileEntry::from_path(path.clone(), false);
        let mut other = current.clone();
        other.size += 1;
        assert_eq!(observe(&ctx, &current), Some(Status::Loading));
        let probe = with_cache(&ctx, |cache| cache.peek(&path).unwrap().result.clone());
        assert_eq!(*probe.wait(), Status::Text);
        for _ in 0..3 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(observe(ui.ctx(), &current), Some(Status::Text));
                assert_eq!(observe(ui.ctx(), &other), Some(Status::Loading));
                assert_eq!(confirmed(ui.ctx(), &other), None);
                assert!(with_cache(ui.ctx(), |cache| {
                    Arc::ptr_eq(&cache.peek(&path).unwrap().result, &probe)
                }));
            });
        }
        // Once the old pane is gone the new snapshot may be read normally.
        assert_eq!(observe(&ctx, &other), Some(Status::Loading));
        assert_eq!(confirmed(&ctx, &current), None);
    }

    #[test]
    fn unversioned_search_icon_never_authorizes_playback() {
        let ctx = egui::Context::default();
        let mut file = FileEntry::from_path("file.ts".into(), false);
        file.modified = 1;
        let query = SearchCancellation::default();
        with_cache(&ctx, |cache| {
            cache.put(
                file.path.clone(),
                Entry {
                    source: Source::Search(query.clone(), file.size),
                    result: Arc::new(OnceLock::from(Status::Video)),
                    retry_at: None,
                    seen_pass: None,
                },
            );
        });
        assert_eq!(classify(&ctx, &file), Some(Status::Loading));
        observe_search_result(&ctx, &file.path, &query, file.size);
        assert_eq!(for_path(&ctx, &file.path), Some(Status::Video));
        observe_search_result(&ctx, &file.path, &SearchCancellation::default(), file.size);
        assert_eq!(for_path(&ctx, &file.path), None);
        remember(&ctx, &file, Status::Text);
        observe_search_result(&ctx, &file.path, &query, file.size);
        assert_eq!(confirmed(&ctx, &file), Some(Status::Text));
        let _ = ctx.run_ui(Default::default(), |_| {});
        observe_search_result(&ctx, &file.path, &query, file.size + 1);
        assert_eq!(for_path(&ctx, &file.path), None);
    }

    #[test]
    fn a_visible_row_recovers_after_a_transient_read_failure() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.ts");
        std::fs::write(&path, b"export const n = 1;").unwrap();
        let file = FileEntry::from_path(path.clone(), false);
        remember(&ctx, &file, Status::Unavailable);
        assert_eq!(observe(&ctx, &file), Some(Status::Unavailable));
        with_cache(&ctx, |cache| {
            cache.get_mut(&path).unwrap().retry_at = Some(Instant::now())
        });
        assert_eq!(observe(&ctx, &file), Some(Status::Loading));
        let result = with_cache(&ctx, |cache| cache.get(&path).unwrap().result.clone());
        assert_eq!(*result.wait(), Status::Text);
        assert_eq!(super::super::row_label(&ctx, &path), Some("TypeScript"));
    }

    #[test]
    fn guarded_ts_resumes_without_opening_the_file_during_a_write() {
        use crate::infrastructure::windows::file_flags::{
            clear_write_activity_for_path, mark_recent_write_activity,
        };
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.TS");
        std::fs::write(&path, b"export const count = 0;").unwrap();
        let file = FileEntry::from_path(path.clone(), false);
        mark_recent_write_activity(&path);
        assert_eq!(observe(&ctx, &file), Some(Status::Loading));
        assert_eq!(for_path(&ctx, &path), None);
        clear_write_activity_for_path(&path);
        assert_eq!(observe(&ctx, &file), Some(Status::Loading));
        let result = with_cache(&ctx, |cache| cache.get(&path).unwrap().result.clone());
        assert_eq!(*result.wait(), Status::Text);
    }
}

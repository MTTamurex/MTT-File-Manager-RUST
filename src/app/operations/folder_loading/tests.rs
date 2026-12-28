use super::{load_pipeline::directory_path, preserve_empty_listing_on_reload, tab_listing_path};
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use std::path::Path;

#[test]
fn reload_from_drive_navigation_invalidates_only_the_listing_read_by_the_job() {
    let view = String::from("D:");
    let short = Path::new(&view);
    let job_path = directory_path(&view);
    let cache = DirectoryCache::new();
    let dirty = DirectoryDirtyRegistry::new();
    cache.put(short.to_owned(), Vec::new());
    cache.put(job_path.clone(), Vec::new());
    let scan = dirty.observe(&job_path);
    let relative = dirty.observe(short);

    let reload = tab_listing_path(&view).into_owned();
    assert_eq!(reload.as_os_str(), job_path.as_os_str());
    assert_eq!(reload, Path::new(r"D:\"));
    assert!(cache.get(&reload).is_some());
    dirty.mark_dirty(&reload);
    cache.invalidate(&reload);

    assert!(scan.changed() && dirty.is_dirty(&job_path) && cache.get(&job_path).is_none());
    assert!(!relative.changed() && !dirty.is_dirty(short) && cache.get(short).is_some());
    assert_eq!(view, "D:");
}

#[test]
fn completed_empty_listing_is_preserved_during_reload() {
    assert!(preserve_empty_listing_on_reload(false, false, false));
}

#[test]
fn repeated_reload_keeps_the_preserved_empty_listing() {
    assert!(preserve_empty_listing_on_reload(true, true, false));
}

#[test]
fn restarting_initial_load_does_not_claim_a_complete_listing() {
    assert!(!preserve_empty_listing_on_reload(true, false, false));
}

#[test]
fn retrying_failed_load_does_not_preserve_an_empty_listing() {
    assert!(!preserve_empty_listing_on_reload(false, false, true));
    assert!(!preserve_empty_listing_on_reload(true, true, true));
}

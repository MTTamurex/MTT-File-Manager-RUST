//! User actions of a Properties window: Apply (OK / Apply buttons) and checksums.
use super::loader::{load_general, load_tab, Shared, Waker};
use super::model::{HashJob, Load, Request, Tab};
use crate::infrastructure::windows::file_properties::hashes::{self, Algorithm};
use crate::infrastructure::windows::file_properties::{attributes, details, PropertiesTarget};
use crate::infrastructure::windows::ComScope;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

pub fn start_hash(shared: &Shared, waker: &Waker, algorithm: Algorithm) {
    let (path, total, cancel, generation) = {
        let mut model = shared.lock();
        let PropertiesTarget::File(path) = &model.target else {
            return;
        };
        if model.hashes.job.is_some() || model.hashes.values.contains_key(&algorithm) {
            return;
        }
        let path = path.clone();
        let total = model
            .general
            .ready()
            .and_then(|infos| infos.first())
            .map_or(0, |info| info.size);
        model.hash_cancel = Arc::new(AtomicBool::new(false));
        model.hashes.error = None;
        model.hashes.job = Some(HashJob {
            algorithm,
            done: 0,
            total,
        });
        (path, total, model.hash_cancel.clone(), model.generation)
    };
    let (shared, waker) = (shared.clone(), waker.clone());
    let _ = std::thread::Builder::new()
        .name("properties-hash".into())
        .spawn(move || {
            let mut last = Instant::now();
            let result = hashes::compute(&path, algorithm, &cancel, |done| {
                if last.elapsed() >= PROGRESS_INTERVAL {
                    last = Instant::now();
                    let mut model = shared.lock();
                    if model.generation == generation {
                        model.hashes.job = Some(HashJob {
                            algorithm,
                            done,
                            total,
                        });
                    }
                    drop(model);
                    waker.wake();
                }
            });
            let mut model = shared.lock();
            if model.generation != generation {
                return;
            }
            model.hashes.job = None;
            match result {
                Ok(Some(value)) => {
                    model.hashes.values.insert(algorithm, value);
                }
                Ok(None) => {}
                Err(error) => model.hashes.error = Some(error),
            }
            drop(model);
            waker.wake();
        });
}

pub fn cancel_hash(shared: &Shared) {
    shared.lock().hash_cancel.store(true, Ordering::Relaxed);
}

/// Applies attributes (to folder contents too when `recursive`), Unblock and
/// Details, then asks the main window to rename (its file operation worker
/// renames), and reloads.
pub fn apply(shared: &Shared, waker: &Waker, recursive: bool) {
    let (target, edits, baseline, generation) = {
        let mut model = shared.lock();
        if model.applying || !model.is_dirty() {
            return;
        }
        model.applying = true;
        model.error = None;
        (
            model.target.clone(),
            model.edits.clone(),
            model.baseline.clone(),
            model.generation,
        )
    };
    let (shared, waker) = (shared.clone(), waker.clone());
    let _ = std::thread::Builder::new()
        .name("properties-apply".into())
        .spawn(move || {
            let _com = ComScope::sta();
            let paths = target.paths();
            let mut errors = Vec::new();
            let change = edits.attributes.change_from(&baseline.attributes);
            if !change.is_empty() && !matches!(target, PropertiesTarget::Drive(_)) {
                let summary =
                    attributes::apply_all(&paths, &change, recursive, &AtomicBool::new(false));
                errors.extend(summary.first_error);
            }
            if edits.unblock {
                errors.extend(
                    paths
                        .iter()
                        .filter_map(|path| attributes::unblock(path).err())
                        .map(|error| error.to_string()),
                );
            }
            let detail_changes: Vec<_> = edits
                .details
                .iter()
                .filter(|(id, value)| baseline.details.get(*id) != Some(*value))
                .map(|(id, (multi, text))| (*id, *multi, text.clone()))
                .collect();
            if let (PropertiesTarget::File(path), false) = (&target, detail_changes.is_empty()) {
                if let Err(error) = details::write(path, &detail_changes) {
                    errors.push(error);
                }
            }
            finish(
                &shared,
                &waker,
                generation,
                &target,
                edits.name.trim(),
                &baseline.name,
                errors,
            );
        });
}

fn finish(
    shared: &Shared,
    waker: &Waker,
    generation: u64,
    target: &PropertiesTarget,
    name: &str,
    old_name: &str,
    errors: Vec<String>,
) {
    let renamed = !name.is_empty() && name != old_name;
    let mut fallback = None;
    let reload_details = {
        let mut model = shared.lock();
        if model.generation != generation {
            return;
        }
        model.applying = false;
        model.error = errors.into_iter().next();
        if renamed {
            match target {
                PropertiesTarget::File(path) | PropertiesTarget::Folder(path) => {
                    model.requests.push(Request::Rename {
                        path: path.clone(),
                        new_name: name.to_string(),
                    });
                    let renamed_path = path.with_file_name(name);
                    model.target = if matches!(target, PropertiesTarget::Folder(_)) {
                        PropertiesTarget::Folder(renamed_path)
                    } else {
                        PropertiesTarget::File(renamed_path)
                    };
                    fallback = Some(path.clone());
                }
                PropertiesTarget::Drive(path) => model.requests.push(Request::Rename {
                    path: path.clone(),
                    new_name: name.to_string(),
                }),
                PropertiesTarget::Multi(_) => {}
            }
            model.hashes = Default::default();
        }
        model.generation += 1;
        model.details = Load::Idle;
        model.security = Load::Idle;
        model.tab == Tab::Details
    };
    waker.wake_main();
    if renamed && matches!(target, PropertiesTarget::Drive(_)) {
        // The label is set by the main window's worker; give it a moment.
        std::thread::sleep(Duration::from_millis(600));
    }
    load_general(shared, waker, fallback);
    if reload_details {
        load_tab(shared, waker, Tab::Details);
    }
}

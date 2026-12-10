//! Background reads for a Properties window. Results land in the shared model,
//! then the window repaints; results of an older generation are dropped.
use super::model::{Edits, IconImage, Load, Tab, Totals, WindowModel};
use crate::infrastructure::windows::file_properties::{
    details, drive, general, security, signature, PropertiesTarget,
};
use crate::infrastructure::windows::ComScope;
use eframe::egui;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub type Shared = Arc<Mutex<WindowModel>>;

/// Repaints the window (and the main window, which serves its requests).
#[derive(Clone)]
pub struct Waker {
    pub ctx: egui::Context,
    pub id: egui::ViewportId,
}

impl Waker {
    pub fn wake(&self) {
        self.ctx.request_repaint_of(self.id);
    }

    pub fn wake_main(&self) {
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// Runs `apply` on the model when `generation` is still current, then repaints.
fn update(shared: &Shared, waker: &Waker, generation: u64, apply: impl FnOnce(&mut WindowModel)) {
    {
        let mut model = shared.lock();
        if model.generation != generation {
            return;
        }
        apply(&mut model);
    }
    waker.wake();
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(format!("properties-{name}"))
        .spawn(work);
}

/// (Re)reads the General tab. `fallback` is the path before a rename, used if
/// the new one never appears.
pub fn load_general(shared: &Shared, waker: &Waker, fallback: Option<PathBuf>) {
    let (target, cancel, generation, has_totals) = {
        let mut model = shared.lock();
        // A reload keeps showing the previous facts until the new ones arrive.
        if model.general.ready().is_none() {
            model.general = Load::Loading;
        }
        (
            model.target.clone(),
            model.cancel.clone(),
            model.generation,
            model.totals.ready().is_some(),
        )
    };
    let (shared, waker) = (shared.clone(), waker.clone());
    spawn("general", move || {
        let _com = ComScope::sta();
        load_icon(&shared, &waker, generation, &target);
        if let PropertiesTarget::Drive(path) = &target {
            let facts = drive::read(path);
            update(&shared, &waker, generation, |model| {
                model.edits.name = facts.as_ref().map(|f| f.label.clone()).unwrap_or_default();
                model.baseline.name = model.edits.name.clone();
                model.drive = facts.map_or_else(|| Load::Failed(String::new()), Load::Ready);
            });
            return;
        }
        let paths = target.paths();
        let infos = match read_all(&paths, &cancel) {
            Ok(infos) => infos,
            Err(error) => {
                if let (Some(old), PropertiesTarget::File(_) | PropertiesTarget::Folder(_)) =
                    (fallback, &target)
                {
                    revert_target(&shared, &waker, generation, old);
                    return;
                }
                update(&shared, &waker, generation, |model| {
                    model.general = Load::Failed(error)
                });
                return;
            }
        };
        // Sizes do not change with attributes or names: computed once.
        let has_folder = infos.iter().any(|info| info.is_dir) && !has_totals;
        update(&shared, &waker, generation, |model| {
            let attributes: Vec<_> = infos.iter().map(|info| info.attributes).collect();
            let details = std::mem::take(&mut model.edits.details);
            let baseline_details = std::mem::take(&mut model.baseline.details);
            model.edits = Edits {
                name: match &model.target {
                    PropertiesTarget::Multi(_) => String::new(),
                    _ => infos
                        .first()
                        .map(|info| info.name.clone())
                        .unwrap_or_default(),
                },
                attributes: super::model::AttributeChoice::of(&attributes),
                unblock: false,
                details,
            };
            model.baseline = Edits {
                details: baseline_details,
                ..model.edits.clone()
            };
            model.general = Load::Ready(infos.clone());
            if has_folder {
                model.totals = Load::Loading;
            }
        });
        // Read up front: the Digital Signatures tab exists only for signed files.
        if let PropertiesTarget::File(path) = &target {
            let signed = signature::inspect(path);
            update(&shared, &waker, generation, |model| {
                model.signature = Load::Ready(signed)
            });
        }
        if has_folder {
            let totals = totals(&infos, &paths, &cancel);
            update(&shared, &waker, generation, |model| {
                model.totals = totals.map_or(Load::Idle, Load::Ready)
            });
        }
    });
}

/// A renamed item may take a moment to appear under its new name.
fn read_all(paths: &[PathBuf], cancel: &AtomicBool) -> Result<Vec<general::GeneralInfo>, String> {
    let mut attempts = 0;
    loop {
        match paths.iter().map(|path| general::read(path)).collect() {
            Ok(infos) => return Ok(infos),
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && attempts < 20
                    && !cancel.load(Ordering::Relaxed) =>
            {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn revert_target(shared: &Shared, waker: &Waker, generation: u64, old: PathBuf) {
    let revert = {
        let mut model = shared.lock();
        if model.generation != generation {
            return;
        }
        model.target = if old.is_dir() {
            PropertiesTarget::Folder(old)
        } else {
            PropertiesTarget::File(old)
        };
        model.generation += 1;
        true
    };
    if revert {
        load_general(shared, waker, None);
    }
}

/// `None` when cancelled. Selected files count themselves; folders add their contents.
fn totals(
    infos: &[general::GeneralInfo],
    paths: &[PathBuf],
    cancel: &Arc<AtomicBool>,
) -> Option<Totals> {
    let single_folder = paths.len() == 1;
    let mut totals = Totals::default();
    for (info, path) in infos.iter().zip(paths) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if !info.is_dir {
            totals.size += info.size;
            totals.files += 1;
            continue;
        }
        if !single_folder {
            totals.folders += 1;
        }
        // Links are not followed: their target is not part of this folder.
        if info.is_link {
            continue;
        }
        let (size, files, folders) = folder_size(path, cancel)?;
        totals.size += size;
        totals.files += files;
        totals.folders += folders;
    }
    Some(totals)
}

fn folder_size(path: &Path, cancel: &Arc<AtomicBool>) -> Option<(u64, u64, u64)> {
    let indexed =
        crate::infrastructure::global_search::folder_size(path, || cancel.load(Ordering::Relaxed));
    if let Ok(sizes) = indexed {
        return Some(sizes);
    }
    let scan = crate::infrastructure::windows::folder_size::calculate_folder_size_parallel(
        path,
        cancel,
        |_| {},
    )?;
    Some((scan.total_size, scan.file_count, scan.folder_count))
}

/// Loads a tab's data the first time it is shown.
pub fn load_tab(shared: &Shared, waker: &Waker, tab: Tab) {
    let (path, is_dir, generation) = {
        let mut model = shared.lock();
        let Some(path) = model.target.paths().into_iter().next() else {
            return;
        };
        match tab {
            Tab::Details if model.details.is_idle() => model.details = Load::Loading,
            Tab::Security if model.security.is_idle() => model.security = Load::Loading,
            _ => return,
        }
        let is_dir = !matches!(model.target, PropertiesTarget::File(_));
        (path, is_dir, model.generation)
    };
    let (shared, waker) = (shared.clone(), waker.clone());
    spawn("tab", move || {
        let _com = ComScope::sta();
        if tab == Tab::Details {
            let rows = details::read(&path);
            update(&shared, &waker, generation, |model| {
                if let Ok(rows) = &rows {
                    let editable = editable_details(rows);
                    model.edits.details = editable.clone();
                    model.baseline.details = editable;
                }
                model.details = rows.map_or_else(Load::Failed, Load::Ready);
            });
        } else {
            let info = security::read(&path, is_dir);
            update(&shared, &waker, generation, |model| {
                model.security = info.map_or_else(Load::Failed, Load::Ready)
            });
        }
    });
}

fn editable_details(
    rows: &[details::DetailRow],
) -> std::collections::HashMap<crate::domain::list_columns::PropertyId, (details::FieldKind, String)>
{
    rows.iter()
        .filter_map(|row| match row {
            details::DetailRow::Field(field) if field.editable => {
                Some((field.id, (field.kind, field.value.clone())))
            }
            _ => None,
        })
        .collect()
}

/// The item's own shell icon (program icons included), large.
fn load_icon(shared: &Shared, waker: &Waker, generation: u64, target: &PropertiesTarget) {
    if shared.lock().icon.is_some() {
        return;
    }
    let Some(path) = target.paths().into_iter().next() else {
        return;
    };
    let path = match target {
        PropertiesTarget::Multi(_) => path.parent().map(Path::to_path_buf).unwrap_or(path),
        _ => path,
    };
    let icon = crate::infrastructure::windows::icons::extract_file_icon_by_path(
        &path,
        crate::domain::file_entry::IconSize::Jumbo,
    );
    if let Ok((rgba, width, height)) = icon {
        update(shared, waker, generation, |model| {
            model.icon = Some(IconImage {
                rgba,
                width,
                height,
            });
            model.texture = None;
            model.window_icon = None;
        });
    }
}

//! Keep extension deduplication consistent across dispatch and completion.
use crate::app::state::{IconRequestOutcome, ImageViewerApp};
use crate::domain::file_entry::{is_path_inside_archive, IconSize};
use crate::infrastructure::windows::icons::{canonical_icon_ext, is_per_file_icon_ext};
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const EXTENSION_FAILURE_COOLDOWN: Duration = Duration::from_secs(5);

pub(in crate::app::operations) fn icon_size_suffix(size: IconSize) -> &'static str {
    match size {
        IconSize::Small => "Small",
        IconSize::Large => "Large",
        IconSize::Jumbo => "Jumbo",
    }
}

pub(in crate::app::operations) fn shared_extension_key(
    path: &Path,
    size: IconSize,
) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    // The worker uses a path-specific Shell namespace lookup inside archives.
    if is_per_file_icon_ext(&ext) || is_path_inside_archive(path) {
        return None;
    }
    Some(format!(
        "{}_{}",
        canonical_icon_ext(&ext),
        icon_size_suffix(size)
    ))
}

pub(in crate::app::operations) fn remove_loading_extension(
    loading: &mut FxHashMap<String, u64>,
    key: &str,
    request_id: u64,
) {
    if loading.get(key) == Some(&request_id) {
        loading.remove(key);
    }
}

impl ImageViewerApp {
    pub fn request_icon_load(&mut self, path: PathBuf, size: IconSize) -> IconRequestOutcome {
        let icon_path = crate::ui::preview_panel::ts_preview::shell_icon_path(&self.ui_ctx, &path);
        let path = if icon_path == path {
            path
        } else {
            icon_path.to_owned()
        };
        if self.loading_icons.contains(&path, size) {
            return IconRequestOutcome::Skipped;
        }
        let shared = shared_extension_key(&path, size);
        if let Some(key) = &shared {
            if self.loading_extensions.contains_key(key) {
                return IconRequestOutcome::Skipped;
            }
            if let Some(failed_at) = self.failed_extensions.peek(key) {
                if failed_at.elapsed() < EXTENSION_FAILURE_COOLDOWN {
                    return IconRequestOutcome::Skipped;
                }
                self.failed_extensions.pop(key);
            }
        }

        self.next_icon_request_id = self.next_icon_request_id.wrapping_add(1).max(1);
        let request_id = self.next_icon_request_id;
        if self
            .icon_req_sender
            .try_send((path.clone(), self.generation, size, request_id))
            .is_err()
        {
            return IconRequestOutcome::Backpressured;
        }
        // The UI drains results on this same thread, after dispatch returns.
        self.loading_icons.insert(path, size, request_id);
        if let Some(key) = shared {
            self.loading_extensions.insert(key, request_id);
        }
        IconRequestOutcome::Enqueued
    }
}

#[test]
fn only_shared_shell_icons_use_extension_markers() {
    let key = |path: &str, size| shared_extension_key(Path::new(path), size);
    assert_eq!(key("a.SYS", IconSize::Large), key("b.dll", IconSize::Large));
    assert_eq!(key("a.SYS", IconSize::Jumbo).as_deref(), Some("dll_Jumbo"));
    for path in ["archive.zip/file.sys", "file.exe", "file"] {
        assert_eq!(key(path, IconSize::Large), None);
    }
}

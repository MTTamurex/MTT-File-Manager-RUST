use crate::app::global_search_state::GlobalSearchState;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::indexing_drives;
use crate::infrastructure::windows::{drives, DriveType};
use crate::ui::global_search_overlay::index_status;
use eframe::egui;
use mtt_search_protocol::{drive_bit, drive_mask};
use rust_i18n::t;

fn choices(search: &GlobalSearchState, logical: u32, disabled: u32) -> Vec<char> {
    let available = if index_status::searches_mtt(search) {
        let service = search.status_volumes.iter().map(|v| v.drive_letter);
        let session = search.session_status_volumes.iter().map(|v| v.drive_letter);
        let indexed = service
            .chain(session)
            .filter_map(drive_bit)
            .fold(0, |mask, bit| mask | bit);
        // Discovery can report just the first volume while the other
        // local drives are still being enumerated.
        (logical | indexed) & !disabled
    } else {
        logical
    };
    // Tagged files can also come from outside the index.
    search
        .drive_filter
        .choices(available | drive_mask(&search.cached_available_drives))
}

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let mut logical = match app.drive_state.last_drive_bitmask {
        0 => drives::get_logical_drives_bitmask(),
        mask => mask,
    };
    // Match the Indexing settings page without querying a drive on the UI
    // thread. Session mounts explicitly reported by the index still qualify.
    if index_status::searches_mtt(&app.global_search) {
        for (path, info) in &app.drive_state.drive_info_cache {
            if matches!(info.drive_type, DriveType::Remote | DriveType::Cdrom) {
                if let Some(bit) = drives::extract_drive_letter(path.as_ref()).and_then(drive_bit) {
                    logical &= !bit;
                }
            }
        }
    }
    let search = &mut app.global_search;
    let drives = choices(search, logical, indexing_drives::disabled_mask());
    let filter = &mut search.drive_filter;
    let mut all = filter.is_all();
    if ui.checkbox(&mut all, t!("search.all_drives")).clicked() {
        *filter = Default::default();
    }
    ui.horizontal_wrapped(|ui| {
        for drive in drives {
            let mut selected = filter.contains(drive);
            if ui.checkbox(&mut selected, format!("{drive}:\\")).changed() {
                filter.set(drive, selected);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::everything_search::Unavailable;
    use crate::infrastructure::user_session_search::SessionVolumeStatus;
    use crate::workers::global_search_worker::{SearchEngine, SearchSource};
    use std::sync::mpsc;

    #[test]
    fn available_before_typing_and_independent_of_loaded_pages() {
        let (tx, _) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        let mut search = GlobalSearchState::new(tx, rx);
        let logical = drive_mask(&['C', 'D', 'E']);
        let disabled = drive_mask(&['E']);
        assert_eq!(choices(&search, logical, disabled), ['C', 'D']);
        search
            .status_volumes
            .push(mtt_search_protocol::VolumeStatus {
                drive_letter: 'C',
                state: "ready".into(),
                files_indexed: 12_000,
                phase: String::new(),
                phase_progress: None,
                phase_total: None,
                sizes_loading: false,
                access_scope_progress: None,
            });
        // Discovery reports volumes one at a time. The first status must
        // not hide another local drive that was already offered.
        assert_eq!(choices(&search, logical, disabled), ['C', 'D']);
        for drive in ['D', 'E'] {
            search.session_status_volumes.push(SessionVolumeStatus {
                drive_letter: drive,
                files_indexed: 12_000,
                scanning: false,
                failed: false,
            });
        }
        assert_eq!(choices(&search, 0, disabled), ['C', 'D']);
        search.cached_available_drives = vec!['C'];
        search.drive_filter.set('Z', true);
        assert_eq!(choices(&search, 0, disabled), ['C', 'D', 'Z']);
        search.engine = SearchEngine::Everything;
        assert_eq!(choices(&search, logical, disabled), ['C', 'D', 'E', 'Z']);
        search.result_source = Some(SearchSource::MttFallback(Unavailable::Missing));
        assert_eq!(choices(&search, logical, disabled), ['C', 'D', 'Z']);
    }
}

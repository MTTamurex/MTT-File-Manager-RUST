//! The sync state a Cloud Files provider (OneDrive, Proton Drive, ...) reports
//! to Explorer, queried only on the sync-status worker.
//!
//! File attributes cannot show a pending upload: a file open in Office with
//! unsaved-to-cloud changes looks fully local. Explorer reads the provider's
//! `System.StorageProviderState` instead, and so does this module.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

use eframe::egui;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32;
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DELAYCREATION,
};

use super::status_cache::StatusCache;
use crate::domain::file_entry::SyncStatus;

/// `System.StorageProviderState` and its values, from `propkey.h`.
const PKEY_STORAGE_PROVIDER_STATE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xe77e90df_6271_4f5b_834f_2dd1f245dda4),
    pid: 3,
};
const STORAGEPROVIDERSTATE_SPARSE: u32 = 1;
const STORAGEPROVIDERSTATE_IN_SYNC: u32 = 2;
const STORAGEPROVIDERSTATE_PINNED: u32 = 3;
const STORAGEPROVIDERSTATE_PENDING_UPLOAD: u32 = 4;
const STORAGEPROVIDERSTATE_PENDING_DOWNLOAD: u32 = 5;
const STORAGEPROVIDERSTATE_TRANSFERRING: u32 = 6;
const STORAGEPROVIDERSTATE_PENDING_UNSPECIFIED: u32 = 10;

/// Maps a `System.StorageProviderState` value to a badge. States without a
/// badge of their own (none, error, warning, excluded) return `None`, so the
/// caller keeps the attribute-based status.
fn status_from_provider_state(state: u32) -> Option<SyncStatus> {
    match state {
        STORAGEPROVIDERSTATE_SPARSE => Some(SyncStatus::CloudOnly),
        STORAGEPROVIDERSTATE_IN_SYNC => Some(SyncStatus::LocallyAvailable),
        STORAGEPROVIDERSTATE_PINNED => Some(SyncStatus::Pinned),
        STORAGEPROVIDERSTATE_PENDING_UPLOAD
        | STORAGEPROVIDERSTATE_PENDING_DOWNLOAD
        | STORAGEPROVIDERSTATE_TRANSFERRING
        | STORAGEPROVIDERSTATE_PENDING_UNSPECIFIED => Some(SyncStatus::Syncing),
        _ => None,
    }
}

fn read_provider_state(path: &Path) -> Option<u32> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the worker thread initializes COM; the UTF-16 buffer outlives the
    // calls. GPS_FASTPROPERTIESONLY does not include the provider's state;
    // GPS_DELAYCREATION does, without opening the file to read it.
    unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreFromParsingName(PCWSTR(wide.as_ptr()), None, GPS_DELAYCREATION)
                .ok()?;
        let value = store.GetValue(&PKEY_STORAGE_PROVIDER_STATE).ok()?;
        PropVariantToUInt32(&value).ok()
    }
}

/// The provider's badge for `path`, falling back to its Cloud Files attributes.
fn query_status(path: &Path) -> Option<SyncStatus> {
    let attribute_status = super::attributes::sync_status_for_cloud_path(path);
    // Never hand a cloud-only file to the Shell: a property handler could
    // download its content.
    if attribute_status == Some(SyncStatus::CloudOnly) {
        return attribute_status;
    }
    read_provider_state(path)
        .and_then(status_from_provider_state)
        .or(attribute_status)
}

/// The last known badge for `path`, or `None` until the worker has read it.
pub(super) fn cached_status(path: &Path, ctx: &egui::Context) -> Option<SyncStatus> {
    static CACHE: OnceLock<StatusCache> = OnceLock::new();
    CACHE
        .get_or_init(|| StatusCache::spawn("cloud-provider-status", |_| query_status))
        .cached(path, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_and_transferring_states_show_syncing() {
        for state in [
            STORAGEPROVIDERSTATE_PENDING_UPLOAD,
            STORAGEPROVIDERSTATE_PENDING_DOWNLOAD,
            STORAGEPROVIDERSTATE_TRANSFERRING,
            STORAGEPROVIDERSTATE_PENDING_UNSPECIFIED,
        ] {
            assert_eq!(status_from_provider_state(state), Some(SyncStatus::Syncing));
        }
    }

    #[test]
    fn settled_states_map_to_their_badges() {
        assert_eq!(
            status_from_provider_state(STORAGEPROVIDERSTATE_SPARSE),
            Some(SyncStatus::CloudOnly)
        );
        assert_eq!(
            status_from_provider_state(STORAGEPROVIDERSTATE_IN_SYNC),
            Some(SyncStatus::LocallyAvailable)
        );
        assert_eq!(
            status_from_provider_state(STORAGEPROVIDERSTATE_PINNED),
            Some(SyncStatus::Pinned)
        );
        assert_eq!(status_from_provider_state(0), None);
        assert_eq!(status_from_provider_state(7), None);
    }

    /// Manual probe: set `MTT_PROVIDER_STATE_PROBE` to a file or folder in a
    /// sync root; a folder probes each of its entries.
    #[test]
    #[ignore]
    fn probe_provider_state() {
        let Ok(path) = std::env::var("MTT_PROVIDER_STATE_PROBE") else {
            return;
        };
        let _com = crate::infrastructure::windows::ComScope::sta();
        let path = Path::new(&path);
        let paths: Vec<_> = match std::fs::read_dir(path) {
            Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
            Err(_) => vec![path.to_path_buf()],
        };
        let started = std::time::Instant::now();
        let mut counts = std::collections::BTreeMap::new();
        for path in &paths {
            *counts
                .entry(format!("{:?}", query_status(path)))
                .or_insert(0) += 1;
        }
        println!(
            "{} entries in {:?}: {counts:?}",
            paths.len(),
            started.elapsed()
        );
    }
}

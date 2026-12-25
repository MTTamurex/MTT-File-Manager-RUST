//! Raw MFT reads during authorization and folder-size repair must use the
//! device discovered by the indexer, including the same change journal.
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

use super::IndexedVolume;

pub(crate) struct Device(File);

impl Device {
    pub(crate) fn open(volume: &IndexedVolume) -> Result<Self, String> {
        if volume.journal_id == 0 {
            return Err("No journal for this index".into());
        }
        let name = volume.device_path().ok_or("Volume GUID unavailable")?;
        let file = File::options()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(name)
            .map_err(|error| format!("Opening the indexed volume failed: {error}"))?;
        let device = Self(file);
        if crate::usn_journal::query_usn_journal(device.handle())?.journal_id != volume.journal_id {
            return Err("Indexed volume journal changed".into());
        }
        Ok(device)
    }

    pub(crate) fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

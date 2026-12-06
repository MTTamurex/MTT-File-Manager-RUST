//! Folders that host another volume stay with Shell: renaming one into the
//! bin would carry the mounted volume along with it.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_FILES};
use windows::Win32::Storage::FileSystem::{
    FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, GetVolumePathNamesForVolumeNameW,
};

/// Every folder (not drive root) where a volume is mounted, lowercased and
/// ending in `\`.
pub(super) struct MountedFolders(Vec<String>);

impl MountedFolders {
    /// `None` when the volumes cannot be listed: no folder can be cleared.
    pub(super) fn load() -> Option<Self> {
        let mut name = [0u16; 64];
        let find = unsafe { FindFirstVolumeW(&mut name) }.ok()?;
        let mut folders = Vec::new();
        let complete = loop {
            match mount_paths(&name) {
                Some(paths) => folders.extend(paths.into_iter().filter(|path| path.len() > 3)),
                None => break false,
            }
            if let Err(error) = unsafe { FindNextVolumeW(find, &mut name) } {
                // Anything other than the end of the list leaves volumes unseen.
                break error.code() == ERROR_NO_MORE_FILES.to_hresult();
            }
        };
        let _ = unsafe { FindVolumeClose(find) };
        complete.then(|| Self::from_paths(folders))
    }

    pub(super) fn from_paths(paths: Vec<String>) -> Self {
        Self(
            paths
                .into_iter()
                .map(|path| {
                    let mut path = path.to_lowercase();
                    if !path.ends_with('\\') {
                        path.push('\\');
                    }
                    path
                })
                .collect(),
        )
    }

    /// Whether a volume is mounted anywhere inside `folder` (`X:\...`).
    pub(super) fn any_inside(&self, folder: &str) -> bool {
        let mut prefix = folder.to_lowercase();
        prefix.push('\\');
        self.0.iter().any(|mount| mount.starts_with(&prefix))
    }
}

/// The `X:\...\` paths a volume is mounted at.
fn mount_paths(volume_name: &[u16]) -> Option<Vec<String>> {
    let name = PCWSTR(volume_name.as_ptr());
    let mut buffer = vec![0u16; 512];
    loop {
        let mut needed = 0u32;
        match unsafe { GetVolumePathNamesForVolumeNameW(name, Some(&mut buffer), &mut needed) } {
            Ok(()) => break,
            Err(error)
                if error.code() == ERROR_MORE_DATA.to_hresult()
                    && needed as usize > buffer.len() =>
            {
                buffer.resize(needed as usize, 0);
            }
            Err(_) => return None,
        }
    }
    Some(
        buffer
            .split(|&unit| unit == 0)
            .take_while(|path| !path.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}

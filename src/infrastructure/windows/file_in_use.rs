//! Read-only Restart Manager queries. Keep each file in a separate session:
//! Windows reports the union of all applications using the registered files.

use crate::infrastructure::cleanup_rules::valid_cleanup_root;
use crate::infrastructure::cleanup_scan::is_reparse_point;
use crate::infrastructure::delete_engine::permanent::pin_read_ancestors;
use crate::infrastructure::security::normalize_for_shell_apis;
use std::collections::BTreeSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, Prefix};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_LOCK_VIOLATION, ERROR_MORE_DATA, ERROR_SHARING_VIOLATION, ERROR_SUCCESS,
    ERROR_USER_MAPPED_FILE, WIN32_ERROR,
};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};

pub(crate) fn is_lock_error(code: u32) -> bool {
    matches!(
        WIN32_ERROR(code),
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_USER_MAPPED_FILE
    )
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this object owns one successfully started session.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

/// Called off the UI thread. The file or its lock may already be gone.
pub(crate) fn programs(path: &Path) -> Option<String> {
    if !valid_cleanup_root(path)
        || !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    // The cleanup worker has released its pins. Recheck the path before
    // passing it to Windows; Restart Manager doesn't accept directories.
    let _pins = pin_read_ancestors(path.parent()?).ok()?;
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || is_reparse_point(&metadata) {
        return None;
    }
    let file: Vec<u16> = normalize_for_shell_apis(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the session key buffer includes space for the terminating NUL.
    if unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) } != ERROR_SUCCESS {
        return None;
    }
    let session = Session(handle);
    // SAFETY: the path remains NUL-terminated and live through registration.
    let registered =
        unsafe { RmRegisterResources(session.0, Some(&[PCWSTR(file.as_ptr())]), None, None) };
    if registered != ERROR_SUCCESS {
        return None;
    }

    // Usually one query suffices. The list can grow between calls.
    let mut entries = vec![RM_PROCESS_INFO::default(); 4];
    for _ in 0..3 {
        let mut needed = 0;
        let mut count = entries.len() as u32;
        let mut reboot_reasons = 0;
        // SAFETY: count is the capacity of the initialized output slice.
        let status = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                Some(entries.as_mut_ptr()),
                &mut reboot_reasons,
            )
        };
        match status {
            ERROR_SUCCESS => return names(entries.get(..count as usize)?),
            ERROR_MORE_DATA if needed as usize > entries.len() && needed <= 4096 => {
                entries.resize(needed as usize, RM_PROCESS_INFO::default());
            }
            _ => return None,
        }
    }
    None
}

fn names(entries: &[RM_PROCESS_INFO]) -> Option<String> {
    fn text(buffer: &[u16]) -> String {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end]).trim().to_owned()
    }
    let mut names = BTreeSet::new();
    for entry in entries {
        let mut name = text(&entry.strAppName);
        if name.is_empty() {
            name = text(&entry.strServiceShortName);
        }
        if !name.is_empty() {
            names.insert(name);
        }
    }
    (!names.is_empty()).then(|| names.into_iter().collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    #[test]
    fn names_ignore_blanks_and_repeat_instances_and_include_services() {
        let mut app = RM_PROCESS_INFO::default();
        let mut service = RM_PROCESS_INFO::default();
        app.strAppName[..6].copy_from_slice(&"Editor".encode_utf16().collect::<Vec<_>>());
        service.strServiceShortName[..3].copy_from_slice(&"App".encode_utf16().collect::<Vec<_>>());
        assert_eq!(names(&[app, service, app]).as_deref(), Some("App, Editor"));
        assert!(names(&[RM_PROCESS_INFO::default()]).is_none());
    }

    #[test]
    fn restart_manager_finds_a_program_holding_an_open_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file.tmp");
        let _holder = std::fs::File::options()
            .create_new(true)
            .write(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        assert!(programs(&path).is_some());
        assert!(programs(root.path()).is_none());
        assert!(programs(&root.path().join("missing.tmp")).is_none());
    }
}

//! Security descriptors by NTFS security id, and access checks against them.
//!
//! A security id names one descriptor in `$Secure` for the life of the
//! volume, so a descriptor read once (as LocalSystem) is reused for every
//! directory with that id and for every client.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    AccessCheck, GetFileSecurityW, DACL_SECURITY_INFORMATION, GENERIC_MAPPING,
    GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET, PSECURITY_DESCRIPTOR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_LIST_DIRECTORY,
};

/// (volume serial, security id)
type DescriptorKey = (u32, u32);
/// `None`: the descriptor could not be read; check those directories live.
type Descriptor = Option<Arc<[u8]>>;

fn cache() -> &'static Mutex<HashMap<DescriptorKey, Descriptor>> {
    static CACHE: OnceLock<Mutex<HashMap<DescriptorKey, Descriptor>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn read_descriptor(path: &str) -> Descriptor {
    let wide: Vec<u16> = OsStr::new(&format!(r"\\?\{path}"))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let info =
        (OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION).0;
    let mut needed = 0u32;
    unsafe {
        let _ = GetFileSecurityW(PCWSTR(wide.as_ptr()), info, None, 0, &mut needed);
    }
    if needed == 0 {
        return None;
    }
    let mut buffer = vec![0u8; needed as usize];
    let ok = unsafe {
        GetFileSecurityW(
            PCWSTR(wide.as_ptr()),
            info,
            Some(PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast())),
            needed,
            &mut needed,
        )
    };
    ok.as_bool().then(|| Arc::from(buffer))
}

/// Whether the descriptor of security id `id` was already read (or found
/// unreadable), so no directory path is needed to get it.
pub(super) fn is_cached(volume_serial: u32, id: u32) -> bool {
    cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains_key(&(volume_serial, id))
}

/// Descriptor of security id `id`, read from `path` (a directory that has
/// that id) on first use; `None` if it is not cached and no path is given.
/// Must run as LocalSystem, not impersonating.
pub(super) fn descriptor(volume_serial: u32, id: u32, path: Option<&str>) -> Descriptor {
    let key = (volume_serial, id);
    if let Some(found) = cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&key)
    {
        return found.clone();
    }
    let read = read_descriptor(path?);
    cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(key, read.clone());
    read
}

/// Whether `token` may read a directory (what `CreateFileW(GENERIC_READ)`
/// asks) judged by the cached descriptor of its security id, without opening
/// it. `None` when the descriptor is not cached or unreadable, or the check
/// failed: callers then open the directory as the client.
pub(crate) fn cached_read_access(token: HANDLE, volume_serial: u32, id: u32) -> Option<bool> {
    let descriptor = cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&(volume_serial, id))
        .cloned()
        .flatten()?;
    check(&descriptor, token, FILE_GENERIC_READ.0)
}

/// Whether `token` (an impersonation token) may list a directory protected
/// by `descriptor`. `None` when the check itself failed.
pub(super) fn can_list(descriptor: &[u8], token: HANDLE) -> Option<bool> {
    check(descriptor, token, FILE_LIST_DIRECTORY.0)
}

fn check(descriptor: &[u8], token: HANDLE, desired_access: u32) -> Option<bool> {
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ.0,
        GenericWrite: FILE_GENERIC_WRITE.0,
        GenericExecute: FILE_GENERIC_EXECUTE.0,
        GenericAll: FILE_ALL_ACCESS.0,
    };
    // Large enough for any privilege the check could report.
    let mut privileges = [0u8; 256];
    let mut privileges_len = privileges.len() as u32;
    let mut granted = 0u32;
    let mut status = windows::core::BOOL::default();
    unsafe {
        AccessCheck(
            PSECURITY_DESCRIPTOR(descriptor.as_ptr() as *mut _),
            token,
            desired_access,
            &mapping,
            Some(privileges.as_mut_ptr().cast::<PRIVILEGE_SET>()),
            &mut privileges_len,
            &mut granted,
            &mut status,
        )
    }
    .ok()?;
    Some(status.as_bool())
}

#[cfg(test)]
#[path = "descriptors_tests.rs"]
mod tests;

//! Security descriptors by NTFS security id, and access checks against them.
//!
//! A security id names one descriptor in `$Secure` for the life of the
//! volume, so a descriptor read once (as LocalSystem) is reused for every
//! directory with that id and for every client.

use std::collections::HashMap;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;

use parking_lot::RwLock;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    AccessCheck, GetKernelObjectSecurity, DACL_SECURITY_INFORMATION, GENERIC_MAPPING,
    GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET, PSECURITY_DESCRIPTOR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_LIST_DIRECTORY, READ_CONTROL,
};

use super::IndexedVolume;

type Descriptors = HashMap<u32, Arc<[u8]>>;

/// Owned by one generation of one index. An old reader may finish after a
/// remount without publishing anything to the replacement's cache.
#[derive(Clone, Default)]
pub(crate) struct DescriptorCache(Arc<RwLock<Descriptors>>);

impl DescriptorCache {
    pub(super) fn is_cached(&self, id: u32) -> bool {
        self.0.read().contains_key(&id)
    }

    /// Cache only a successful read of the expected directory and security id.
    /// I/O runs as the service and never holds a cache or index lock.
    pub(super) fn descriptor(
        &self,
        volume: &IndexedVolume,
        id: u32,
        frn: u64,
        path: Option<&str>,
        read_id: &impl Fn(u64) -> Option<u32>,
    ) -> Option<Arc<[u8]>> {
        if let Some(found) = self.0.read().get(&id) {
            return Some(found.clone());
        }
        let file = volume.open(path?, Some(frn), READ_CONTROL.0).ok()?;
        if read_id(frn)? != id {
            return None;
        }
        let read = read_descriptor(&file)?;
        if read_id(frn)? != id {
            return None;
        }
        Some(self.0.write().entry(id).or_insert(read).clone())
    }

    /// A cache miss or failed access check requires a live directory open.
    pub(crate) fn cached_read_access(&self, token: HANDLE, id: u32) -> Option<bool> {
        let descriptor = self.0.read().get(&id)?.clone();
        check(&descriptor, token, FILE_GENERIC_READ.0)
    }
}

fn read_descriptor(file: &File) -> Option<Arc<[u8]>> {
    let handle = HANDLE(file.as_raw_handle());
    let info =
        (OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION).0;
    let mut needed = 0u32;
    unsafe {
        let _ = GetKernelObjectSecurity(handle, info, None, 0, &mut needed);
    }
    if needed == 0 {
        return None;
    }
    let mut buffer = vec![0u8; needed as usize];
    unsafe {
        GetKernelObjectSecurity(
            handle,
            info,
            Some(PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast())),
            needed,
            &mut needed,
        )
    }
    .ok()?;
    Some(Arc::from(buffer))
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

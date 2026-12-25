use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetSecurityDescriptorLength, ImpersonateSelf, RevertToSelf, SecurityImpersonation,
    PSECURITY_DESCRIPTOR, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use super::*;
use crate::file_index::{VolumeIndex, FRN_MASK};

/// Self-relative descriptor bytes for an SDDL string.
fn sddl(text: PCWSTR) -> Vec<u8> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        let len = GetSecurityDescriptorLength(descriptor) as usize;
        let bytes = std::slice::from_raw_parts(descriptor.0 as *const u8, len).to_vec();
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        bytes
    }
}

/// An impersonation token of this process, as `AccessCheck` requires.
fn own_token<T>(check: impl FnOnce(HANDLE) -> T) -> T {
    unsafe {
        ImpersonateSelf(SecurityImpersonation).unwrap();
        let mut token = HANDLE::default();
        OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token).unwrap();
        RevertToSelf().unwrap();
        let result = check(token);
        let _ = CloseHandle(token);
        result
    }
}

#[test]
fn access_check_follows_the_descriptor() {
    // Owner/group: built-in administrators; Everyone may list / is denied.
    let open = sddl(w!("O:BAG:BAD:(A;;FA;;;WD)"));
    let denied = sddl(w!("O:BAG:BAD:(D;;FA;;;WD)(A;;FA;;;WD)"));
    own_token(|token| {
        assert_eq!(can_list(&open, token), Some(true));
        assert_eq!(can_list(&denied, token), Some(false));
    });
}

#[test]
fn reads_and_caches_a_directory_descriptor() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let file = File::options()
        .access_mode((READ_CONTROL | FILE_READ_ATTRIBUTES).0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    let actual = crate::access_scope::DirectoryIdentity::read(&file).unwrap();
    let mut index = VolumeIndex::empty(path.chars().next().unwrap());
    index.volume_serial = actual.serial;
    index.volume_id = IndexedVolume::test_root(path);
    index.journal_id = 1;
    let volume = IndexedVolume::of(&index);
    let cache = index.descriptors();
    let frn = actual.file_id & FRN_MASK;
    // Only reading the raw volume needs elevation. Use the real directory
    // handle and descriptor with a controlled sequence of MFT responses.
    let id = 77;
    let read_id = |number| (number == frn).then_some(id);
    assert!(!cache.is_cached(id));
    assert!(cache.descriptor(&volume, id, frn, None, &read_id).is_none());
    assert!(cache
        .descriptor(&volume, id, frn ^ 1, Some(path), &|_| Some(id))
        .is_none());
    assert!(cache
        .descriptor(&volume, id ^ 1, frn, Some(path), &read_id)
        .is_none());
    let change = std::cell::Cell::new(id);
    assert!(cache
        .descriptor(&volume, id, frn, Some(path), &|_| Some(
            change.replace(id + 1)
        ))
        .is_none());
    assert!(!cache.is_cached(id));
    let first = cache
        .descriptor(&volume, id, frn, Some(path), &read_id)
        .expect("own temp dir is readable");
    assert!(cache.is_cached(id));
    let cached = cache
        .descriptor(&volume, id, frn, None, &|_| panic!("cached"))
        .expect("cached by id, no path needed");
    assert_eq!(first, cached);
    own_token(|token| assert_eq!(can_list(&first, token), Some(true)));
}

#[test]
fn another_volume_with_the_same_serial_and_security_id_cannot_reuse_a_grant() {
    let mut first = VolumeIndex::empty('C');
    let mut other = VolumeIndex::empty('D');
    first.volume_serial = 0xFFFF_FFF1;
    other.volume_serial = first.volume_serial;
    first.volume_id = "first".into();
    other.volume_id = "other".into();
    let open = sddl(w!("O:BAG:BAD:(A;;FA;;;WD)"));
    first.descriptors().0.write().insert(77, open.into());
    let old = first.descriptors().clone();
    own_token(|token| {
        assert_eq!(old.cached_read_access(token, 77), Some(true));
        assert_eq!(other.descriptors().cached_read_access(token, 77), None);
        let denied = sddl(w!("O:BAG:BAD:(D;;FA;;;WD)(A;;FA;;;WD)"));
        other.descriptors().0.write().insert(77, denied.into());
        assert_eq!(
            other.descriptors().cached_read_access(token, 77),
            Some(false)
        );
        assert_eq!(old.cached_read_access(token, 77), Some(true));
        first.clear();
        assert_eq!(first.descriptors().cached_read_access(token, 77), None);
        assert_eq!(old.cached_read_access(token, 77), Some(true));
    });
}

use super::*;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_FLAG_BACKUP_SEMANTICS, READ_CONTROL,
};

fn current_user() -> String {
    crate::infrastructure::windows::folder_access::process_user_sid().unwrap()
}

pub(in super::super) fn create_folder(path: &Path, grants: &str) {
    let sid = current_user();
    let sddl: Vec<_> =
        format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA){grants}\0")
            .encode_utf16()
            .collect();
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        let _descriptor = LocalAllocation(descriptor.0);
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&attrs)).unwrap();
    }
}

#[test]
fn accepts_only_a_private_bin_and_checks_the_owner_as_a_sid() {
    let temp = tempfile::tempdir().unwrap();
    let sid = current_user();
    let folder = temp.path().join("private");
    create_folder(&folder, "(A;OICIIO;FA;;;CO)");
    let file = File::options()
        .access_mode(READ_CONTROL.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(&folder)
        .unwrap();
    assert!(private_to(&file, &sid.to_lowercase()));
    assert!(!private_to(&file, "S-1-5-21-1000-2000-3000-4000"));
    assert!(!private_to(&file, "invalid"));
    let metadata_only = File::options()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(&folder)
        .unwrap();
    assert!(!private_to(&metadata_only, &sid));
}

#[test]
fn refuses_other_accounts_even_for_inherited_only_or_read_grants() {
    for grant in [
        "(A;;FA;;;WD)",
        "(A;OICIIO;FR;;;BU)",
        "(A;;FW;;;AU)",
        "(A;;FR;;;WD)",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("shared");
        create_folder(&folder, grant);
        let file = File::options()
            .access_mode(READ_CONTROL.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(folder)
            .unwrap();
        assert!(!private_to(&file, &current_user()));
    }
}

#[test]
fn missing_or_empty_acl_is_not_an_authorization() {
    unsafe {
        assert!(!private_acl(std::ptr::null(), PSID::default()));
        assert!(!private_acl(&ACL::default(), PSID::default()));
    }
}

use super::*;
use crate::app::state::FolderLoadError;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::Storage::FileSystem::{
    FILE_ACCESS_RIGHTS, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    READ_CONTROL, SYNCHRONIZE, WRITE_DAC,
};

struct RestoreAcl {
    directory: File,
    _descriptor: LocalAllocation,
    acl: *mut ACL,
}

impl Drop for RestoreAcl {
    fn drop(&mut self) {
        // Keep WRITE_DAC even if the test prevents reopening the directory.
        unsafe {
            let status = SetSecurityInfo(
                HANDLE(self.directory.as_raw_handle()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(self.acl),
                None,
            );
            assert_eq!(status.0, 0, "temporary directory ACL must be restored");
        }
    }
}

fn deny_listing(path: &Path, sid_text: &str) -> RestoreAcl {
    deny_rights(path, sid_text, FILE_LIST_DIRECTORY)
}

fn deny_rights(path: &Path, sid_text: &str, rights: FILE_ACCESS_RIGHTS) -> RestoreAcl {
    let directory = File::options()
        .access_mode((READ_CONTROL | WRITE_DAC).0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    let handle = HANDLE(directory.as_raw_handle());
    let sid_wide: Vec<u16> = sid_text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut acl = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        assert_eq!(
            GetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut acl),
                None,
                Some(&mut descriptor),
            )
            .0,
            0
        );
        let restore = RestoreAcl {
            directory,
            _descriptor: LocalAllocation(descriptor.0),
            acl,
        };
        let mut sid = PSID::default();
        ConvertStringSidToSidW(PCWSTR(sid_wide.as_ptr()), &mut sid).unwrap();
        let _sid = LocalAllocation(sid.0);
        let deny = EXPLICIT_ACCESS_W {
            grfAccessPermissions: rights.0,
            grfAccessMode: DENY_ACCESS,
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_USER,
                ptstrName: PWSTR(sid.0.cast()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut denied_acl = std::ptr::null_mut();
        assert_eq!(
            SetEntriesInAclW(Some(&[deny]), Some(acl), &mut denied_acl).0,
            0
        );
        let _denied_acl = LocalAllocation(denied_acl.cast());
        assert_eq!(
            SetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(denied_acl),
                None,
            )
            .0,
            0
        );

        restore
    }
}

#[test]
fn grant_target_is_verified_without_listing_or_synchronize_rights() {
    use crate::infrastructure::windows::relative_file::test_junction;

    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    let link = temp.path().join("alias");
    std::fs::create_dir(&folder).unwrap();
    test_junction(&link, &folder).unwrap();
    let expected = GrantTarget::identify(&folder).unwrap();
    let restore = deny_rights(
        &folder,
        &current_user_sid().unwrap(),
        FILE_LIST_DIRECTORY | SYNCHRONIZE,
    );
    assert_eq!(verify_access(&folder), Err(AccessError::Failed(5)));
    for path in [&folder, &link] {
        let error = FolderLoadError::access_denied(path.clone());
        assert!(error.grant_target.as_ref() == Some(&expected));
        assert!(GrantTarget::identify(path).unwrap() == expected);
    }
    assert_eq!(verify_access(&folder), Err(AccessError::Failed(5)));
    drop(restore);
    assert_eq!(verify_access(&folder), Ok(()));
}

#[test]
fn grant_stays_disabled_when_directory_attributes_are_inaccessible() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let sid = current_user_sid().unwrap();
    let _parent = deny_listing(temp.path(), &sid);
    let _folder = deny_rights(
        &folder,
        &sid,
        FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
    );
    let error = FolderLoadError::access_denied(folder);
    assert!(error.grant_target.is_none());
}

#[test]
fn successful_acl_write_does_not_hide_an_effective_access_denial() {
    let directory = tempfile::tempdir().unwrap();
    assert_eq!(verify_access(directory.path()), Ok(()));
    let sid_text = current_user_sid().unwrap();
    let restore = deny_listing(directory.path(), &sid_text);
    assert_eq!(verify_access(directory.path()), Err(AccessError::Failed(5)));
    grant_access(directory.path(), &sid_text).unwrap();
    assert_eq!(verify_access(directory.path()), Err(AccessError::Failed(5)));
    drop(restore);
    assert_eq!(verify_access(directory.path()), Ok(()));
}

#[test]
fn a_writable_destination_can_be_pinned_without_directory_listing() -> std::io::Result<()> {
    use crate::infrastructure::windows::relative_file::Directory;
    use std::io::Write;

    let temp = tempfile::tempdir()?;
    let path = temp.path().join("destination");
    std::fs::create_dir(&path)?;
    let restore = deny_listing(&path, &current_user_sid().unwrap());
    assert_eq!(verify_access(&path), Err(AccessError::Failed(5)));
    let root = Directory::open_root(&path)?;
    assert!(std::fs::rename(&path, temp.path().join("moved")).is_err());
    let output = root.create("file.txt".as_ref())?;
    output.file().write_all(b"data")?;
    output.complete();
    drop(root);
    drop(restore);
    assert_eq!(std::fs::read(path.join("file.txt"))?, b"data");
    Ok(())
}

#[test]
fn read_pins_hold_both_listable_and_traverse_only_ancestors() -> std::io::Result<()> {
    use crate::infrastructure::delete_engine::permanent::pin_read_ancestors;
    use std::fs;

    let temp = tempfile::tempdir()?;
    let parent = temp.path().join("parent");
    let nested = parent.join("nested");
    let moved = temp.path().join("moved");
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("file.txt"), b"data")?;
    let restore = deny_listing(&parent, &current_user_sid().unwrap());
    assert_eq!(verify_access(&parent), Err(AccessError::Failed(5)));
    assert_eq!(verify_access(&nested), Ok(()));

    let pins = pin_read_ancestors(&nested)?;
    assert!(fs::rename(&parent, &moved).is_err());
    assert!(fs::rename(&nested, &moved).is_err());
    assert_eq!(fs::read(nested.join("file.txt"))?, b"data");
    drop(pins);
    drop(restore);
    fs::rename(&parent, &moved)?;
    fs::rename(moved.join("nested"), &parent)?;
    assert_eq!(fs::read(parent.join("file.txt"))?, b"data");
    Ok(())
}

#[test]
fn helper_reports_native_errors_for_missing_directories_and_files() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("file.txt");
    std::fs::write(&file, b"sample").unwrap();
    let sid = current_user_sid().unwrap();
    let target = GrantTarget::identify(directory.path()).unwrap();
    assert_eq!(grant_access(&file, &sid), Err(267));
    assert_eq!(
        acl::grant_access_detailed(&file, &sid, &target).map_err(diagnostics::decode),
        Err(("inspect_directory", 267))
    );
    assert_eq!(
        grant_access(&directory.path().join("missing"), &sid),
        Err(2)
    );
    assert_eq!(
        acl::grant_access_detailed(&directory.path().join("missing"), &sid, &target)
            .map_err(diagnostics::decode),
        Err(("open_directory", 2))
    );
}

#[test]
fn resolved_directory_is_shown_and_a_changed_junction_never_receives_a_grant() {
    use crate::infrastructure::windows::relative_file::test_junction;
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first");
    let other = dir.path().join("other");
    let link = dir.path().join("alias");
    for path in [&first, &other] {
        std::fs::create_dir(path).unwrap();
    }
    test_junction(&link, &first).unwrap();
    let confirmed = GrantTarget::identify(&link).unwrap();
    assert_eq!(confirmed, GrantTarget::identify(&first).unwrap());
    assert!(confirmed.display_path().ends_with(r"\first"));
    let sid = current_user_sid().unwrap();
    acl::grant_access_detailed(&link, &sid, &confirmed).unwrap();
    std::fs::rename(&link, dir.path().join("previous")).unwrap();
    test_junction(&link, &other).unwrap();
    assert_eq!(
        privileges::grant_access(&link, &sid, &confirmed).map_err(diagnostics::decode),
        Err(("inspect_directory", 5))
    );
    // The GUI must not even request elevation for a stale confirmation.
    assert_eq!(
        request_access(&link, &confirmed, None),
        Err(AccessError::Failed(5))
    );
}

#[test]
fn same_name_with_a_different_directory_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("folder");
    std::fs::create_dir(&path).unwrap();
    let confirmed = GrantTarget::identify(&path).unwrap();
    std::fs::rename(&path, dir.path().join("previous")).unwrap();
    std::fs::create_dir(&path).unwrap();
    let current = GrantTarget::identify(&path).unwrap();
    assert_eq!(current.resolved, confirmed.resolved);
    assert_ne!(current.identity, confirmed.identity);
    assert_eq!(
        acl::grant_access_detailed(&path, &current_user_sid().unwrap(), &confirmed)
            .map_err(diagnostics::decode),
        Err(("inspect_directory", 5))
    );
}

#[test]
fn hresult_errors_are_reported_as_native_windows_error_codes() {
    let error = windows::core::Error::from(windows::Win32::Foundation::ERROR_ACCESS_DENIED);
    assert_eq!(os_error_code(error), 5);
}

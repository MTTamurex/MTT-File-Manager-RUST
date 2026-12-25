use super::*;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::Storage::FileSystem::FILE_LIST_DIRECTORY;

struct RestoreAcl {
    name: Vec<u16>,
    _descriptor: LocalAllocation,
    acl: *mut ACL,
}

impl Drop for RestoreAcl {
    fn drop(&mut self) {
        // Restore before TempDir cleanup, including when an assertion panics.
        unsafe {
            let _ = SetNamedSecurityInfoW(
                PCWSTR(self.name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(self.acl),
                None,
            );
        }
    }
}

fn deny_listing(path: &Path, sid_text: &str) -> RestoreAcl {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let sid_wide: Vec<u16> = sid_text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut acl = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        assert_eq!(
            GetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut acl),
                None,
                &mut descriptor,
            )
            .0,
            0
        );
        let restore = RestoreAcl {
            name,
            _descriptor: LocalAllocation(descriptor.0),
            acl,
        };
        let mut sid = PSID::default();
        ConvertStringSidToSidW(PCWSTR(sid_wide.as_ptr()), &mut sid).unwrap();
        let _sid = LocalAllocation(sid.0);
        let deny = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_LIST_DIRECTORY.0,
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
            SetNamedSecurityInfoW(
                PCWSTR(restore.name.as_ptr()),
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

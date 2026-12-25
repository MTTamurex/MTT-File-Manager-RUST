//! Use the same protected ACL for first creation and for upgrades.
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, IsWellKnownSid,
    WinBuiltinAdministratorsSid, WinLocalSystemSid, ACL, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};

// Administrators own the directory. Only SYSTEM and Administrators inherit
// full control on child files and directories. No ACEs from the parent.
const STORAGE_SECURITY: PCWSTR = w!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");

#[derive(Default)]
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // Both the SDDL converter and GetSecurityInfo return LocalAlloc buffers.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}

impl Descriptor {
    fn parse(sddl: PCWSTR) -> Result<Self, String> {
        let mut descriptor = Self::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut descriptor.0,
                None,
            )
        }
        .map_err(|e| format!("Build index security descriptor: {e}"))?;
        Ok(descriptor)
    }

    fn owner(&self) -> Result<PSID, String> {
        let mut owner = PSID::default();
        unsafe { GetSecurityDescriptorOwner(self.0, &mut owner, &mut BOOL::default()) }
            .map_err(|e| format!("Read index owner: {e}"))?;
        if owner.0.is_null() {
            return Err("Index directory owner is missing".into());
        }
        Ok(owner)
    }

    fn trusted_owner(&self) -> Result<bool, String> {
        let owner = self.owner()?;
        Ok(unsafe {
            IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
                || IsWellKnownSid(owner, WinLocalSystemSid).as_bool()
        })
    }

    fn dacl(&self) -> Result<*const ACL, String> {
        let mut present = BOOL::default();
        let mut acl = std::ptr::null_mut();
        unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut acl, &mut BOOL::default()) }
            .map_err(|e| format!("Read index DACL: {e}"))?;
        if !present.as_bool() || acl.is_null() {
            return Err("Index security descriptor lacks a DACL".into());
        }
        Ok(acl)
    }
}

fn create(dir: &Path, security: &Descriptor) -> Result<bool, String> {
    let name: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0 .0,
        bInheritHandle: false.into(),
    };
    // The name and descriptor remain alive for the synchronous creation.
    match unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&attributes)) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => Ok(false),
        Err(e) => Err(format!("Create secure index directory: {e}")),
    }
}

fn open_directory(dir: &Path) -> Result<File, String> {
    let file = File::options()
        .access_mode(
            (READ_CONTROL | WRITE_OWNER | WRITE_DAC | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY).0,
        )
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(dir)
        .map_err(|e| format!("Open index directory: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Inspect index directory: {e}"))?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("Index storage must be a directory without redirection".into());
    }
    Ok(file)
}

pub(super) fn prepare(dir: &Path) -> Result<(), String> {
    let security = Descriptor::parse(STORAGE_SECURITY)?;
    let created = create(dir, &security)?;
    let directory = open_directory(dir)?;
    let handle = HANDLE(directory.as_raw_handle());
    let mut current = Descriptor::default();
    unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut current.0),
        )
    }
    .ok()
    .map_err(|e| format!("Inspect index directory owner: {e}"))?;
    if !current.trusted_owner()? {
        // Taking ownership cannot establish the provenance of an existing cache.
        return Err("Unexpected index directory owner; administrator review required".into());
    }
    if !created {
        // Preserve the previous upgrade policy, using the validated object.
        let owner = security.owner()?;
        let dacl = security.dacl()?;
        unsafe {
            SetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                Some(owner),
                None,
                Some(dacl),
                None,
            )
        }
        .ok()
        .map_err(|e| format!("Protect existing index directory: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::{
        GetAce, GetSecurityDescriptorControl, ACCESS_ALLOWED_ACE, SE_DACL_PROTECTED,
    };
    use windows::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

    #[test]
    fn final_descriptor_is_private_protected_and_inheritable() {
        let security = Descriptor::parse(STORAGE_SECURITY).unwrap();
        assert!(security.trusted_owner().unwrap());
        let mut control = 0;
        unsafe { GetSecurityDescriptorControl(security.0, &mut control, &mut 0) }.unwrap();
        assert_ne!(control & SE_DACL_PROTECTED.0, 0);
        let acl = security.dacl().unwrap();
        assert_eq!(unsafe { (*acl).AceCount }, 2);
        for (i, sid) in [WinLocalSystemSid, WinBuiltinAdministratorsSid]
            .into_iter()
            .enumerate()
        {
            let mut ptr = std::ptr::null_mut();
            unsafe { GetAce(acl, i as u32, &mut ptr) }.unwrap();
            let ace = unsafe { &*ptr.cast::<ACCESS_ALLOWED_ACE>() };
            assert_eq!(ace.Header.AceType, 0);
            assert_eq!(ace.Header.AceFlags, 3); // object + container inheritance
            assert_eq!(ace.Mask, FILE_ALL_ACCESS.0);
            let trustee = PSID(std::ptr::addr_of!(ace.SidStart).cast_mut().cast());
            assert!(unsafe { IsWellKnownSid(trustee, sid) }.as_bool());
        }
        assert!(!Descriptor::parse(w!("O:BUD:P(A;;FA;;;BU)"))
            .unwrap()
            .trusted_owner()
            .unwrap());
    }

    #[test]
    fn creation_does_not_replace_existing_contents_or_accept_a_file() {
        let temp = tempfile::tempdir().unwrap();
        // An ordinary test token cannot assign the Administrators owner.
        let test_acl = Descriptor::parse(w!("D:P(A;OICI;FA;;;OW)")).unwrap();
        let dir = temp.path().join("index");
        assert!(create(&dir, &test_acl).unwrap());
        let file = dir.join("record");
        std::fs::write(&file, b"retained").unwrap();
        assert!(!create(&dir, &test_acl).unwrap());
        assert!(open_directory(&file).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"retained");
    }

    #[test]
    #[ignore = "requires elevated rights to assign the Administrators owner"]
    fn fresh_install_and_upgrade_retain_a_valid_index() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("index");
        prepare(&dir).unwrap();
        let file = dir.join("record");
        std::fs::write(&file, b"retained").unwrap();
        prepare(&dir).unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"retained");
    }
}

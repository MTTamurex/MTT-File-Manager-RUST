//! Who owns a per-user bin directory. Folders under `$Recycle.Bin` can be
//! created by any user, so a directory named after someone's SID is not proof
//! that Windows made it for them: items renamed into a directory another user
//! made would be readable by that user. Windows makes these directories owned
//! by the user they belong to, or by LocalSystem or Administrators when it
//! acts for them; any other owner sends the item to Shell.

use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    EqualSid, IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, READ_CONTROL,
};

/// Whether `bin_dir` is owned as Windows owns the bin of `user_sid`.
pub(super) fn bin_belongs_to(bin_dir: &Path, user_sid: &str) -> bool {
    let Some(owner) = Owner::of(bin_dir) else {
        return false;
    };
    owner.is_system_or_administrators() || owner.is(user_sid)
}

/// The owner SID of an open folder; it lives inside the security descriptor.
struct Owner {
    sid: PSID,
    descriptor: PSECURITY_DESCRIPTOR,
}

impl Owner {
    /// Reads the owner from a handle to the folder itself (never a link's
    /// target), so the answer is about the directory that was checked.
    fn of(folder: &Path) -> Option<Self> {
        let handle = std::fs::OpenOptions::new()
            .access_mode(READ_CONTROL.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(folder)
            .ok()?;
        let mut owner = Self {
            sid: PSID::default(),
            descriptor: PSECURITY_DESCRIPTOR::default(),
        };
        // SAFETY: the handle is open for READ_CONTROL; both out pointers are
        // valid, and the descriptor is freed by `Drop`.
        let status = unsafe {
            GetSecurityInfo(
                HANDLE(handle.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner.sid),
                None,
                None,
                None,
                Some(&mut owner.descriptor),
            )
        };
        (status.is_ok() && !owner.sid.0.is_null()).then_some(owner)
    }

    fn is_system_or_administrators(&self) -> bool {
        // SAFETY: `sid` points into the live descriptor.
        [WinLocalSystemSid, WinBuiltinAdministratorsSid]
            .into_iter()
            .any(|kind| unsafe { IsWellKnownSid(self.sid, kind) }.as_bool())
    }

    /// Whether the owner is the account written as `sid_text` ("S-1-5-…").
    fn is(&self, sid_text: &str) -> bool {
        let text: Vec<u16> = sid_text.encode_utf16().chain(Some(0)).collect();
        let mut account = PSID::default();
        // SAFETY: NUL-terminated input; the converted SID is freed below.
        unsafe {
            if ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &mut account).is_err() {
                return false;
            }
            let same = EqualSid(self.sid, account).is_ok();
            let _ = LocalFree(Some(HLOCAL(account.0)));
            same
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: allocated by GetSecurityInfo for this owner.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{bin_belongs_to, Owner};
    use std::path::Path;

    fn current_user() -> String {
        crate::infrastructure::windows::folder_access::process_user_sid().unwrap()
    }

    #[test]
    fn a_folder_this_process_made_belongs_to_its_user() {
        let folder = tempfile::tempdir().unwrap();
        assert!(bin_belongs_to(folder.path(), &current_user()));
    }

    #[test]
    fn a_folder_owned_by_another_account_is_refused() {
        // Windows' own folder belongs to TrustedInstaller.
        assert!(!bin_belongs_to(Path::new(r"C:\Windows"), &current_user()));
        let missing = tempfile::tempdir().unwrap().path().join("missing");
        assert!(!bin_belongs_to(&missing, &current_user()));
    }

    #[test]
    fn sid_text_is_compared_as_a_sid() {
        let folder = tempfile::tempdir().unwrap();
        let owner = Owner::of(folder.path()).unwrap();
        assert!(owner.is(&current_user().to_lowercase()));
        assert!(!owner.is("S-1-5-21-1000-2000-3000-4000"));
        assert!(!owner.is("not a sid"));
    }
}

//! Who owns a file or folder and what each account may do with it, for the
//! Security tab. Changes are made in Windows' own Security page (`sheet`).
mod rights;
pub mod sheet;

pub use rights::{Permission, Rights};

use super::wide;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::core::PWSTR;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    AclSizeInformation, GetAce, GetAclInformation, LookupAccountSidW, ACCESS_ALLOWED_ACE,
    ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SID_NAME_USE,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
    WRITE_DAC,
};

/// `AceType` of the two entry kinds the grid shows.
const ALLOW_ENTRY: u8 = 0;
const DENY_ENTRY: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityInfo {
    pub owner: Option<String>,
    pub access: Access,
    /// This account may change the permissions without administrator rights.
    pub can_change: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// The item has no access list at all, which lets every account do anything.
    Unrestricted,
    /// One line per account, in the order the list first names it.
    Listed(Vec<AccountAccess>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountAccess {
    /// As Explorer writes it: "Name (DOMAIN\Name)", or the bare SID.
    pub account: String,
    pub allowed: Rights,
    pub denied: Rights,
}

/// The security descriptor of an open item, freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by GetSecurityInfo.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}

pub fn read(path: &Path, is_dir: bool) -> Result<SecurityInfo, String> {
    let item = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(|error| error.to_string())?;
    let mut owner = PSID::default();
    let mut list: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open for READ_CONTROL; owner and list point into
    // the descriptor, which `Descriptor` frees after they were read.
    let status = unsafe {
        GetSecurityInfo(
            HANDLE(item.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut list),
            None,
            Some(&mut descriptor),
        )
    };
    let _descriptor = Descriptor(descriptor);
    if status.is_err() {
        return Err(windows::core::Error::from(status.to_hresult()).message());
    }
    // SAFETY: both come from the live descriptor.
    unsafe {
        Ok(SecurityInfo {
            owner: (!owner.0.is_null()).then(|| account_text(owner)),
            access: if list.is_null() {
                Access::Unrestricted
            } else {
                Access::Listed(accounts(list, is_dir))
            },
            can_change: may_change_permissions(path),
        })
    }
}

/// Whether Windows grants this account WRITE_DAC on the item, as Explorer
/// checks before marking Edit with a shield. Only a handle is opened.
fn may_change_permissions(path: &Path) -> bool {
    std::fs::OpenOptions::new()
        .access_mode(WRITE_DAC.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .is_ok()
}

/// Sums the list's entries per account, as Explorer's grid does. Entries that
/// only pass down to children do not apply to the item itself.
/// SAFETY: `list` must be a valid ACL.
unsafe fn accounts(list: *const ACL, is_dir: bool) -> Vec<AccountAccess> {
    let mut size = ACL_SIZE_INFORMATION::default();
    // SAFETY: a valid ACL and an output of the declared size.
    let measured = unsafe {
        GetAclInformation(
            list,
            std::ptr::from_mut(&mut size).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    };
    if measured.is_err() {
        return Vec::new();
    }
    // (account, allowed mask, denied mask), in first-mention order.
    let mut masks: Vec<(String, u32, u32)> = Vec::new();
    for index in 0..size.AceCount {
        let mut entry = std::ptr::null_mut();
        // SAFETY: index is below the entry count.
        if unsafe { GetAce(list, index, &mut entry) }.is_err() || entry.is_null() {
            continue;
        }
        // SAFETY: every entry starts with a header.
        let header = unsafe { &*entry.cast::<ACE_HEADER>() };
        let applies = u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 == 0;
        if !applies || !matches!(header.AceType, ALLOW_ENTRY | DENY_ENTRY) {
            continue;
        }
        // SAFETY: allow and deny entries share this layout; the SID follows
        // the mask inside the entry.
        let (mask, account) = unsafe {
            let body = &*entry.cast::<ACCESS_ALLOWED_ACE>();
            let sid = PSID(std::ptr::from_ref(&body.SidStart).cast_mut().cast());
            (body.Mask, account_text(sid))
        };
        let slot = match masks.iter().position(|(known, ..)| *known == account) {
            Some(slot) => slot,
            None => {
                masks.push((account, 0, 0));
                masks.len() - 1
            }
        };
        if header.AceType == ALLOW_ENTRY {
            masks[slot].1 |= mask;
        } else {
            masks[slot].2 |= mask;
        }
    }
    masks
        .into_iter()
        .map(|(account, allowed, denied)| AccountAccess {
            account,
            allowed: Rights::of(allowed, is_dir),
            denied: Rights::of(denied, is_dir),
        })
        .collect()
}

/// The account's name as Explorer lists it, or the SID itself when no
/// account answers to it (a deleted user, an unreachable domain).
/// SAFETY: `sid` must be a valid SID.
unsafe fn account_text(sid: PSID) -> String {
    let (mut name_length, mut domain_length) = (0u32, 0u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the first call only measures both names.
    let _ = unsafe {
        LookupAccountSidW(
            None,
            sid,
            None,
            &mut name_length,
            None,
            &mut domain_length,
            &mut kind,
        )
    };
    if name_length > 0 {
        let mut name = vec![0u16; name_length as usize];
        let mut domain = vec![0u16; domain_length.max(1) as usize];
        // SAFETY: both buffers have the measured lengths.
        let found = unsafe {
            LookupAccountSidW(
                None,
                sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_length,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_length,
                &mut kind,
            )
        }
        .is_ok();
        if found {
            let (name, domain) = (wide::until_nul(&name), wide::until_nul(&domain));
            if domain.is_empty() {
                return name;
            }
            return format!("{name} ({domain}\\{name})");
        }
    }
    let mut text = PWSTR::null();
    // SAFETY: a valid SID; the text is freed right after copying it.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text).is_err() {
            return String::new();
        }
        let copied = text.to_string().unwrap_or_default();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        copied
    }
}

#[cfg(test)]
mod tests {
    use super::{read, Access};

    #[test]
    fn a_new_folder_lists_its_owner_and_accounts() {
        let folder = tempfile::tempdir().unwrap();
        let info = read(folder.path(), true).unwrap();
        assert!(info.owner.is_some_and(|owner| !owner.is_empty()));
        let Access::Listed(accounts) = info.access else {
            panic!("a temporary folder has an access list");
        };
        assert!(!accounts.is_empty());
        assert!(accounts.iter().all(|entry| !entry.account.is_empty()));
    }

    /// Everyone (S-1-1-0) has no domain; it must still be shown by name.
    #[test]
    fn accounts_without_a_domain_are_named() {
        let Ok(info) = read(std::path::Path::new(r"C:\Users"), true) else {
            return;
        };
        let Access::Listed(accounts) = info.access else {
            return;
        };
        assert!(
            accounts.iter().all(|entry| entry.account != "S-1-1-0"),
            "{accounts:?}"
        );
    }

    #[test]
    fn a_missing_item_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        assert!(read(&folder.path().join("missing"), false).is_err());
    }
}

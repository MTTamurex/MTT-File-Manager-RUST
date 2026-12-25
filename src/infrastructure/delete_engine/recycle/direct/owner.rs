//! The name of a per-user bin does not establish who controls it. Only
//! accept owner and DACL combinations we can prove private to the account,
//! LocalSystem and Administrators. All other cases go through Shell.
use crate::infrastructure::windows::ipc_identity::LocalAllocation;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    EqualSid, GetAce, IsValidAcl, IsValidSid, IsWellKnownSid, WinBuiltinAdministratorsSid,
    WinCreatorOwnerSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
    DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    PSID,
};
use windows::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE};

pub(super) fn private_to(directory: &File, user_sid: &str) -> bool {
    let user: Vec<_> = user_sid.encode_utf16().chain(Some(0)).collect();
    let mut account = PSID::default();
    let mut owner = PSID::default();
    let mut acl = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: both SID allocations and the ACL stay live until the checks
    // finish. The handle also serves as the destination for both bin entries.
    unsafe {
        if ConvertStringSidToSidW(PCWSTR(user.as_ptr()), &mut account).is_err() {
            return false;
        }
        let _account = LocalAllocation(account.0);
        let status = GetSecurityInfo(
            HANDLE(directory.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut acl),
            None,
            Some(&mut descriptor),
        );
        let _descriptor = LocalAllocation(descriptor.0);
        status.is_ok() && trusted(owner, account) && private_acl(acl, account)
    }
}

/// Both SIDs originate from Windows and must remain allocated for the call.
unsafe fn trusted(sid: PSID, account: PSID) -> bool {
    !sid.0.is_null()
        && IsValidSid(sid).as_bool()
        && (EqualSid(sid, account).is_ok()
            || IsWellKnownSid(sid, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(sid, WinBuiltinAdministratorsSid).as_bool())
}

/// Check all grants, including ones that would only expose new `$I` files.
/// We never rely on deny order, group membership or conditional expressions
/// to neutralize an otherwise unsafe allow. The actual directory open also
/// requires list, traverse and create rights with the current token.
unsafe fn private_acl(acl: *const ACL, account: PSID) -> bool {
    if acl.is_null() || !IsValidAcl(acl).as_bool() || (*acl).AceCount == 0 {
        return false;
    }
    for index in 0..(*acl).AceCount {
        let mut ace = std::ptr::null_mut();
        if GetAce(acl, u32::from(index), &mut ace).is_err() || ace.is_null() {
            return false;
        }
        let header = &*ace.cast::<ACE_HEADER>();
        match u32::from(header.AceType) {
            ACCESS_DENIED_ACE_TYPE => continue,
            ACCESS_ALLOWED_ACE_TYPE => {}
            _ => return false,
        }
        if usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>() {
            return false;
        }
        let grant = &*ace.cast::<ACCESS_ALLOWED_ACE>();
        let sid = PSID(std::ptr::addr_of!(grant.SidStart).cast_mut().cast());
        if !trusted(sid, account)
            && !(u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 != 0
                && IsWellKnownSid(sid, WinCreatorOwnerSid).as_bool())
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
pub(super) mod tests;

//! Owner and access list of a file or folder, read only.
mod rights;

pub use rights::Rights;

use super::wide::{self, LocalBox};
use std::path::Path;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetAce, GetSecurityDescriptorControl, LookupAccountSidW, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
    DACL_SECURITY_INFORMATION, INHERITED_ACE, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SID_NAME_USE,
};

const ACCESS_ALLOWED: u8 = 0;
const ACCESS_DENIED: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessEntry {
    pub principal: String,
    pub allow: Rights,
    pub deny: Rights,
    /// Every ACE of this principal came from a parent.
    pub inherited: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityInfo {
    pub owner: Option<String>,
    pub entries: Vec<AccessEntry>,
    /// No DACL: everyone has full access.
    pub null_dacl: bool,
    /// Inheritance from the parent is turned off.
    pub protected: bool,
}

pub fn read(path: &Path, is_dir: bool) -> Result<SecurityInfo, String> {
    let name = wide::path(path);
    let mut owner = PSID::default();
    let mut dacl = std::ptr::null_mut::<ACL>();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: NUL-terminated path; the descriptor owns owner and DACL and is freed by LocalBox.
    unsafe {
        let status = GetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            &mut descriptor,
        );
        let _descriptor = LocalBox(descriptor.0);
        if status.is_err() {
            return Err(windows::core::Error::from(status.to_hresult()).message());
        }
        let mut control = 0u16;
        let mut revision = 0u32;
        let protected = GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)
            .is_ok()
            && control & SE_DACL_PROTECTED.0 != 0;
        Ok(SecurityInfo {
            owner: (!owner.0.is_null()).then(|| account_name(owner)),
            null_dacl: dacl.is_null(),
            entries: if dacl.is_null() {
                Vec::new()
            } else {
                entries(dacl, is_dir)
            },
            protected,
        })
    }
}

struct Accumulated {
    principal: String,
    allow: u32,
    deny: u32,
    inherited: bool,
}

/// SAFETY: `dacl` must point to a valid ACL that outlives the call.
unsafe fn entries(dacl: *const ACL, is_dir: bool) -> Vec<AccessEntry> {
    let count = unsafe { (*dacl).AceCount };
    let mut accumulated: Vec<Accumulated> = Vec::new();
    for index in 0..u32::from(count) {
        let mut ace = std::ptr::null_mut();
        if unsafe { GetAce(dacl, index, &mut ace) }.is_err() || ace.is_null() {
            continue;
        }
        let header = unsafe { &*(ace as *const ACE_HEADER) };
        let flags = u32::from(header.AceFlags);
        if (header.AceType != ACCESS_ALLOWED && header.AceType != ACCESS_DENIED)
            || flags & INHERIT_ONLY_ACE.0 != 0
        {
            continue;
        }
        // Allowed and denied ACEs share this layout.
        let body = unsafe { &*(ace as *const ACCESS_ALLOWED_ACE) };
        let sid = PSID(std::ptr::from_ref(&body.SidStart).cast_mut().cast());
        let principal = unsafe { account_name(sid) };
        let inherited = flags & INHERITED_ACE.0 != 0;
        let slot = match accumulated
            .iter_mut()
            .position(|entry| entry.principal == principal)
        {
            Some(position) => &mut accumulated[position],
            None => {
                accumulated.push(Accumulated {
                    principal,
                    allow: 0,
                    deny: 0,
                    inherited: true,
                });
                accumulated.last_mut().expect("just pushed")
            }
        };
        slot.inherited &= inherited;
        if header.AceType == ACCESS_ALLOWED {
            slot.allow |= body.Mask;
        } else {
            slot.deny |= body.Mask;
        }
    }
    accumulated
        .into_iter()
        .map(|entry| AccessEntry {
            principal: entry.principal,
            allow: rights::from_mask(entry.allow, is_dir),
            deny: rights::from_mask(entry.deny, is_dir),
            inherited: entry.inherited,
        })
        .collect()
}

/// "Name (DOMAIN\Name)", or the SID text when the account is unknown.
/// SAFETY: `sid` must be a valid SID.
unsafe fn account_name(sid: PSID) -> String {
    let mut name = vec![0u16; 256];
    let mut domain = vec![0u16; 256];
    let mut name_length = name.len() as u32;
    let mut domain_length = domain.len() as u32;
    let mut kind = SID_NAME_USE::default();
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
        .is_ok()
    };
    if found {
        let name = wide::until_nul(&name);
        let domain = wide::until_nul(&domain);
        return if domain.is_empty() {
            name
        } else {
            format!("{name} ({domain}\\{name})")
        };
    }
    let mut text = PWSTR::null();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) }.is_ok() {
        let _text = LocalBox(text.0.cast());
        return unsafe { text.to_string() }.unwrap_or_default();
    }
    String::new()
}

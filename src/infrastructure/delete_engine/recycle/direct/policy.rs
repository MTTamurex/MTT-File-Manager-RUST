//! Recycle Bin settings and policies. Anything unexpected — an unreadable
//! value, a size policy, the legacy global switch, a missing per-volume key —
//! returns `None` so the item stays with Shell, which owns those rules.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_VALUE_TYPE,
    RRF_RT_REG_DWORD,
};

const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
const BIN_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket";

/// The user's configured maximum Recycle Bin size for the volume, in bytes,
/// when recycling is enabled and no policy takes the decision away.
pub(super) fn max_capacity_bytes(volume_guid: &str) -> Option<u64> {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if dword(root, POLICIES, "NoRecycleFiles")?.is_some_and(|value| value != 0)
            || dword(root, POLICIES, "RecycleBinSize")?.is_some()
        {
            return None;
        }
    }
    if dword(HKEY_LOCAL_MACHINE, BIN_SETTINGS, "NukeOnDelete")?.is_some_and(|value| value != 0)
        || dword(HKEY_CURRENT_USER, BIN_SETTINGS, "UseGlobalSettings")?
            .is_some_and(|value| value != 0)
    {
        return None;
    }
    let volume = format!(r"{BIN_SETTINGS}\Volume\{volume_guid}");
    if dword(HKEY_CURRENT_USER, &volume, "NukeOnDelete")? != Some(0) {
        return None;
    }
    let megabytes = dword(HKEY_CURRENT_USER, &volume, "MaxCapacity")?.filter(|&mb| mb > 0)?;
    u64::from(megabytes).checked_mul(1024 * 1024)
}

/// `Some(None)` for an absent value, `None` when it cannot be trusted.
fn dword(root: HKEY, key: &str, name: &str) -> Option<Option<u32>> {
    let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut kind = REG_VALUE_TYPE::default();
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            Some(&mut kind),
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Some(None);
    }
    (status.is_ok() && kind == REG_DWORD && size == 4).then_some(Some(value))
}

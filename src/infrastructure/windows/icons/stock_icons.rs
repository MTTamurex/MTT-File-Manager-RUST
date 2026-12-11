use crate::domain::file_entry::IconSize;
use windows::Win32::UI::Shell::{
    SHGetStockIconInfo, SHGSI_ICON, SHGSI_ICONLOCATION, SHGSI_LARGEICON, SHSTOCKICONINFO,
    SIID_SERVERSHARE, SIID_SHIELD,
};
use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

/// Extract the native shared-network-folder icon from Windows' local resources.
pub fn extract_network_location_icon(
    size: IconSize,
) -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    let mut info = SHSTOCKICONINFO {
        cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    // Request only the resource location: this does not allocate an HICON or
    // query a network path. The resource extractor handles icon ownership.
    unsafe { SHGetStockIconInfo(SIID_SERVERSHARE, SHGSI_ICONLOCATION, &mut info)? };
    let path_units = info.szPath;
    let end = path_units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(path_units.len());
    let path = String::from_utf16(&path_units[..end])?;
    if path.is_empty() {
        return Err("Network folder icon resource is unavailable".into());
    }
    let index = info.iIcon;
    super::file_icons::extract_icon_resource(&format!("{path},{index}"), size)
}

/// Windows' shield, marking an action that asks for administrator rights.
/// The large size, so it stays sharp when drawn small on high-DPI screens.
pub fn extract_shield_icon() -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    let mut info = SHSTOCKICONINFO {
        cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is sized for the call; the icon it returns is ours to destroy.
    unsafe {
        SHGetStockIconInfo(SIID_SHIELD, SHGSI_ICON | SHGSI_LARGEICON, &mut info)?;
        let pixels = crate::infrastructure::windows::bitmap_conversion::hicon_to_rgba(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        pixels
    }
}

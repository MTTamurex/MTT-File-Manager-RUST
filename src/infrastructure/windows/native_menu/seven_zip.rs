use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::MAX_PATH;
use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
use windows::Win32::UI::Shell::SHRegGetPathW;

use crate::infrastructure::windows::open_with_icons::extract_handler_icon;

pub(super) fn is_main_menu(verb: Option<&str>, text: &str) -> bool {
    match verb {
        Some(verb) => verb.eq_ignore_ascii_case("SevenZip"),
        None => text.trim().eq_ignore_ascii_case("7-Zip"),
    }
}

/// With menu icons off, 7-Zip leaves the classic menu bitmaps empty. Its
/// Explorer command uses the first icon in the registered Shell extension.
pub(super) fn icon() -> Option<(Vec<u8>, u32, u32)> {
    let mut path = [0u16; MAX_PATH as usize];
    unsafe {
        SHRegGetPathW(
            HKEY_CLASSES_ROOT,
            w!(r"CLSID\{23170F69-40C1-278A-1000-000100020000}\InprocServer32"),
            PCWSTR::null(),
            &mut path,
            0,
        )
    }
    .ok()
    .ok()?;
    let end = path.iter().position(|&unit| unit == 0)?;
    let location = String::from_utf16(&path[..end]).ok()?;
    extract_handler_icon(Some(&(location.trim_matches('"').to_owned(), 0)), None)
}

#[cfg(test)]
mod tests {
    use super::is_main_menu;

    #[test]
    fn matches_the_parent_verb_and_only_uses_the_label_when_the_verb_is_missing() {
        assert!(is_main_menu(Some("SevenZip"), "7-Zip"));
        assert!(is_main_menu(Some("sevenzip"), "Other label"));
        assert!(is_main_menu(None, " 7-Zip "));
        assert!(!is_main_menu(Some("SevenZip.Checksum"), "CRC SHA"));
        assert!(!is_main_menu(Some("other"), "7-Zip"));
        assert!(!is_main_menu(None, "Open with 7-Zip"));
    }
}

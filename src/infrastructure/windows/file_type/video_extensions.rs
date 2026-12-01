//! Every extension Windows registers as video, for filters that run where
//! the per-extension lookup is not available (the search service).

use std::sync::OnceLock;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegEnumKeyExW, RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ,
};

use super::VIDEO_FALLBACK_EXTENSIONS;

fn registry_string(subkey: &[u16], value: &str) -> Option<String> {
    let value: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = [0u16; 128];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..chars]))
}

/// The `PerceivedType` / `Content Type` an extension key declares, which is
/// what the shell's perceived-type lookup reads.
fn registered_as_video(dot_extension: &str) -> bool {
    let subkey: Vec<u16> = dot_extension
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    registry_string(&subkey, "PerceivedType").is_some_and(|kind| kind.eq_ignore_ascii_case("video"))
        || registry_string(&subkey, "Content Type")
            .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("video/"))
}

fn registered_dot_extensions() -> Vec<String> {
    let mut names = Vec::new();
    for index in 0u32.. {
        let mut buffer = [0u16; 256];
        let mut len = buffer.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                HKEY_CLASSES_ROOT,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_SUCCESS && buffer.first() == Some(&u16::from(b'.')) {
            names.push(String::from_utf16_lossy(&buffer[..len as usize]));
        }
    }
    names
}

/// Lowercase extensions without the dot. Read once: enumerating the
/// registered extensions takes tens of milliseconds.
pub fn video_extensions() -> &'static [String] {
    static EXTENSIONS: OnceLock<Vec<String>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let mut extensions: Vec<String> = registered_dot_extensions()
            .into_iter()
            .filter(|extension| registered_as_video(extension))
            .map(|extension| extension[1..].to_ascii_lowercase())
            .chain(VIDEO_FALLBACK_EXTENSIONS.iter().map(|ext| ext.to_string()))
            .collect();
        extensions.sort_unstable();
        extensions.dedup();
        extensions
    })
}

#[cfg(test)]
mod tests {
    use super::video_extensions;

    #[test]
    fn common_video_extensions_are_listed_without_dots() {
        let extensions = video_extensions();
        assert!(extensions.iter().any(|ext| ext == "mp4"));
        assert!(extensions.iter().all(|ext| !ext.starts_with('.')));
    }
}

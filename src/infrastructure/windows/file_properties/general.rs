//! General tab facts for one file or folder.
use super::attributes::{Attributes, VolumeSupport};
use super::wide;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Storage::FileSystem::{
    GetCompressedFileSizeW, GetDiskFreeSpaceW, GetVolumePathNameW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES, INVALID_FILE_SIZE,
};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, SHGetFileInfoW, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_FRIENDLYAPPNAME,
    SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
};

#[derive(Clone, Debug, Default)]
pub struct GeneralInfo {
    pub name: String,
    pub type_name: String,
    /// Friendly name of the default program; files only.
    pub opens_with: Option<String>,
    pub location: String,
    pub is_dir: bool,
    pub is_link: bool,
    /// Bytes; for folders this comes from the folder size calculation instead.
    pub size: u64,
    /// Allocated bytes; files only.
    pub size_on_disk: Option<u64>,
    /// FILETIME ticks (UTC).
    pub created: u64,
    pub modified: u64,
    pub accessed: u64,
    pub attributes: Attributes,
    pub support: VolumeSupport,
    /// Downloaded files carry a `Zone.Identifier` stream ("Unblock").
    pub blocked: bool,
}

pub fn read(path: &Path) -> std::io::Result<GeneralInfo> {
    let metadata = std::fs::symlink_metadata(path)?;
    let is_dir = is_directory(&metadata);
    let attributes = Attributes::from_raw(metadata.file_attributes());
    let size = if is_dir { 0 } else { metadata.len() };
    Ok(GeneralInfo {
        name: display_name(path),
        type_name: type_name(path, is_dir),
        opens_with: (!is_dir).then(|| opens_with(path)).flatten(),
        location: path
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_dir,
        is_link: metadata.file_type().is_symlink() || attributes.reparse_point,
        size,
        size_on_disk: (!is_dir).then(|| size_on_disk(path, size)),
        created: metadata.creation_time(),
        modified: metadata.last_write_time(),
        accessed: metadata.last_access_time(),
        attributes,
        support: VolumeSupport::for_path(path),
        blocked: !is_dir && zone_stream(path).exists(),
    })
}

/// Folders, including folder links and junctions, which `Metadata::is_dir`
/// reports as not being directories.
pub fn is_directory(metadata: &std::fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0
}

pub fn zone_stream(path: &Path) -> PathBuf {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    PathBuf::from(stream)
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Same type text Explorer shows ("Text Document", "File folder"…).
pub fn type_name(path: &Path, is_dir: bool) -> String {
    let name = wide::path(path);
    let mut info = SHFILEINFOW::default();
    let attributes = if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    // SAFETY: valid NUL-terminated input and an output struct of the declared size.
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(attributes.0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if ok == 0 {
        return String::new();
    }
    wide::until_nul(&info.szTypeName)
}

fn opens_with(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_string_lossy();
    let extension = wide::text(&format!(".{extension}"));
    let verb = wide::text("open");
    let mut buffer = vec![0u16; 512];
    let mut length = buffer.len() as u32;
    // SAFETY: input strings are NUL-terminated; `length` describes `buffer`.
    unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            ASSOCSTR_FRIENDLYAPPNAME,
            PCWSTR(extension.as_ptr()),
            PCWSTR(verb.as_ptr()),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
        .ok()
        .ok()?;
    }
    Some(wide::until_nul(&buffer)).filter(|name| !name.is_empty())
}

fn size_on_disk(path: &Path, size: u64) -> u64 {
    let name = wide::path(path);
    let mut high = 0u32;
    // SAFETY: valid NUL-terminated path; `high` receives the upper half.
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(name.as_ptr()), Some(&mut high)) };
    // SAFETY: reads this thread's last error right after the call.
    let failed = low == INVALID_FILE_SIZE
        && unsafe { windows::Win32::Foundation::GetLastError() }
            != windows::Win32::Foundation::NO_ERROR;
    let allocated = if failed {
        size
    } else {
        (u64::from(high) << 32) | u64::from(low)
    };
    match cluster_size(path) {
        Some(cluster) if cluster > 0 => allocated.div_ceil(cluster) * cluster,
        _ => allocated,
    }
}

pub(super) fn volume_root(path: &Path) -> Option<Vec<u16>> {
    let name = wide::path(path);
    let mut root = vec![0u16; 512];
    // SAFETY: NUL-terminated input; the output buffer length is passed by slice.
    unsafe { GetVolumePathNameW(PCWSTR(name.as_ptr()), &mut root).ok()? };
    let length = root.iter().position(|&unit| unit == 0)?;
    root.truncate(length + 1);
    Some(root)
}

fn cluster_size(path: &Path) -> Option<u64> {
    let root = volume_root(path)?;
    let (mut sectors, mut bytes, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: NUL-terminated root and valid out pointers.
    unsafe {
        GetDiskFreeSpaceW(
            PCWSTR(root.as_ptr()),
            Some(&mut sectors),
            Some(&mut bytes),
            Some(&mut free),
            Some(&mut total),
        )
        .ok()?;
    }
    Some(u64::from(sectors) * u64::from(bytes))
}

//! What the General tab shows about one file or folder.
use super::attributes::{Attributes, VolumeSupport};
use super::wide;
use std::ffi::OsString;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileStandardInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO,
};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, SHGetFileInfoW, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_FRIENDLYAPPNAME,
    SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
};

#[derive(Clone, Debug, Default)]
pub struct GeneralInfo {
    pub name: String,
    pub type_name: String,
    /// Display name of the program that opens this type of file by default.
    pub default_program: Option<String>,
    pub location: String,
    pub is_dir: bool,
    pub is_link: bool,
    /// Bytes; for folders this comes from the folder size calculation instead.
    pub size: u64,
    /// What the file takes on its volume as Windows reports it: whole
    /// clusters, fewer when NTFS compresses it. Files only.
    pub allocated: Option<u64>,
    /// FILETIME ticks (UTC).
    pub created: u64,
    pub modified: u64,
    pub accessed: u64,
    pub attributes: Attributes,
    pub support: VolumeSupport,
    /// Carries the mark Windows puts on downloads, which "Unblock" removes.
    pub blocked: bool,
}

pub fn read(path: &Path) -> std::io::Result<GeneralInfo> {
    let metadata = std::fs::symlink_metadata(path)?;
    let is_dir = is_directory(&metadata);
    let attributes = Attributes::from_raw(metadata.file_attributes());
    Ok(GeneralInfo {
        name: display_name(path),
        type_name: type_name(path, is_dir),
        default_program: if is_dir { None } else { default_program(path) },
        location: path
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_dir,
        is_link: metadata.file_type().is_symlink() || attributes.reparse_point,
        size: if is_dir { 0 } else { metadata.len() },
        allocated: if is_dir { None } else { allocated_bytes(path) },
        created: metadata.creation_time(),
        modified: metadata.last_write_time(),
        accessed: metadata.last_access_time(),
        attributes,
        support: VolumeSupport::for_path(path),
        blocked: !is_dir && downloaded_mark(path).exists(),
    })
}

/// Folders, including folder links and junctions, which `Metadata::is_dir`
/// reports as not being directories.
pub fn is_directory(metadata: &std::fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0
}

/// The alternate data stream in which Windows records where a downloaded
/// file came from (the "mark of the Web").
pub fn downloaded_mark(path: &Path) -> PathBuf {
    let mut stream = OsString::from(path.as_os_str());
    stream.push(":Zone.Identifier");
    stream.into()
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

/// Asks the file's type association for its default program's display name:
/// once for the length, then for the text.
fn default_program(path: &Path) -> Option<String> {
    let mut association = OsString::from(".");
    association.push(path.extension()?);
    let association = wide::path(Path::new(&association));
    let query = |buffer: Option<PWSTR>, length: &mut u32| {
        // SAFETY: NUL-terminated association; `length` gives the buffer's
        // size in characters, or receives the size needed when it is `None`.
        unsafe {
            AssocQueryStringW(
                ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCSTR_FRIENDLYAPPNAME,
                PCWSTR(association.as_ptr()),
                PCWSTR::null(),
                buffer,
                length,
            )
        }
    };
    let mut length = 0u32;
    let _ = query(None, &mut length);
    if length <= 1 {
        return None;
    }
    let mut text = vec![0u16; length as usize];
    query(Some(PWSTR(text.as_mut_ptr())), &mut length)
        .ok()
        .ok()?;
    let name = wide::until_nul(&text);
    (!name.is_empty()).then_some(name)
}

/// The allocation size the file system reports for the file's data, read
/// through a handle to the item itself.
fn allocated_bytes(path: &Path) -> Option<u64> {
    let item = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let mut standard = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is open; the output buffer has the declared size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(item.as_raw_handle()),
            FileStandardInfo,
            std::ptr::from_mut(&mut standard).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
        .ok()?;
    }
    u64::try_from(standard.AllocationSize).ok()
}

//! Open an indexed path or a single child with the current thread's token.
//! A final link may be inspected, but no intermediate link may be followed.
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle};

use windows::core::{PCWSTR, PWSTR};
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    NtOpenFile, FILE_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, STATUS_SUCCESS,
    UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    QueryDosDeviceW, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, SYNCHRONIZE,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

/// The volume GUID itself is a symbolic link. Resolve just that name in the
/// global namespace so OBJ_DONT_REPARSE can apply to the entire file path.
/// The caller rechecks the GUID and relative path on the returned handle.
pub(super) fn on_volume(device: &str, relative: &str, access: u32) -> io::Result<File> {
    let guid = device
        .strip_prefix(r"\\?\")
        .ok_or(io::ErrorKind::InvalidInput)?;
    let name: Vec<_> = r"Global\"
        .encode_utf16()
        .chain(guid.encode_utf16())
        .chain([0])
        .collect();
    let mut mappings = [0u16; 512];
    // SAFETY: NUL-terminated, validated GUID and writable output buffer.
    let count = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut mappings)) };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    // Only the first string is the current mapping. Never use an older one.
    let current = mappings[..count as usize]
        .split(|&c| c == 0)
        .next()
        .filter(|path| path.starts_with(&b"\\Device\\".map(u16::from)))
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut path = Vec::with_capacity(current.len() + 1 + relative.len());
    path.extend_from_slice(current);
    path.push(b'\\' as u16);
    path.extend(relative.encode_utf16());
    open(None, &mut path, access)
}

pub(crate) fn open_child(parent: &File, name: &str) -> Option<File> {
    if matches!(name, "" | "." | "..") || name.contains(['\\', '/', ':', '\0']) {
        return None;
    }
    let mut wide = [0u16; 255];
    let mut count = 0;
    for unit in name.encode_utf16() {
        *wide.get_mut(count)? = unit;
        count += 1;
    }
    open(Some(parent), &mut wide[..count], FILE_LIST_DIRECTORY.0).ok()
}

fn open(parent: Option<&File>, name: &mut [u16], access: u32) -> io::Result<File> {
    let bytes = u16::try_from(size_of_val(name)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let component = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(name.as_mut_ptr()),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent
            .map(|file| HANDLE(file.as_raw_handle()))
            .unwrap_or_default(),
        ObjectName: &component,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut options = FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT;
    if parent.is_some() {
        options |= FILE_DIRECTORY_FILE;
    }
    let mut handle = HANDLE::default();
    let mut io = IO_STATUS_BLOCK::default();
    // SAFETY: the parent, counted name and outputs live through this
    // synchronous call. The name length is checked before narrowing.
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            access | (FILE_READ_ATTRIBUTES | SYNCHRONIZE).0,
            &attributes,
            &mut io,
            (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
            options.0,
        )
    };
    if status != STATUS_SUCCESS {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    // SAFETY: a successful NtOpenFile transfers ownership of one file handle.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

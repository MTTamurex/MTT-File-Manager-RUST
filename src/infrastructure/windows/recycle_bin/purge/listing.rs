//! Enumerate a directory handle and verify the file ID when opening each
//! listed name. Neither enumeration nor deletion resolves its path again.
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FileIdBothDirectoryInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ID_BOTH_DIR_INFO,
};

use super::FileRemoval;
use crate::infrastructure::windows::relative_file;

pub(super) struct Entry {
    file: File,
    attributes: u32,
    id: u64,
    file_removal: FileRemoval,
}

pub(super) struct Child {
    name: OsString,
    id: u64,
    directory: bool,
}

impl Entry {
    pub(super) fn open_root(
        bin: &File,
        name: &OsStr,
        file_removal: FileRemoval,
    ) -> io::Result<Option<Self>> {
        relative_file::open_removal_root(bin, name)?
            .map(|file| Self::from_file(file, file_removal))
            .transpose()
    }

    pub(super) fn open(
        parent: &File,
        name: &OsStr,
        list: bool,
        file_removal: FileRemoval,
    ) -> io::Result<Self> {
        let file = relative_file::open_for_removal(parent, name, list)?;
        Self::from_file(file, file_removal)
    }

    fn from_file(file: File, file_removal: FileRemoval) -> io::Result<Self> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file is still open and the structure is correctly sized.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
        let id = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
        Ok(Self {
            file,
            id,
            attributes: info.dwFileAttributes,
            file_removal,
        })
    }

    pub(super) fn child(&self, listed: &Child) -> io::Result<Self> {
        let child = Self::open(
            &self.file,
            &listed.name,
            listed.directory,
            self.file_removal,
        )?;
        if child.id == 0 || child.id != listed.id || child.plain_directory() != listed.directory {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(child)
    }

    pub(super) fn is_directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    pub(super) fn plain_directory(&self) -> bool {
        self.is_directory() && self.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    }

    pub(super) fn remove(self) -> io::Result<()> {
        self.file_removal.remove(&self.file, self.attributes)
    }

    pub(super) fn list(
        &self,
        cancelled: &dyn Fn() -> bool,
    ) -> io::Result<(Vec<Child>, Vec<Child>)> {
        if !self.plain_directory() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        // Enumerate directly on the handle that will remove this directory.
        let mut buffer = vec![0u64; 8192];
        let mut leaves = Vec::new();
        let mut folders = Vec::new();
        loop {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            // SAFETY: the buffer is aligned and sized for a batch of records.
            let result = unsafe {
                GetFileInformationByHandleEx(
                    HANDLE(self.file.as_raw_handle()),
                    FileIdBothDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(buffer.as_slice()) as u32,
                )
            };
            match result {
                Ok(()) => parse(&buffer, &mut leaves, &mut folders)?,
                Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => break,
                Err(error) => return Err(error.into()),
            }
        }
        Ok((leaves, folders))
    }
}

fn parse(buffer: &[u64], leaves: &mut Vec<Child>, folders: &mut Vec<Child>) -> io::Result<()> {
    const NAME: usize = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
    let bytes = size_of_val(buffer);
    let mut offset = 0usize;
    loop {
        if offset + size_of::<FILE_ID_BOTH_DIR_INFO>() > bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: offset starts aligned, and each step is checked for
        // alignment and bounds before accessing the record or UTF-16 name.
        let record = unsafe {
            &*buffer
                .as_ptr()
                .byte_add(offset)
                .cast::<FILE_ID_BOTH_DIR_INFO>()
        };
        let len = record.FileNameLength as usize;
        let step = record.NextEntryOffset as usize;
        if len == 0
            || !len.is_multiple_of(2)
            || offset + NAME + len > bytes
            || (step != 0 && (step < NAME + len || !step.is_multiple_of(8)))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let name = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().byte_add(offset + NAME).cast::<u16>(),
                len / 2,
            )
        };
        if name != [46] && name != [46, 46] {
            let directory = record.FileAttributes
                & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
                == FILE_ATTRIBUTE_DIRECTORY.0;
            let entry = Child {
                name: OsString::from_wide(name),
                id: record.FileId as u64,
                directory,
            };
            if directory {
                folders.push(entry)
            } else {
                leaves.push(entry)
            }
        }
        if step == 0 {
            return Ok(());
        }
        offset += step;
    }
}

//! Check emptiness on the handle that established the directory's identity.
//! Batch probes also require the NTFS IDs of `.` and `..` in these pages.

use std::fs::File;
use std::io;
use std::mem::offset_of;
use std::os::windows::io::AsRawHandle;

use windows::Wdk::Storage::FileSystem::{
    FileIdFullDirectoryInformation, NtQueryDirectoryFile, FILE_ID_FULL_DIR_INFORMATION,
};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, HANDLE, STATUS_NO_MORE_FILES, STATUS_SUCCESS,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

use crate::file_index::FRN_MASK;

const ATTRIBUTES: usize = offset_of!(FILE_ID_FULL_DIR_INFORMATION, FileAttributes);
const LENGTH: usize = offset_of!(FILE_ID_FULL_DIR_INFORMATION, FileNameLength);
const ID: usize = offset_of!(FILE_ID_FULL_DIR_INFORMATION, FileId);
const NAME: usize = offset_of!(FILE_ID_FULL_DIR_INFORMATION, FileName);

#[derive(Default)]
struct Listing {
    directory: Option<u64>,
    parent: Option<u64>,
    names_only: bool,
}

pub(super) fn is_empty(directory: &File) -> io::Result<bool> {
    Listing {
        names_only: true,
        ..Default::default()
    }
    .read(directory)
}

pub(super) fn child(directory: &File, parent_id: u64) -> Option<(u64, bool)> {
    let mut listing = Listing::default();
    let empty = listing.read(directory).ok()?;
    Some((listing.child_frn(parent_id)?, empty))
}

impl Listing {
    fn read(&mut self, directory: &File) -> io::Result<bool> {
        // Room for both dots and a first name of up to 255 UTF-16 code units.
        #[repr(align(8))]
        struct Page([u8; 800]);
        let mut page = Page([0; 800]);
        // At most two pages of dots can precede an entry or end-of-directory.
        for _ in 0..3 {
            let mut io = IO_STATUS_BLOCK::default();
            // SAFETY: synchronous handle, live output buffers, only the
            // reported bytes are parsed.
            let status = unsafe {
                NtQueryDirectoryFile(
                    HANDLE(directory.as_raw_handle()),
                    None,
                    None,
                    None,
                    &mut io,
                    page.0.as_mut_ptr().cast(),
                    page.0.len() as u32,
                    FileIdFullDirectoryInformation,
                    false,
                    None,
                    false,
                )
            };
            match status {
                STATUS_NO_MORE_FILES => return Ok(true),
                STATUS_SUCCESS => {
                    let found = page
                        .0
                        .get(..io.Information)
                        .and_then(|bytes| self.has_entry(bytes))
                        .ok_or(io::ErrorKind::InvalidData)?;
                    if found {
                        return Ok(false);
                    }
                }
                _ => {
                    return Err(io::Error::from_raw_os_error(
                        unsafe { RtlNtStatusToDosError(status) } as i32,
                    ))
                }
            }
        }
        Err(io::ErrorKind::InvalidData.into())
    }

    /// Stop at the first real entry. A page of only dots is inconclusive
    /// until the next call reports end-of-directory.
    fn has_entry(&mut self, mut data: &[u8]) -> Option<bool> {
        loop {
            let next = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
            let len = u32::from_le_bytes(data.get(LENGTH..LENGTH + 4)?.try_into().ok()?) as usize;
            let end = NAME.checked_add(len)?;
            if len == 0
                || !len.is_multiple_of(2)
                || (next != 0 && (!next.is_multiple_of(8) || !(end..data.len()).contains(&next)))
            {
                return None;
            }
            let slot = match data.get(NAME..end)? {
                [b'.', 0] => &mut self.directory,
                [b'.', 0, b'.', 0] => &mut self.parent,
                _ => return Some(true),
            };
            let attributes =
                u32::from_le_bytes(data.get(ATTRIBUTES..ATTRIBUTES + 4)?.try_into().ok()?);
            let file_id = u64::from_le_bytes(data.get(ID..ID + 8)?.try_into().ok()?);
            if attributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
                || (!self.names_only
                    && (attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
                        || file_id & FRN_MASK == 0))
                || slot.is_some()
            {
                return None;
            }
            *slot = Some(file_id);
            if next == 0 {
                return Some(false);
            }
            data = data.get(next..)?;
        }
    }

    fn child_frn(&self, parent_id: u64) -> Option<u64> {
        self.directory
            .filter(|_| self.parent == Some(parent_id))
            .map(|id| id & FRN_MASK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(id: u64, attributes: u32) -> Vec<u8> {
        let mut bytes = vec![0; NAME + 2];
        bytes[ATTRIBUTES..ATTRIBUTES + 4].copy_from_slice(&attributes.to_le_bytes());
        bytes[ID..ID + 8].copy_from_slice(&id.to_le_bytes());
        bytes[LENGTH] = 2;
        bytes[NAME] = b'.';
        bytes
    }

    #[test]
    fn incomplete_directory_records_are_inconclusive() {
        let valid = dot(15, FILE_ATTRIBUTE_DIRECTORY.0);
        for end in 0..valid.len() {
            assert_eq!(Listing::default().has_entry(&valid[..end]), None);
        }
        for next in [1, NAME as u32, valid.len() as u32, u32::MAX] {
            let mut invalid = valid.clone();
            invalid[..4].copy_from_slice(&next.to_le_bytes());
            assert_eq!(Listing::default().has_entry(&invalid), None);
        }
        let mut listing = Listing::default();
        assert_eq!(listing.has_entry(&valid), Some(false));
        assert_eq!(listing.has_entry(&valid), None);
    }

    #[test]
    fn dot_requires_a_plain_directory_with_an_ntfs_record_number() {
        let directory = FILE_ATTRIBUTE_DIRECTORY.0;
        for invalid in [
            dot(0, directory),
            dot(1 << 48, directory),
            dot(11, 0),
            dot(11, directory | FILE_ATTRIBUTE_REPARSE_POINT.0),
        ] {
            assert_eq!(Listing::default().has_entry(&invalid), None);
        }
        let mut listing = Listing::default();
        assert_eq!(
            listing.has_entry(&dot((3 << 48) | 11, directory)),
            Some(false)
        );
        assert_eq!(listing.directory, Some((3 << 48) | 11));
    }

    #[test]
    fn identities_can_span_pages_but_neither_may_be_omitted() {
        let directory = FILE_ATTRIBUTE_DIRECTORY.0;
        let mut parent = dot(10, directory);
        parent[LENGTH] = 4;
        parent.extend([b'.', 0]);
        let mut listing = Listing::default();
        assert_eq!(listing.has_entry(&parent), Some(false));
        assert_eq!(listing.child_frn(10), None);
        assert_eq!(listing.has_entry(&dot(11, directory)), Some(false));
        assert_eq!(listing.child_frn(12), None);
        assert_eq!(listing.child_frn(10), Some(11));
        let mut child_only = Listing::default();
        assert_eq!(child_only.has_entry(&dot(11, directory)), Some(false));
        assert_eq!(child_only.child_frn(10), None);
    }

    #[test]
    fn two_live_parent_references_must_match_including_the_sequence() {
        let directory = FILE_ATTRIBUTE_DIRECTORY.0;
        let mut parent = dot((2 << 48) | 10, directory);
        parent[LENGTH] = 4;
        parent.extend([b'.', 0]);
        let mut listing = Listing::default();
        assert_eq!(
            listing.has_entry(&dot((3 << 48) | 11, directory)),
            Some(false)
        );
        assert_eq!(listing.has_entry(&parent), Some(false));
        assert_eq!(listing.child_frn(10), None);
        assert_eq!(listing.child_frn((2 << 48) | 10), Some(11));
    }
}

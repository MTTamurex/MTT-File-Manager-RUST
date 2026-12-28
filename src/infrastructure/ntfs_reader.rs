use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use windows::core::PCWSTR;
use windows::Wdk::Storage::FileSystem::{FileDirectoryInformation, NtQueryDirectoryFile};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, NTSTATUS, STATUS_NO_MORE_FILES, STATUS_SUCCESS,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

const BUFFER_SIZE: usize = 65536;

/// Wrapper to ensure the I/O buffer has the alignment required by
/// `FileDirectoryInfo` (8 bytes on x86-64).  A plain `Vec<u8>` has
/// alignment=1, which is formally UB when cast to `*const FileDirectoryInfo`.
#[repr(C, align(8))]
struct AlignedBuffer([u8; BUFFER_SIZE]);

#[repr(C)]
struct FileDirectoryInfo {
    next_entry_offset: u32,
    file_index: u32,
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    end_of_file: i64,
    allocation_size: i64,
    file_attributes: u32,
    file_name_length: u32,
}

#[derive(Debug, Clone)]
pub struct DirectoryEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub attributes: u32,
}

pub fn read_directory_fast(dir_path: &Path) -> Option<Vec<DirectoryEntry>> {
    // H-4: RAII wrapper — CloseHandle guaranteed on return AND panic
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    let dir_wide: Vec<u16> = dir_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle = HandleGuard(unsafe {
        CreateFileW(
            PCWSTR(dir_wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .ok()?
    });

    collect_directory(|buffer, restart_scan| {
        let mut io_status = IO_STATUS_BLOCK::default();
        // CreateFileW opened a synchronous handle; the buffer lives through the call.
        let status = unsafe {
            NtQueryDirectoryFile(
                handle.0,
                None,
                None,
                None,
                &mut io_status,
                buffer.0.as_mut_ptr() as *mut _,
                BUFFER_SIZE as u32,
                FileDirectoryInformation,
                false,
                None,
                restart_scan,
            )
        };
        (status, io_status.Information)
    })
}

fn collect_directory(
    mut query: impl FnMut(&mut AlignedBuffer, bool) -> (NTSTATUS, usize),
) -> Option<Vec<DirectoryEntry>> {
    let mut entries = Vec::with_capacity(1000);
    let mut buffer = AlignedBuffer([0u8; BUFFER_SIZE]);
    let mut restart_scan = true;

    loop {
        let (status, used) = query(&mut buffer, restart_scan);
        if status == STATUS_NO_MORE_FILES {
            return Some(entries);
        }
        // Even after useful pages, an error or a truncated record must force
        // a fresh enumeration by the next tier. Zero bytes give no progress.
        if status != STATUS_SUCCESS || used == 0 {
            return None;
        }
        restart_scan = false;

        let mut record = buffer.0.get(..used)?;
        loop {
            let (header, tail) = record.split_at_checked(size_of::<FileDirectoryInfo>())?;
            // SAFETY: the first header is aligned by AlignedBuffer and every
            // subsequent step is checked below. All fields are integers.
            let entry = unsafe { &*header.as_ptr().cast::<FileDirectoryInfo>() };
            let name_len = entry.file_name_length as usize;
            let step = entry.next_entry_offset as usize;
            if name_len == 0 || !name_len.is_multiple_of(2) || name_len > tail.len() {
                return None;
            }
            if step != 0 && (!step.is_multiple_of(8) || step < header.len() + name_len) {
                return None;
            }
            // SAFETY: the aligned header ends on a UTF-16 boundary and the
            // complete, even-length name fits in the returned page.
            let name_slice =
                unsafe { std::slice::from_raw_parts(tail.as_ptr().cast::<u16>(), name_len / 2) };
            let name = OsString::from_wide(name_slice)
                .to_string_lossy()
                .into_owned();

            if name != "." && name != ".." {
                let is_dir = (entry.file_attributes & 0x10) != 0;
                let modified = if entry.last_write_time > 116444736000000000 {
                    ((entry.last_write_time as u64) - 116444736000000000) / 10_000_000
                } else {
                    0
                };
                let created = if entry.creation_time > 116444736000000000 {
                    ((entry.creation_time as u64) - 116444736000000000) / 10_000_000
                } else {
                    0
                };

                entries.push(DirectoryEntry {
                    name,
                    is_dir,
                    size: entry.end_of_file.max(0) as u64, // M-14: guard against negative value from corrupted NTFS metadata
                    modified,
                    created,
                    attributes: entry.file_attributes,
                });
            }

            if step == 0 {
                break;
            }
            record = record.get(step..)?;
        }
    }
}

pub fn is_available() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{STATUS_ACCESS_DENIED, STATUS_BUFFER_OVERFLOW};

    const HEADER: usize = size_of::<FileDirectoryInfo>();
    const LENGTH: usize = std::mem::offset_of!(FileDirectoryInfo, file_name_length);

    fn write_record(record: &mut [u8], name: u8, step: u32) {
        record[..4].copy_from_slice(&step.to_le_bytes());
        record[LENGTH..LENGTH + 4].copy_from_slice(&2u32.to_le_bytes());
        record[HEADER] = name;
    }

    #[test]
    fn only_no_more_files_accepts_the_collected_pages() {
        for end in [
            STATUS_NO_MORE_FILES,
            STATUS_ACCESS_DENIED,
            STATUS_BUFFER_OVERFLOW,
        ] {
            let mut calls = 0;
            let result = collect_directory(|buffer, restart| {
                calls += 1;
                assert_eq!(restart, calls == 1);
                match calls {
                    1 => {
                        write_record(&mut buffer.0, b'a', 72);
                        write_record(&mut buffer.0[72..], b'b', 0);
                        (STATUS_SUCCESS, 72 + HEADER + 2)
                    }
                    2 => {
                        write_record(&mut buffer.0, b'c', 0);
                        (STATUS_SUCCESS, HEADER + 2)
                    }
                    3 => (end, 0),
                    _ => panic!("query repeated after terminal status"),
                }
            });
            assert_eq!(calls, 3);
            if end == STATUS_NO_MORE_FILES {
                let entries = result.unwrap();
                let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
                assert_eq!(names, ["a", "b", "c"]);
            } else {
                assert!(result.is_none());
            }
        }
    }

    #[test]
    fn empty_directory_and_initial_failure_are_distinct() {
        assert!(collect_directory(|_, _| (STATUS_NO_MORE_FILES, 0))
            .unwrap()
            .is_empty());
        assert!(collect_directory(|_, _| (STATUS_ACCESS_DENIED, 0)).is_none());
    }

    #[test]
    fn incomplete_pages_discard_the_prefix() {
        for (used, step, name_len) in [
            (0, 0, 2u32),
            (BUFFER_SIZE + 1, 0, 2),
            (HEADER - 1, 0, 2),
            (HEADER + 1, 0, 2),
            (HEADER + 2, 0, 1),
            (HEADER + 2, 0, 0),
            (144, 64, 2),
            (144, 67, 2),
            (72, 72, 2),
            (72, 80, 2),
        ] {
            let mut calls = 0;
            let result = collect_directory(|buffer, _| {
                calls += 1;
                write_record(&mut buffer.0, b'a', 0);
                match calls {
                    1 => (STATUS_SUCCESS, HEADER + 2),
                    2 => {
                        write_record(&mut buffer.0, b'b', step);
                        buffer.0[LENGTH..LENGTH + 4].copy_from_slice(&name_len.to_le_bytes());
                        (STATUS_SUCCESS, used)
                    }
                    _ => (STATUS_NO_MORE_FILES, 0),
                }
            });
            assert!(
                result.is_none(),
                "used={used} step={step} name_len={name_len}"
            );
        }
    }

    #[test]
    fn reads_file_and_folder_without_dot_entries() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("file.txt"), b"data").unwrap();
        std::fs::create_dir(root.path().join("child")).unwrap();
        let entries = read_directory_fast(root.path()).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.is_dir && e.name == "child"));
        assert!(entries
            .iter()
            .any(|e| !e.is_dir && e.name == "file.txt" && e.size == 4));
    }
}

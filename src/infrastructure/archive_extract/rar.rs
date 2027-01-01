//! UnRAR's test mode delivers decompressed blocks without opening any output
//! paths. Only the common, bounded writer is allowed to create files.
use std::fs::File;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use unrar_sys as rar;

use super::limits::{EntryWriter, DECODER_KIB, RAR_ENTRY_BYTES};
use super::{check_cancel, limit_exceeded, Job, Selection};
use crate::infrastructure::delete_engine::permanent::pin_read_ancestors;
use crate::infrastructure::windows::shell_operations::{
    final_path_from_file, item_identity, item_identity_from_handle,
};

// Added to the v9 native API, but missing from the Rust constants.
const ERAR_LARGE_DICT: i32 = 25;

// dll.hpp packs both structures. The open call uses fields through OpFlags;
// CmtBufW differs on x64 and UnRAR only reads it for a nonzero CmtBufSize.
const _: () = {
    assert!(
        std::mem::offset_of!(rar::OpenArchiveDataEx, op_flags)
            == 5 * size_of::<usize>() + 6 * size_of::<u32>()
    );
    assert!(
        std::mem::offset_of!(rar::HeaderDataEx, file_attr)
            == 2 * 1024 * (1 + size_of::<rar::WCHAR>()) + 10 * size_of::<u32>()
    );
};

fn status(code: i32) -> io::Result<()> {
    match code {
        rar::ERAR_SUCCESS => Ok(()),
        rar::ERAR_NO_MEMORY | ERAR_LARGE_DICT => Err(limit_exceeded()),
        rar::ERAR_EOPEN | rar::ERAR_EREAD | rar::ERAR_ECLOSE => {
            Err(io::Error::other("RAR I/O error"))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

struct Archive {
    handle: *const rar::Handle,
    solid: bool,
}

impl Drop for Archive {
    fn drop(&mut self) {
        // SAFETY: only successful opens construct Archive; this is its sole owner.
        unsafe {
            rar::RARCloseArchive(self.handle);
        }
    }
}

struct Entry {
    name: String,
    directory: bool,
    size: u64,
    packed: u64,
    dictionary_kib: u32,
}

impl Archive {
    fn open(path: &Path, mode: u32) -> io::Result<Self> {
        let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        name.push(0);
        let mut data = rar::OpenArchiveDataEx::new(name.as_ptr(), mode);
        // SAFETY: UnRAR copies the NUL-terminated name during the call.
        let handle = unsafe { rar::RAROpenArchiveEx(&raw mut data) };
        if handle.is_null() {
            status(data.open_result as i32)?;
            return Err(io::ErrorKind::InvalidData.into());
        }
        let archive = Self {
            handle,
            solid: data.flags & rar::ROADF_SOLID != 0,
        };
        status(data.open_result as i32)?;
        // SAFETY: outside process(), no borrowed callback state is installed.
        unsafe {
            rar::RARSetCallback(handle, Some(callback), 0);
        }
        Ok(archive)
    }

    fn next(&mut self) -> io::Result<Option<Entry>> {
        // dll.hpp packs RARHeaderDataEx on byte boundaries. unrar_sys 0.5.8
        // uses repr(C), which inserts padding before CmtBuf on x64. Only the
        // common prefix through FileAttr can be read via the generated fields.
        // Zero the entire buffer, including padding and optional name pointers.
        let mut buffer = std::mem::MaybeUninit::<rar::HeaderDataEx>::uninit();
        // SAFETY: UnRAR v9 receives a live, writable header of at least the
        // packed size. Its extended name buffers remain null.
        let result = unsafe {
            // Zero in place: moving a repr(C) value can leave its padding
            // uninitialized, while the packed C++ layout reads those bytes.
            buffer.as_mut_ptr().write_bytes(0, 1);
            rar::RARReadHeaderEx(self.handle, buffer.as_mut_ptr())
        };
        if result == rar::ERAR_END_ARCHIVE {
            return Ok(None);
        }
        status(result)?;
        // SAFETY: the initialized prefix consists of integer fields. The
        // packed DictSize follows FileAttr, CmtBuf and three comment lengths.
        let header = unsafe { buffer.assume_init_ref() };
        const DICT_OFFSET: usize = std::mem::offset_of!(rar::HeaderDataEx, file_attr)
            + 4 * size_of::<u32>()
            + size_of::<*mut u8>();
        let dictionary_kib = unsafe {
            buffer
                .as_ptr()
                .byte_add(DICT_OFFSET)
                .cast::<u32>()
                .read_unaligned()
        };
        let len = header
            .filename_w
            .iter()
            .position(|c| *c == 0)
            .ok_or(io::ErrorKind::InvalidData)?;
        if len >= header.filename_w.len() - 1 {
            // A truncated name cannot be matched safely.
            return Err(limit_exceeded());
        }
        let name = String::from_utf16(&header.filename_w[..len])
            .map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(Some(Entry {
            name,
            directory: header.flags & rar::RHDF_DIRECTORY != 0,
            size: (u64::from(header.unp_size_high) << 32) | u64::from(header.unp_size),
            packed: (u64::from(header.pack_size_high) << 32) | u64::from(header.pack_size),
            dictionary_kib,
        }))
    }

    fn skip(&mut self) -> io::Result<()> {
        // SAFETY: only used in list mode or when no solid data must be decoded.
        status(unsafe {
            rar::RARProcessFileW(self.handle, rar::RAR_SKIP, ptr::null(), ptr::null())
        })
    }

    fn process(&mut self, writer: &mut dyn Write) -> io::Result<()> {
        let mut state = CallbackState {
            writer,
            error: None,
        };
        // SAFETY: RARProcessFileW calls back synchronously. Clear the pointer
        // before inspecting the state or returning it to the caller.
        let result = unsafe {
            rar::RARSetCallback(self.handle, Some(callback), (&raw mut state) as rar::LPARAM);
            let result = rar::RARProcessFileW(self.handle, rar::RAR_TEST, ptr::null(), ptr::null());
            rar::RARSetCallback(self.handle, Some(callback), 0);
            result
        };
        if let Some(error) = state.error {
            return Err(error);
        }
        status(result)
    }
}

struct CallbackState<'a> {
    writer: &'a mut dyn Write,
    error: Option<io::Error>,
}

extern "C" fn callback(
    message: u32,
    user: rar::LPARAM,
    data: rar::LPARAM,
    len: rar::LPARAM,
) -> i32 {
    match message {
        rar::UCM_CHANGEVOLUMEW | rar::UCM_CHANGEVOLUME if len == rar::RAR_VOL_NOTIFY => 0,
        rar::UCM_PROCESSDATA if user != 0 && len == 0 => 0,
        rar::UCM_PROCESSDATA if user != 0 && data != 0 && len > 0 => {
            // SAFETY: UnRAR passes exactly this many borrowed bytes. The
            // state pointer is installed only during Archive::process.
            let state = unsafe { &mut *(user as *mut CallbackState<'_>) };
            if state.error.is_some() {
                return -1;
            }
            let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, len as usize) };
            // A Rust panic must never unwind across the C++ boundary.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                state.writer.write_all(bytes)
            })) {
                Ok(Ok(())) => return 0,
                Ok(Err(error)) => state.error = Some(error),
                Err(_) => state.error = Some(io::Error::other("RAR writer failed")),
            }
            -1
        }
        // Do not prompt for passwords, missing volumes or larger dictionaries.
        _ => -1,
    }
}

pub(super) fn extract(job: &mut Job<'_>, file: &File, selection: &mut Selection) -> io::Result<()> {
    // UnRAR reopens the source by name for each pass. Use the final path
    // of the file whose zone was read, pin its ancestors and verify the
    // leaf again. The caller denies writes and deletion for both passes.
    let path = final_path_from_file(file)?;
    let _pins = pin_read_ancestors(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    if item_identity(&path)? != item_identity_from_handle(file)? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut matching = 0;
    let mut directories = 0;
    {
        // RAR_SKIP in extract mode may decompress all preceding solid data.
        // List mode counts entries without that extra decompression pass.
        let mut listing = Archive::open(&path, rar::RAR_OM_LIST)?;
        loop {
            check_cancel(job.cancel)?;
            let Some(entry) = listing.next()? else { break };
            job.budget.scan(1)?;
            if entry.directory {
                if selection.is_all() {
                    directories += 1;
                }
            } else if selection.relative(&entry.name)?.is_some() {
                matching += 1;
            }
            listing.skip()?;
        }
    }
    selection.check_matches()?;
    job.set_total(matching)?;
    let mut archive = Archive::open(&path, rar::RAR_OM_EXTRACT)?;
    while matching > 0 || directories > 0 {
        check_cancel(job.cancel)?;
        let entry = archive.next()?.ok_or(io::ErrorKind::UnexpectedEof)?;
        job.budget.scan(1)?;
        if entry.directory {
            if selection.is_all() {
                if let Some(relative) = selection.relative(&entry.name)? {
                    job.directory(&relative)?;
                }
                directories -= 1;
            }
            archive.skip()?;
            continue;
        }
        let relative = selection.relative(&entry.name)?;
        if relative.is_none() && !archive.solid {
            archive.skip()?;
            continue;
        }
        if entry.dictionary_kib as usize > DECODER_KIB || entry.size > RAR_ENTRY_BYTES {
            return Err(limit_exceeded());
        }
        job.budget.charge_work(entry.size.max(entry.packed))?;
        if let Some(relative) = relative {
            job.write(&relative, entry.size, |writer| archive.process(writer))?;
            matching -= 1;
        } else {
            // UnRAR suppresses callbacks for RAR_SKIP. Decode into a bounded
            // sink instead so solid predecessors can also be cancelled.
            let mut sink = EntryWriter {
                inner: io::sink(),
                remaining: entry.size,
                cancel: job.cancel,
            };
            archive.process(&mut sink)?;
            sink.finish()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_native_packed_dictionary_size() -> io::Result<()> {
        // SAFETY: no arguments or callback state; this is a static library.
        assert_eq!(unsafe { rar::RARGetDllVersion() }, 9);
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive.rar");
        std::fs::write(&path, super::super::tests::security::rar_files())?;
        let mut archive = Archive::open(&path, rar::RAR_OM_LIST)?;
        let first = archive.next()?.unwrap();
        assert_eq!(first.size, 3);
        // RAR 4.x with all three window flags clear: 64 KiB.
        assert_eq!(first.dictionary_kib, 64);
        Ok(())
    }

    #[test]
    fn a_callback_error_stops_unrar_without_writing_past_the_limit() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive.rar");
        std::fs::write(&path, super::super::tests::security::rar_files())?;
        for cancelled in [false, true] {
            let mut archive = Archive::open(&path, rar::RAR_OM_EXTRACT)?;
            let entry = archive.next()?.unwrap();
            let mut sink = EntryWriter {
                inner: Vec::new(),
                remaining: entry.size - 1,
                cancel: &std::sync::atomic::AtomicBool::new(cancelled),
            };
            let error = archive.process(&mut sink).unwrap_err();
            assert_eq!(
                error.kind(),
                if cancelled {
                    io::ErrorKind::Other
                } else {
                    io::ErrorKind::FileTooLarge
                }
            );
            assert!(sink.inner.is_empty());
        }
        Ok(())
    }
}

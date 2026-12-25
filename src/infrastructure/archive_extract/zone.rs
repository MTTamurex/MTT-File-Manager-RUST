//! Propagate the security zone only. Never copy URLs, credentials or other
//! fields from the archive's Mark of the Web.
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
use windows::Win32::System::SystemServices::FILE_NAMED_STREAMS;

use crate::infrastructure::windows::relative_file::{open_zone, PendingFile};

#[derive(Debug, thiserror::Error)]
#[error("Could not preserve the archive security zone")]
pub(super) struct MarkError(#[source] io::Error);

pub(super) fn mark_error(error: io::Error) -> io::Error {
    io::Error::other(MarkError(error))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Zone {
    Internet,
    Restricted,
}

pub(super) fn supports_streams(file: &File) -> io::Result<bool> {
    let mut flags = 0;
    // SAFETY: the file remains open and only the flags output is requested.
    unsafe {
        GetVolumeInformationByHandleW(
            HANDLE(file.as_raw_handle()),
            None,
            None,
            None,
            Some(&mut flags),
            None,
        )
    }
    .map_err(|_| io::Error::last_os_error())?;
    Ok(flags & FILE_NAMED_STREAMS != 0)
}

impl Zone {
    pub(super) fn read(file: &File) -> io::Result<Option<Self>> {
        let stream = match open_zone(file) {
            Ok(stream) => stream,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return if supports_streams(file)? {
                    Err(e)
                } else {
                    Ok(None)
                }
            }
        };
        const MAX_BYTES: u64 = 64 * 1024;
        let mut data = Vec::new();
        stream.take(MAX_BYTES + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_BYTES {
            return Err(super::limit_exceeded());
        }
        if let Some(utf16) = data.strip_prefix(&[0xff, 0xfe]) {
            let units: Vec<_> = utf16
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            Ok(Self::parse(&String::from_utf16_lossy(&units)))
        } else {
            Ok(Self::parse(&String::from_utf8_lossy(&data)))
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut transfer = false;
        let mut zone = None;
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with('[') {
                transfer = line.eq_ignore_ascii_case("[ZoneTransfer]");
            } else if transfer {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                if key.trim().eq_ignore_ascii_case("ZoneId") {
                    match value.trim() {
                        "4" => return Some(Self::Restricted),
                        "3" => zone = Some(Self::Internet),
                        _ => {}
                    }
                }
            }
        }
        zone
    }

    pub(super) fn apply(self, pending: &PendingFile) -> io::Result<()> {
        let value = match self {
            Self::Internet => b"[ZoneTransfer]\r\nZoneId=3\r\n",
            Self::Restricted => b"[ZoneTransfer]\r\nZoneId=4\r\n",
        };
        pending.create_zone()?.write_all(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::windows::relative_file::Directory;

    #[test]
    fn a_second_mark_cannot_overwrite_the_first_or_leave_a_partial_file() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = Directory::open_root(temp.path())?;
        if !supports_streams(root.file())? {
            return Ok(());
        }
        let pending = root.create("file.txt".as_ref())?;
        Zone::Restricted.apply(&pending)?;
        let error = Zone::Internet.apply(&pending).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        drop(pending);
        assert_eq!(std::fs::read_dir(temp.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn only_trusted_keys_in_the_zone_section_are_used() {
        for invalid in [
            "ZoneId=3",
            "[Other]\nZoneId=4",
            "[ZoneTransfer]\nZoneId=2",
            "[ZoneTransfer]\nZoneId=30",
        ] {
            assert_eq!(Zone::parse(invalid), None);
        }
        assert_eq!(
            Zone::parse("\u{feff}[zonetransfer]\r\nzoneid = 3"),
            Some(Zone::Internet)
        );
        assert_eq!(
            Zone::parse("[ZoneTransfer]\nZoneId=3\nZoneId=4"),
            Some(Zone::Restricted)
        );
    }
}

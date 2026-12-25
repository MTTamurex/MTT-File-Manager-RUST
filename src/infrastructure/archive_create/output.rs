use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use super::{cancelled_error, is_cancelled, CompressionCancelFlag};
use crate::infrastructure::windows::relative_file::{Directory, PendingFile};

fn create_partial(parent: &Directory) -> io::Result<PendingFile> {
    for _ in 0..8 {
        let id =
            unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
        let name = format!("mtt-{:032x}.part", id.to_u128());
        match parent.create(name.as_ref()) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result,
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub(super) fn publish(
    dest: &Path,
    cancel: &CompressionCancelFlag,
    write: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let name = dest.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let stem = dest.file_stem().ok_or(io::ErrorKind::InvalidInput)?;
    let folder = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = Directory::open_root(folder)?;
    let partial = create_partial(&parent)?;
    write(partial.file())?;
    let mut candidate = OsString::from(name);
    for suffix in 1..=10_000 {
        if is_cancelled(cancel) {
            return Err(cancelled_error());
        }
        if suffix > 1 {
            candidate = OsString::from(stem);
            candidate.push(format!(" ({suffix})"));
            if let Some(extension) = dest.extension() {
                candidate.push(".");
                candidate.push(extension);
            }
        }
        match parent.rename(partial.file(), &candidate) {
            Ok(()) => {
                partial.complete();
                return Ok(dest.with_file_name(candidate));
            }
            Err(error) if parent.rename_collision(&candidate, &error) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::archive_create::{
        create_archive, new_cancel_flag, new_shared_progress, CompressionFormat,
    };
    use std::fs;
    use std::io::Write;

    #[test]
    fn existing_archives_and_the_old_partial_name_are_untouched() -> io::Result<()> {
        for format in [CompressionFormat::Zip, CompressionFormat::SevenZip] {
            let dir = tempfile::tempdir()?;
            let ext = format.extension();
            let source = dir.path().join("file.txt");
            let dest = dir.path().join(format!("file.{ext}"));
            let old_partial = dir.path().join(format!("file.{ext}.part"));
            fs::write(&source, b"data")?;
            fs::write(&dest, b"existing")?;
            fs::hard_link(&source, &old_partial)?;
            let path = create_archive(
                &[source],
                &dest,
                format,
                &new_shared_progress(),
                &new_cancel_flag(),
            )?;
            assert_eq!(path, dir.path().join(format!("file (2).{ext}")));
            assert!(fs::metadata(path)?.len() > 0);
            assert_eq!(fs::read(&dest)?, b"existing");
            assert_eq!(fs::read(&old_partial)?, b"data");
            assert_eq!(fs::read_dir(dir.path())?.count(), 4);
        }
        Ok(())
    }

    #[test]
    fn a_late_collision_never_replaces_the_other_output() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join("test.zip");
        let saved = publish(&dest, &new_cancel_flag(), |mut file| {
            file.write_all(b"new")?;
            fs::write(&dest, b"other")
        })?;
        assert_eq!(saved, dir.path().join("test (2).zip"));
        assert_eq!(fs::read(dest)?, b"other");
        assert_eq!(fs::read(saved)?, b"new");
        Ok(())
    }

    #[test]
    fn a_still_open_winner_gets_a_distinct_sibling_on_smb_and_ntfs() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let parent = Directory::open_root(dir.path())?;
        let first = parent.create("test.zip".as_ref())?;
        first.file().write_all(b"first")?;
        let second = publish(&dir.path().join("test.zip"), &new_cancel_flag(), |mut f| {
            f.write_all(b"second")
        })?;
        first.complete();
        assert_eq!(second, dir.path().join("test (2).zip"));
        assert_eq!(fs::read(dir.path().join("test.zip"))?, b"first");
        assert_eq!(fs::read(second)?, b"second");
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn concurrent_publications_choose_distinct_names() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join("test.7z");
        let barrier = std::sync::Barrier::new(2);
        let write = |data: &[u8]| {
            publish(&dest, &new_cancel_flag(), |mut file| {
                file.write_all(data)?;
                barrier.wait();
                Ok(())
            })
        };
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| write(b"one"));
            let b = write(b"two");
            (a.join().unwrap(), b)
        });
        assert_eq!(fs::read(a?)?, b"one");
        assert_eq!(fs::read(b?)?, b"two");
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn failure_or_late_cancel_discards_only_the_new_file() -> io::Result<()> {
        for cancel in [false, true] {
            let dir = tempfile::tempdir()?;
            let dest = dir.path().join("test.zip");
            let other = dir.path().join("test.zip.part");
            let flag = new_cancel_flag();
            let result = publish(&dest, &flag, |mut file| {
                file.write_all(b"partial")?;
                fs::write(&other, b"other")?;
                if cancel {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    Ok(())
                } else {
                    Err(io::ErrorKind::StorageFull.into())
                }
            });
            let kind = if cancel {
                io::ErrorKind::Interrupted
            } else {
                io::ErrorKind::StorageFull
            };
            assert_eq!(result.unwrap_err().kind(), kind);
            assert_eq!(fs::read(other)?, b"other");
            assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        }
        Ok(())
    }
}

//! Retain only the current directory chain. Adjacent entries in the same
//! folder reuse every handle, including the root chosen by the user.
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path};
use std::sync::atomic::AtomicBool;

use super::check_cancel;
use super::zone::{self, Zone};
use crate::infrastructure::windows::relative_file::{Directory, PendingFile};

pub(super) struct OutputTree {
    root: Directory,
    pending_root: Vec<OsString>,
    branch: Vec<(OsString, Directory)>,
    supports_streams: Option<bool>,
}

impl OutputTree {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            root: Directory::open_root(path)?,
            pending_root: Vec::new(),
            branch: Vec::new(),
            supports_streams: None,
        })
    }

    /// The suggested folder can already exist. Open its parent first so a
    /// junction at the suggested name cannot redirect an extraction. Create
    /// missing components only once there is an entry to write.
    pub(super) fn prepare(mut path: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        if !super::valid_destination(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut pending = Vec::new();
        while let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            check_cancel(cancel)?;
            if pending.len() >= super::limits::MAX_DIRECTORIES {
                return Err(super::limit_exceeded());
            }
            pending.push(name.to_owned());
            match Self::open(parent) {
                Ok(mut tree) => {
                    tree.pending_root = pending;
                    return Ok(tree);
                }
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound && parent.file_name().is_some() =>
                {
                    path = parent;
                }
                Err(error) => return Err(error),
            }
        }
        Self::open(path)
    }

    pub(super) fn descend(
        &mut self,
        relative: &Path,
        cancel: &AtomicBool,
    ) -> io::Result<&Directory> {
        while let Some(name) = self.pending_root.pop() {
            check_cancel(cancel)?;
            self.root = self.root.child(&name)?;
        }
        let mut depth = 0;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            if depth >= super::limits::MAX_DIRECTORIES {
                return Err(super::limit_exceeded());
            }
            if !self
                .branch
                .get(depth)
                .is_some_and(|(stored, _)| stored == name)
            {
                check_cancel(cancel)?;
                self.branch.truncate(depth);
                let parent = self.branch.last().map_or(&self.root, |(_, dir)| dir);
                self.branch.push((name.to_owned(), parent.child(name)?));
            }
            depth += 1;
        }
        self.branch.truncate(depth);
        Ok(self.branch.last().map_or(&self.root, |(_, dir)| dir))
    }

    pub(super) fn create(
        &mut self,
        relative: &Path,
        zone: Option<Zone>,
        cancel: &AtomicBool,
    ) -> io::Result<(PendingFile, OsString)> {
        let zone = if let Some(zone) = zone {
            if self.supports_streams.is_none() {
                self.supports_streams =
                    Some(zone::supports_streams(self.root.file()).map_err(zone::mark_error)?);
            }
            (self.supports_streams == Some(true)).then_some(zone)
        } else {
            None
        };
        let parent = relative.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let folder = self.descend(parent, cancel)?;
        let original = relative.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let mut name = original.to_owned();
        for suffix in 0..10_000 {
            // Each collision can cost a network round trip.
            check_cancel(cancel)?;
            if suffix != 0 {
                name = relative.file_stem().unwrap_or(original).to_owned();
                name.push(format!(" ({suffix})"));
                if let Some(ext) = relative.extension() {
                    name.push(".");
                    name.push(ext);
                }
            }
            let pending = match folder.create(&name) {
                Ok(file) => file,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            if let Some(zone) = zone {
                zone.apply(&pending).map_err(zone::mark_error)?;
            }
            return Ok((pending, name));
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destination_without_stream_support_keeps_the_file_contents() -> io::Result<()> {
        use crate::infrastructure::windows::file_properties::general::downloaded_mark;
        use std::io::Write;

        let temp = tempfile::tempdir()?;
        let mut tree = OutputTree::open(temp.path())?;
        tree.supports_streams = Some(false);
        let (output, name) = tree.create(
            Path::new("file.txt"),
            Some(Zone::Internet),
            &AtomicBool::new(false),
        )?;
        output.file().write_all(b"data")?;
        output.complete();
        let path = temp.path().join(name);
        assert_eq!(std::fs::read(&path)?, b"data");
        assert!(!downloaded_mark(&path).exists());
        Ok(())
    }

    #[test]
    fn cancelled_creation_stops_before_a_new_directory_or_collision_suffix() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let original = temp.path().join("file.txt");
        std::fs::write(&original, b"existing")?;
        let mut tree = OutputTree::open(temp.path())?;
        let cancel = AtomicBool::new(true);
        for path in ["folder/file.txt", "file.txt"] {
            assert!(tree.create(Path::new(path), None, &cancel).is_err());
        }
        assert_eq!(std::fs::read(original)?, b"existing");
        assert_eq!(std::fs::read_dir(temp.path())?.count(), 1);
        Ok(())
    }
}

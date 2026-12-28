//! Pending siblings share their parents. Keep just the name and listed type.
use super::{is_link, Directory, ReportPaths};
use crate::{check_cancel, Progress};
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;
use std::{fs, io};

pub(super) fn checked_type(metadata: &fs::Metadata) -> io::Result<fs::FileType> {
    if is_link(metadata) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Links and reparse points are not supported",
        ));
    }
    Ok(metadata.file_type())
}

pub(super) enum Pending {
    Root(PathBuf, PathBuf),
    Child {
        // The plan already owns the destination and its merge ancestry.
        parents: Rc<(PathBuf, usize)>,
        name: OsString,
        listed: Option<fs::FileType>,
    },
}

impl Pending {
    pub(super) fn paths(
        self,
        directories: &[Directory],
    ) -> (PathBuf, PathBuf, Option<usize>, Option<fs::FileType>) {
        match self {
            Self::Root(source, destination) => (source, destination, None, None),
            Self::Child {
                parents,
                name,
                listed,
            } => (
                parents.0.join(&name),
                directories[parents.1].destination.join(name),
                Some(parents.1),
                listed,
            ),
        }
    }
}

pub(super) fn enqueue_children(
    stack: &mut Vec<Pending>,
    source: PathBuf,
    directory: usize,
    report: &ReportPaths,
    progress: &Progress,
) -> io::Result<()> {
    let parents = Rc::new((source, directory));
    let fail = |error| progress.fail_at(&report.source(&parents.0), error);
    for entry in fs::read_dir(&parents.0).map_err(fail)? {
        check_cancel(progress)?;
        let entry = entry.map_err(fail)?;
        let name = entry.file_name();
        // Windows supplies the type with the listing, without another lookup.
        let listed = if cfg!(windows) {
            Some(
                entry
                    .metadata()
                    .and_then(|metadata| checked_type(&metadata))
                    .map_err(|error| {
                        progress.fail_at(&report.source(&parents.0.join(&name)), error)
                    })?,
            )
        } else {
            None
        };
        stack.push(Pending::Child {
            parents: Rc::clone(&parents),
            name,
            listed,
        });
    }
    Ok(())
}

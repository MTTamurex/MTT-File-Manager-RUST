//! Authorize a requested directory before measuring it or opening children.
use std::collections::HashSet;
use std::fs::File;

use windows::Win32::Storage::FileSystem::FILE_LIST_DIRECTORY;

use super::{
    build, covered_by_scope, walk, ClientScope, ClientToken, IndexedVolume, RestrictedDirs,
    ROOT_FRN,
};
use crate::volume_indices::VolumeIndexHandle;

pub(crate) enum DirectoryUse {
    Single,
    Empty,
    UnresolvedPath,
    BatchParent,
}

pub(crate) enum DirAccess {
    /// Keep the handle that proved list access for relative child opens.
    Visible(File, Option<RestrictedDirs>),
    Denied,
}

pub(crate) fn dir_access(
    client: &ClientToken,
    scope: &ClientScope,
    handle: &VolumeIndexHandle,
    frn: u64,
    path: &str,
    usage: DirectoryUse,
) -> Result<DirAccess, &'static str> {
    // A directory located by its live ID at a new path needs a fresh check
    // there. Its old (now missing) path can be hidden in the cached scope.
    if matches!(usage, DirectoryUse::Single)
        && matches!(scope, ClientScope::Restricted(hidden, _) if hidden.contains(&frn))
    {
        return Ok(DirAccess::Denied);
    }

    // A cached allow can predate an ACL revocation. A failed batch probe
    // may be retried individually by the service, so always require live
    // list access as the client before returning the directory's contents.
    let current;
    let volume = match scope {
        ClientScope::Restricted(_, stamp) => {
            if !stamp.matches(&handle.read()) {
                return Err("Live path validation failed");
            }
            &stamp.volume
        }
        ClientScope::Full => {
            current = IndexedVolume::of(&handle.read());
            &current
        }
    };
    let opened = client
        .run_as(|| {
            if matches!(usage, DirectoryUse::Empty) {
                volume.open_empty(path, frn)
            } else {
                volume.open(path, Some(frn), FILE_LIST_DIRECTORY.0)
            }
        })
        .map_err(|_| "Authorization failed")?;
    let directory = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Ok(DirAccess::Denied);
        }
        Err(_) => return Err("Live path validation failed"),
    };
    let ClientScope::Restricted(restricted, _) = scope else {
        return Ok(DirAccess::Visible(directory, None));
    };
    if matches!(usage, DirectoryUse::Empty) {
        return Ok(DirAccess::Visible(directory, None));
    }
    if matches!(usage, DirectoryUse::BatchParent) && restricted.contains(&frn) {
        return Ok(DirAccess::Denied);
    }
    let local = if matches!(usage, DirectoryUse::UnresolvedPath) && frn != ROOT_FRN {
        exclusions(client, handle, volume, frn, path)
    } else {
        if covered_by_scope(&handle.read(), frn, restricted) {
            return Ok(DirAccess::Visible(directory, Some(restricted.clone())));
        }
        // A user can reach a known path below a denied ancestor on Windows.
        // Check that subtree independently, just as for an incomplete index path.
        build::walk_as(
            client,
            handle,
            volume,
            frn,
            path,
            &mut build::Decisions::new(),
        )?
        .restricted
    };
    if local.contains(&frn) {
        Ok(DirAccess::Denied)
    } else {
        Ok(DirAccess::Visible(
            directory,
            Some(RestrictedDirs::new(local)),
        ))
    }
}

/// Only used when a single lookup found a directory by ID at an unindexed
/// path. A permission check at its former location cannot cover this tree.
fn exclusions(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    volume: &IndexedVolume,
    root_frn: u64,
    root_path: &str,
) -> HashSet<u64> {
    let (dirs, names) = {
        let vol = handle.read();
        // A missing record must be repaired and retried before serving a
        // summary. The parent was already opened with the client's rights.
        if !vol
            .records
            .get(&root_frn)
            .is_some_and(|record| record.is_dir())
        {
            return HashSet::new();
        }
        let dirs = walk::collect_dirs(&vol, root_frn);
        if dirs.len() == 1 {
            return HashSet::new();
        }
        // Copy each component once. Construct full paths only for directories
        // we actually check, outside the index lock.
        let names: Vec<_> = dirs
            .iter()
            .map(|dir| {
                vol.records
                    .get(&dir.frn)
                    .and_then(|record| vol.names.try_get(record.name_ref()))
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        (dirs, names)
    };
    walk::build_restricted(
        &dirs,
        |i| {
            if i == 0 {
                return true; // The caller already opened the root as the client.
            }
            let path = walk::path_from_names(&dirs, root_path, i, |j| &names[j]);
            // A replacement at a former child's name cannot authorize the old subtree.
            volume
                .open(&path, Some(dirs[i].frn), FILE_LIST_DIRECTORY.0)
                .is_ok()
        },
        |work| client.run_as(work).is_ok(),
    )
}

//! Check the volume once per batch. Open only direct children of that same
//! directory handle, with the client's current rights and no link traversal.

use std::fs::File;
use std::sync::OnceLock;

use rayon::prelude::*;

use crate::access_scope::{open_child, ClientToken, DirectoryIdentity};

use super::super::directory_listing;

#[derive(Clone, Copy)]
pub(super) struct Directory {
    pub frn: u64,
    pub serial: u32,
    pub empty: bool,
}

/// Limit concurrent opens across *all* clients. These workers only do live
/// checks; index queries and other service tasks never run impersonated here.
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().ok()?.get().min(8);
        if threads == 1 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("folder-probe-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

pub(super) fn inspect_all(
    client: &ClientToken,
    directory: File,
    parent_frn: u64,
    serial: u32,
    names: &[String],
) -> Result<Vec<Option<Directory>>, &'static str> {
    let mut results = vec![None; names.len()];
    let Some(identity) = client
        .run_as(|| DirectoryIdentity::read(&directory))
        .map_err(|_| "Authorization failed")?
        .filter(|id| id.matches(parent_frn, serial))
    else {
        return Ok(results);
    };
    let check = |(names, slots): (&[String], &mut [Option<Directory>])| {
        client
            .run_as(|| {
                for (name, slot) in names.iter().zip(slots) {
                    *slot = inspect(&directory, name, &identity);
                }
            })
            .map_err(|_| "Authorization failed")
    };
    if let Some(pool) = pool() {
        let chunk = names.len().div_ceil(pool.current_num_threads()).max(1);
        pool.install(|| {
            names
                .par_chunks(chunk)
                .zip(results.par_chunks_mut(chunk))
                .try_for_each(check)
        })?;
    } else {
        check((names, &mut results))?;
    }
    Ok(results)
}

fn inspect(parent: &File, name: &str, identity: &DirectoryIdentity) -> Option<Directory> {
    let child = open_child(parent, name)?;
    let (frn, empty) = directory_listing::child(&child, identity.file_id)?;
    Some(Directory {
        frn,
        serial: identity.serial,
        empty,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    };

    fn open(path: &Path) -> File {
        File::options()
            .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
            .unwrap()
    }

    #[test]
    fn single_handle_distinguishes_empty_from_nonempty_and_rejects_files() {
        let root = tempfile::tempdir().unwrap();
        let name = "pasta 資料";
        let path = root.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let parent = open(root.path());
        let mut identity = DirectoryIdentity::read(&parent).unwrap();
        let before = inspect(&parent, name, &identity).unwrap();
        assert!(DirectoryIdentity::read(&open(&path))
            .unwrap()
            .matches(before.frn, before.serial));
        assert!(before.empty);
        std::fs::write(path.join("x".repeat(255)), []).unwrap();
        let after = inspect(&parent, name, &identity).unwrap();
        assert_eq!(before.frn, after.frn);
        assert!(!after.empty);
        identity.file_id ^= 1 << 48;
        assert!(inspect(&parent, name, &identity).is_none());
        std::fs::write(root.path().join("file.txt"), []).unwrap();
        assert!(open_child(&parent, "file.txt").is_none());
    }

    #[test]
    fn only_one_relative_ntfs_component_can_use_the_parent_handle() {
        let root = tempfile::tempdir().unwrap();
        let parent = open(root.path());
        for name in [
            "",
            ".",
            "..",
            "x\0",
            "a:b",
            r"a\b",
            "a/b",
            r"C:\",
            &"x".repeat(256),
        ] {
            assert!(open_child(&parent, name).is_none());
        }
    }

    #[test]
    fn a_live_junction_cannot_supply_a_child_identity() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("target")).unwrap();
        let created = std::process::Command::new("cmd.exe")
            .current_dir(root.path())
            .args(["/D", "/C", "mklink", "/J", "link", "target"])
            .output()
            .unwrap();
        assert!(created.status.success());
        let parent = open(root.path());
        let identity = DirectoryIdentity::read(&parent).unwrap();
        assert!(inspect(&parent, "target", &identity).is_some());
        assert!(inspect(&parent, "link", &identity).is_none());
    }
}

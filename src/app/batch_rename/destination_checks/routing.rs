use crate::infrastructure::windows::{detect_drive_type, DriveType};
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, Prefix};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CheckLane {
    Local,
    Network,
}

/// Check from the root down. Looking up a child before checking its parent
/// could follow that parent's link into a network share.
pub(super) fn directory_requires_network_lane(directory: &Path) -> bool {
    directory_needs_isolation(directory, |ancestor| {
        ancestor.symlink_metadata().is_ok_and(|metadata| {
            metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        })
    })
}

fn directory_needs_isolation(
    directory: &Path,
    mut plain_directory: impl FnMut(&Path) -> bool,
) -> bool {
    let ancestors: Vec<_> = directory
        .ancestors()
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    ancestors
        .into_iter()
        .rev()
        .any(|path| !plain_directory(path))
}

impl CheckLane {
    pub(super) fn for_path(path: &Path) -> Self {
        Self::classify(path, drive_lane)
    }

    pub(super) fn for_preview(path: &Path, drives: &mut HashMap<u8, Self>) -> Self {
        Self::classify(path, |letter| {
            *drives.entry(letter).or_insert_with(|| drive_lane(letter))
        })
    }

    fn classify(path: &Path, drive: impl FnOnce(u8) -> Self) -> Self {
        match path.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    drive(letter.to_ascii_uppercase())
                }
                _ => Self::Network,
            },
            _ => Self::Local,
        }
    }
}

fn drive_lane(letter: u8) -> CheckLane {
    // Query only the drive root, never the file or share.
    let root = format!("{}:\\", char::from(letter));
    match detect_drive_type(&root) {
        DriveType::Remote | DriveType::Unknown => CheckLane::Network,
        _ => CheckLane::Local,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        DestinationChecks, Outcome, PendingCheck, Probe, TargetCheck, REFRESH_INTERVAL,
    };
    use super::*;
    use std::{path::PathBuf, sync::Arc, time::Instant};

    #[test]
    fn unc_and_mapped_drives_use_the_network_pool() {
        let classify = |path| {
            CheckLane::classify(Path::new(path), |letter| {
                if letter == b'Z' {
                    CheckLane::Network
                } else {
                    CheckLane::Local
                }
            })
        };
        assert_eq!(classify(r"\\server\share\file.txt"), CheckLane::Network);
        assert_eq!(
            classify(r"\\?\UNC\server\share\file.txt"),
            CheckLane::Network
        );
        assert_eq!(classify(r"Z:\file.txt"), CheckLane::Network);
        assert_eq!(classify(r"\\?\Z:\file.txt"), CheckLane::Network);
        assert_eq!(classify(r"C:\file.txt"), CheckLane::Local);
        assert_eq!(classify(r"\\?\C:\file.txt"), CheckLane::Local);
    }

    #[test]
    fn routing_stops_before_traversing_a_reparse_directory() {
        let root = Path::new(r"C:\");
        let link = root.join("link");
        let child = link.join("child");
        let mut inspected = Vec::new();
        assert!(directory_needs_isolation(&child, |path| {
            inspected.push(path.to_owned());
            path == root
        }));
        assert_eq!(inspected, [root.to_owned(), link]);
    }

    #[test]
    fn pending_route_recheck_keeps_only_completed_results_for_its_directory() {
        let mut checks = DestinationChecks::default();
        checks.drive_lanes.insert(b'C', CheckLane::Local);
        let directory = PathBuf::from(r"C:\folder");
        let route = Probe::DirectoryRoute(directory.clone());
        let path = directory.join("file.txt");
        let source = Probe::Source(path.clone());
        let destination = Probe::Destination(path, directory.join("new.txt"));
        let other = Probe::Source(PathBuf::from(r"C:\another\file.txt"));
        let uncached = Probe::Source(directory.join("another.txt"));
        let checked_at = Instant::now();
        checks.targets.insert(
            route.clone(),
            TargetCheck {
                lane: Some(CheckLane::Local),
                last_result: Some((Outcome::Value(false), checked_at - REFRESH_INTERVAL)),
                pending: Some(Arc::new(PendingCheck::default())),
                ..TargetCheck::default()
            },
        );
        let queued = Arc::new(PendingCheck::default());
        let obsolete_work = Arc::downgrade(&queued);
        for probe in [&source, &destination, &other] {
            checks.targets.insert(
                probe.clone(),
                TargetCheck {
                    lane: Some(CheckLane::Local),
                    last_result: Some((Outcome::Value(false), checked_at)),
                    pending: (probe == &destination).then(|| Arc::clone(&queued)),
                    ..TargetCheck::default()
                },
            );
        }
        drop(queued);

        assert_eq!(checks.lookup(uncached.clone(), true), Outcome::Pending);
        assert!(!checks.targets.contains_key(&uncached));
        assert!(checks.finish_frame().waiting_for_new_target);
        assert!(obsolete_work.upgrade().is_none());
        assert!(!checks.targets.contains_key(&other));

        for probe in [&source, &destination] {
            assert_eq!(checks.lookup(probe.clone(), true), Outcome::Value(false));
            assert!(checks.targets[probe].pending.is_none());
        }
        assert!(
            !checks.finish_frame().waiting_for_new_target,
            "a cached result stays usable while its route refreshes"
        );

        let finished_route = checks.targets.get_mut(&route).unwrap();
        finished_route.pending = None;
        finished_route.last_result = Some((Outcome::Value(false), checked_at));
        for probe in [source, destination] {
            assert_eq!(checks.lookup(probe.clone(), true), Outcome::Value(false));
            assert!(checks.targets[&probe].pending.is_none());
        }
    }
}

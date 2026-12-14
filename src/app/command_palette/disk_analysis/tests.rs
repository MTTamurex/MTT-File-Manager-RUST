use super::*;
use crate::infrastructure::windows::DriveType;

fn info(drive_type: DriveType, file_system: &str) -> DriveInfo {
    DriveInfo {
        file_system: file_system.to_owned(),
        drive_type,
        total_space: 0,
        free_space: 0,
        model: None,
        serial_number: None,
        firmware_revision: None,
        bus_type: None,
        health: None,
    }
}

#[test]
fn current_path_selects_its_own_drive_root_without_using_selection() {
    for (path, expected) in [
        (r"C:\", 'C'),
        (r"d:\Folder\Nested", 'D'),
        ("d:/Folder/Nested", 'D'),
        (r"\\?\D:\Folder\Nested", 'D'),
    ] {
        let target = drive_for_target(Path::new(path), &[PathBuf::from(r"Z:\")], |root| {
            assert_eq!(root, format!("{expected}:\\"));
            Some(info(DriveType::Fixed, "NTFS"))
        });
        assert_eq!(target, Some(expected));
    }
}

fn drive_for_target(
    current: &Path,
    selected_paths: &[PathBuf],
    cached_info: impl FnOnce(&str) -> Option<DriveInfo>,
) -> Option<char> {
    let selection = selected_paths.iter().cloned().collect();
    let root = target_drive_root(current, &selection)?;
    analyzer_drive(&root, cached_info)
}

#[test]
fn this_pc_uses_the_single_selected_drive_and_checks_its_metadata() {
    let current = Path::new(COMPUTER_VIEW_ID);
    let selected = [PathBuf::from("d:/")];
    assert_eq!(
        drive_for_target(current, &selected, |root| {
            assert_eq!(root, r"D:\");
            Some(info(DriveType::Fixed, "NTFS"))
        }),
        Some('D')
    );
    assert_eq!(
        drive_for_target(current, &selected, |_| Some(info(
            DriveType::Remote,
            "NTFS"
        ))),
        None
    );
    assert_eq!(drive_for_target(current, &selected, |_| None), None);
}

#[test]
fn this_pc_requires_exactly_one_drive_root() {
    for selected in [
        vec![],
        vec![PathBuf::from(r"D:\"), PathBuf::from(r"E:\")],
        vec![PathBuf::from(r"D:\Folder")],
        vec![PathBuf::from(r"\\server\share")],
    ] {
        assert_eq!(
            drive_for_target(Path::new(COMPUTER_VIEW_ID), &selected, |_| {
                panic!("must not query metadata without a single drive root")
            }),
            None,
            "{selected:?}"
        );
    }
}

#[test]
fn network_virtual_relative_and_device_paths_never_query_volume_metadata() {
    for path in [
        r"\\server\share\Folder",
        r"\\?\UNC\server\share\Folder",
        r"\\server",
        "::computer::",
        "::recycle_bin::",
        "::tag::1",
        "shell:NetworkPlacesFolder",
        "",
        "Folder",
        r"C:Folder",
        "C:",
        r"\\.\C:\Folder",
    ] {
        assert_eq!(
            drive_for_target(Path::new(path), &[], |_| panic!(
                "must not query metadata for an unsupported location"
            )),
            None,
            "{path}"
        );
    }
}

#[test]
fn mapped_remote_unknown_and_optical_drives_remain_blocked_even_with_ntfs_metadata() {
    for drive_type in [DriveType::Remote, DriveType::Unknown, DriveType::Cdrom] {
        assert_eq!(
            drive_for_target(Path::new(r"Z:\Folder"), &[], |_| Some(info(
                drive_type, "NTFS"
            ))),
            None
        );
    }
}

#[test]
fn local_drives_require_ntfs_and_known_volume_information() {
    for drive_type in [DriveType::Fixed, DriveType::Removable, DriveType::RamDisk] {
        for file_system in ["NTFS", "ntfs"] {
            assert_eq!(
                drive_for_target(Path::new(r"C:\Folder"), &[], |_| Some(info(
                    drive_type,
                    file_system
                ))),
                Some('C')
            );
        }
        for file_system in ["exFAT", "FAT32", "ReFS", ""] {
            assert_eq!(
                drive_for_target(Path::new(r"C:\Folder"), &[], |_| Some(info(
                    drive_type,
                    file_system
                ))),
                None
            );
        }
    }
    assert_eq!(
        drive_for_target(Path::new(r"C:\Folder"), &[], |_| None),
        None
    );
}

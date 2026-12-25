use super::commit::{entry_suffix, Commit};
use super::index_record::{decode, encode, original_path, FileTime, IndexEntry, VERSION};
use super::volume::{Volume, VolumeContext};
use super::*;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn record_layout_matches_the_version_two_format() {
    let path = units(r"C:\folder\file.txt");
    let bytes = encode(&path, 0x0102_0304, FileTime(0x0A0B_0C0D));
    assert_eq!(bytes.len(), 28 + (path.len() + 1) * 2);
    assert_eq!(&bytes[0..8], &2u64.to_le_bytes());
    assert_eq!(&bytes[8..16], &0x0102_0304u64.to_le_bytes());
    assert_eq!(&bytes[16..24], &0x0A0B_0C0Du64.to_le_bytes());
    // The stored length counts the terminator.
    assert_eq!(&bytes[24..28], &((path.len() + 1) as u32).to_le_bytes());
    assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
    assert_eq!(
        decode(&bytes),
        Some(IndexEntry {
            format: VERSION,
            item_bytes: 0x0102_0304,
            recycled_at: FileTime(0x0A0B_0C0D),
            restore_to: path,
        })
    );
}

#[test]
fn malformed_records_are_rejected() {
    let bytes = encode(&units(r"C:\file.txt"), 1, FileTime(2));
    assert_eq!(decode(&bytes[..27]), None);
    assert_eq!(decode(&bytes[..bytes.len() - 2]), None);
    let mut trailing = bytes.clone();
    trailing.extend_from_slice(&[0, 0]);
    assert_eq!(decode(&trailing), None);
    let mut unterminated = bytes.clone();
    let end = unterminated.len();
    unterminated[end - 2] = b'x';
    assert_eq!(decode(&unterminated), None);
    let mut embedded = bytes;
    embedded[28] = 0;
    embedded[29] = 0;
    assert_eq!(decode(&embedded), None);
}

#[test]
fn only_plain_drive_paths_become_restore_destinations() {
    for refused in [
        r"relative\file.txt",
        r"\\server\share\file.txt",
        r"\\?\UNC\server\share\file.txt",
        r"\\.\C:\file.txt",
        r"C:file.txt",
        r"C:\",
        r"C:\folder\file.txt:stream",
        r"C:\folder\..\file.txt",
        r"C:\folder\.\file.txt",
        r"C:\folder\\file.txt",
        r"C:\folder\",
        "C:\\folder\\fi\0le.txt",
        r"1:\file.txt",
    ] {
        assert_eq!(original_path(Path::new(refused)), None, "{refused}");
    }
    assert_eq!(
        original_path(Path::new(r"\\?\C:\folder\file.txt")),
        Some(units(r"C:\folder\file.txt"))
    );
    assert_eq!(
        original_path(Path::new("d:/folder/file.txt")),
        Some(units(r"d:\folder\file.txt"))
    );
    // `MAX_PATH` with the terminator, counted without the verbatim prefix.
    let longest = format!(r"\\?\C:\{}", "a".repeat(256));
    assert_eq!(
        original_path(Path::new(&longest)).map(|path| path.len()),
        Some(259)
    );
    assert_eq!(original_path(Path::new(&format!("{longest}a"))), None);
}

#[test]
fn names_follow_the_shell_alphabet() {
    let first = entry_suffix();
    assert_eq!(first.len(), 6);
    assert!(first
        .bytes()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()));
    assert!((0..8).any(|_| entry_suffix() != first));
}

#[test]
fn capacity_is_reserved_and_released_without_purging() {
    let (_temp, bin, _source) = fake_bin();
    let mut volume = Volume::new();
    let load = || Some(VolumeContext::with_capacity(&bin, 100, 60));
    assert!(volume.reserve(40, load).is_some());
    assert!(volume.reserve(1, load).is_none());
    volume.finish(40, false);
    assert!(volume.reserve(30, load).is_some());
    volume.finish(30, true);
    assert!(volume.reserve(11, load).is_none());
    assert!(volume.reserve(u64::MAX, load).is_none());
}

#[test]
fn reservations_in_flight_survive_a_reload() {
    let (_temp, bin, _source) = fake_bin();
    let mut volume = Volume::new();
    let load = || Some(VolumeContext::with_capacity(&bin, 100, 0));
    assert!(volume.reserve(70, load).is_some());
    volume.invalidate();
    // Fresh occupancy does not include the item still being moved.
    assert!(volume.reserve(31, load).is_none());
    assert!(volume.reserve(30, load).is_some());
    volume.invalidate();
    assert!(volume.reserve(1, || None).is_none());
    // Finishing after a reload to an ineligible volume still releases.
    volume.finish(70, false);
    volume.finish(30, false);
    volume.invalidate();
    assert!(volume.reserve(100, load).is_some());
}

fn fake_bin() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let source = temp.path().join("file.txt");
    std::fs::write(&source, b"synthetic").unwrap();
    (temp, bin, source)
}

fn commit(source: &Path, bin: &Path, record: &[u8], cancelled: &dyn Fn() -> bool) -> Commit {
    let Ok((item, _)) = commit::open_source(source) else {
        return Commit::Failed;
    };
    let folder = crate::infrastructure::windows::relative_file::Directory::open_root(bin).unwrap();
    commit::commit(source, &item, &folder, record, cancelled)
}

fn entries(bin: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(bin)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn commit_writes_the_record_and_moves_the_item() {
    let (_temp, bin, source) = fake_bin();
    let record = encode(&units(r"C:\folder\file.txt"), 9, FileTime(1));
    let result = commit(&source, &bin, &record, &|| false);
    assert!(matches!(result, Commit::Recycled));
    assert!(!source.exists());
    let names = entries(&bin);
    assert_eq!(names.len(), 2);
    let (index, content) = (&names[0], &names[1]);
    assert!(index.starts_with("$I") && index.ends_with(".txt"));
    assert_eq!(content, &index.replacen("$I", "$R", 1));
    assert_eq!(std::fs::read(bin.join(index)).unwrap(), record);
    assert_eq!(std::fs::read(bin.join(content)).unwrap(), b"synthetic");
}

#[test]
fn cancelled_or_failed_commits_leave_no_record_and_keep_the_item() {
    let (_temp, bin, source) = fake_bin();
    let record = encode(&units(r"C:\file.txt"), 9, FileTime(1));
    assert!(matches!(
        commit(&source, &bin, &record, &|| true),
        Commit::Cancelled
    ));
    assert!(source.exists());
    assert!(entries(&bin).is_empty());

    let missing = source.with_file_name("missing.txt");
    assert!(matches!(
        commit(&missing, &bin, &record, &|| false),
        Commit::Failed
    ));
    assert!(entries(&bin).is_empty());
}

#[test]
fn cancellation_before_any_work_changes_nothing() {
    let (_temp, _bin, source) = fake_bin();
    let recycler = DirectRecycler::new();
    assert_eq!(recycler.try_recycle(&source, &|| true), Direct::Cancelled);
    assert!(source.exists());
}

#[test]
fn unsupported_locations_are_left_to_shell() {
    let recycler = DirectRecycler::new();
    for path in [r"relative\file.txt", r"\\server\share\file.txt"] {
        assert_eq!(
            recycler.try_recycle(Path::new(path), &|| false),
            Direct::UseShell
        );
    }
}

#[test]
fn files_share_their_folders_volume_answer_and_folders_are_checked_each() {
    let recycler = DirectRecycler::new();
    let folder = tempfile::tempdir().unwrap();
    let root = volume::drive_root(folder.path()).unwrap();
    let files: Vec<PathBuf> = (0..3)
        .map(|index| {
            let path = folder.path().join(format!("file-{index}.txt"));
            std::fs::write(&path, b"x").unwrap();
            verbatim(&path)
        })
        .collect();
    let expected = volume::is_on_volume(&files[0], &root);
    for file in &files {
        assert_eq!(recycler.on_volume(file, &root, false), expected);
    }
    assert_eq!(lock(&recycler.file_volumes).len(), 1);
    // A folder is never answered from the cache: it may host a volume.
    let nested = folder.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let nested = verbatim(&nested);
    assert_eq!(
        recycler.on_volume(&nested, &root, true),
        volume::is_on_volume(&nested, &root)
    );
    assert_eq!(lock(&recycler.file_volumes).len(), 1);
}

/// Removes the synthetic entries recycled from `root`, through Shell's view.
fn purge_recycled_from(root: &Path) {
    use crate::infrastructure::windows::recycle_bin;
    for item in recycle_bin::enumerate_recycle_bin().unwrap() {
        if !item.original_path.starts_with(root) {
            continue;
        }
        let data = &item.physical_path;
        let name = data.file_name().unwrap().to_string_lossy().into_owned();
        let index = data.with_file_name(name.replacen("$R", "$I", 1));
        let _ = std::fs::remove_dir_all(data);
        let _ = std::fs::remove_file(data);
        let _ = std::fs::remove_file(index);
    }
}

#[test]
#[ignore = "writes synthetic entries into the real Recycle Bin; run with --ignored"]
fn shell_lists_directly_recycled_items_with_their_original_path_and_size() {
    use crate::infrastructure::windows::recycle_bin;
    let _com = recycle_bin::ComApartmentGuard::init_sta_best_effort();
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("direct-file.txt");
    std::fs::write(&file, vec![7u8; 4096]).unwrap();
    let recycler = DirectRecycler::new();
    assert_eq!(recycler.try_recycle(&file, &|| false), Direct::Recycled);
    assert!(!file.exists());
    drop(recycler);

    let listed: Vec<_> = recycle_bin::enumerate_recycle_bin()
        .unwrap()
        .into_iter()
        .filter(|item| item.original_path.starts_with(temp.path()))
        .collect();
    purge_recycled_from(temp.path());
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(item.original_path, file);
    assert_eq!(item.size, 4096);
    assert!(item.date_deleted_unix > 0);
    assert!(item
        .physical_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("$R"));
}

#[test]
#[ignore = "writes synthetic entries into the real Recycle Bin; run with --ignored"]
fn directly_recycled_files_and_folders_are_restored() {
    use crate::infrastructure::windows::recycle_bin;
    let _com = recycle_bin::ComApartmentGuard::init_sta_best_effort();
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("restore-file.txt");
    let folder = temp.path().join("restore-folder");
    let nested = folder.join("nested").join("inner.bin");
    std::fs::write(&file, b"synthetic file").unwrap();
    std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
    std::fs::write(&nested, vec![5u8; 2048]).unwrap();
    let recycler = DirectRecycler::new();
    for path in [&file, &folder] {
        assert_eq!(recycler.try_recycle(path, &|| false), Direct::Recycled);
    }
    drop(recycler);

    let listed: Vec<_> = recycle_bin::enumerate_recycle_bin()
        .unwrap()
        .into_iter()
        .filter(|item| item.original_path.starts_with(temp.path()))
        .collect();
    let restored: Vec<_> = listed
        .iter()
        .map(|item| {
            recycle_bin::restore_from_recycle_bin(&item.physical_path, &item.original_path, None)
        })
        .collect();
    let still_listed = recycle_bin::enumerate_recycle_bin()
        .unwrap()
        .into_iter()
        .filter(|item| item.original_path.starts_with(temp.path()))
        .count();
    purge_recycled_from(temp.path());

    assert_eq!(listed.len(), 2);
    assert!(restored.iter().all(Result::is_ok), "{restored:?}");
    assert_eq!(still_listed, 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"synthetic file");
    assert_eq!(std::fs::read(&nested).unwrap(), vec![5u8; 2048]);
}

#[test]
#[ignore = "recycles synthetic files through Shell and directly; run with --ignored"]
fn direct_record_matches_the_record_shell_writes() {
    use crate::infrastructure::windows::recycle_bin;
    use crate::infrastructure::windows::shell_operations::recycle_single_item;
    let _com = recycle_bin::ComApartmentGuard::init_sta_best_effort();
    let temp = tempfile::tempdir().unwrap();
    let by_shell = temp.path().join("shell.txt");
    let direct = temp.path().join("direct.txt");
    let folder_by_shell = temp.path().join("shell-folder");
    let folder_direct = temp.path().join("direct-folder");
    for path in [&by_shell, &direct] {
        std::fs::write(path, vec![1u8; 1000]).unwrap();
    }
    for folder in [&folder_by_shell, &folder_direct] {
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::write(folder.join("a.bin"), vec![2u8; 3000]).unwrap();
        std::fs::write(folder.join("nested").join("b.bin"), vec![3u8; 5000]).unwrap();
    }
    recycle_single_item(&by_shell, Default::default()).unwrap();
    recycle_single_item(&folder_by_shell, Default::default()).unwrap();
    let recycler = DirectRecycler::new();
    for path in [&direct, &folder_direct] {
        assert_eq!(recycler.try_recycle(path, &|| false), Direct::Recycled);
    }
    drop(recycler);

    let record_for = |original: &Path| {
        let item = recycle_bin::enumerate_recycle_bin()
            .unwrap()
            .into_iter()
            .find(|item| item.original_path == original)
            .unwrap();
        let name = item.physical_path.file_name().unwrap().to_string_lossy();
        let index = item
            .physical_path
            .with_file_name(name.replacen("$R", "$I", 1));
        decode(&std::fs::read(index).unwrap()).unwrap()
    };
    let (shell, ours) = (record_for(&by_shell), record_for(&direct));
    let (shell_folder, our_folder) = (record_for(&folder_by_shell), record_for(&folder_direct));
    purge_recycled_from(temp.path());
    assert_eq!(our_folder.format, shell_folder.format);
    assert_eq!(our_folder.item_bytes, shell_folder.item_bytes);
    assert_eq!(ours.format, shell.format);
    assert_eq!(ours.item_bytes, shell.item_bytes);
    assert_eq!(
        String::from_utf16_lossy(&ours.restore_to),
        direct.to_string_lossy()
    );
    // Same clock, a few seconds apart at most (FILETIME is in 100 ns units).
    assert!(ours.recycled_at.0.abs_diff(shell.recycled_at.0) < 600_000_000);
}

#[test]
fn folders_hosting_a_mounted_volume_are_detected() {
    let mounts = MountedFolders::from_paths(vec![r"C:\Mounts\Disk\".into(), r"D:\Data".into()]);
    assert!(mounts.any_inside(r"C:\Mounts"));
    assert!(mounts.any_inside(r"c:\mounts\DISK"));
    assert!(mounts.any_inside(r"D:\Data"));
    assert!(!mounts.any_inside(r"C:\Mount"));
    assert!(!mounts.any_inside(r"C:\Mounts\Disk\Inside"));
    assert!(!mounts.any_inside(r"D:\Data2"));
}

#[test]
fn mounted_volumes_can_be_listed() {
    assert!(MountedFolders::load().is_some());
}

#[test]
fn shell_items_of_any_length_name_their_volume() {
    let long = format!(r"\\?\d:\{}", "a".repeat(400));
    assert_eq!(
        volume::drive_root(Path::new(&long)).as_deref(),
        Some(r"D:\")
    );
    assert_eq!(
        volume::drive_root(Path::new(r"C:\file.txt")).as_deref(),
        Some(r"C:\")
    );
    assert_eq!(
        volume::drive_root(Path::new(r"\\server\share\file.txt")),
        None
    );
}

#[test]
fn settings_key_guid_comes_only_from_a_volume_name() {
    let guid = "{01234567-89ab-cdef-0123-456789ABCDEF}";
    let name = format!(r"\\?\Volume{guid}\");
    assert_eq!(volume::braced_guid(&name), Some(guid));
    for rejected in [
        format!(r"Volume{guid}\"),
        format!(r"\\?\Volume{guid}"),
        format!(r"\\?\Disk{guid}\"),
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcde}\".to_string(),
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdeg}\".to_string(),
        r"\\?\Volume(01234567-89ab-cdef-0123-456789abcdef)\".to_string(),
        r"\\?\Volume{}\".to_string(),
        String::new(),
    ] {
        assert_eq!(volume::braced_guid(&rejected), None, "{rejected}");
    }
}

/// A synthetic bin directory holding the given files.
fn bin_with(files: &[(&str, Vec<u8>)]) -> tempfile::TempDir {
    let bin = tempfile::tempdir().unwrap();
    for (name, contents) in files {
        std::fs::write(bin.path().join(name), contents).unwrap();
    }
    bin
}

fn current_index() -> Vec<u8> {
    encode(&units(r"C:\folder\file.txt"), 10, FileTime(1))
}

#[test]
fn bins_without_conflicting_index_files_are_writable() {
    assert!(volume::existing_records_are_known(bin_with(&[]).path()));
    let unrelated = bin_with(&[
        ("desktop.ini", b"[.ShellClassInfo]".to_vec()),
        ("$RABC123.txt", b"data entry".to_vec()),
    ]);
    assert!(volume::existing_records_are_known(unrelated.path()));
    let current = bin_with(&[("$IABC123.txt", current_index())]);
    assert!(volume::existing_records_are_known(current.path()));
}

#[test]
fn any_foreign_or_damaged_index_file_blocks_the_bin() {
    let mut older_format = current_index();
    older_format[..8].copy_from_slice(&1u64.to_le_bytes());
    let mut cut_short = current_index();
    cut_short.truncate(cut_short.len() - 4);
    for (label, contents) in [
        ("older format", older_format),
        ("cut short", cut_short),
        ("empty", Vec::new()),
        ("oversized", vec![0u8; 70_000]),
    ] {
        let bin = bin_with(&[("$IAAA111", current_index()), ("$IZZZ999", contents)]);
        assert!(!volume::existing_records_are_known(bin.path()), "{label}");
    }
    let missing = tempfile::tempdir().unwrap().path().join("absent");
    assert!(!volume::existing_records_are_known(&missing));
}

#[test]
fn format_check_reads_a_bounded_sample() {
    // NTFS lists names in sorted order, so the damaged file comes last.
    let mut files: Vec<(String, Vec<u8>)> = (0..volume::SAMPLED_INDEX_FILES)
        .map(|number| (format!("$IAAA00{number}"), current_index()))
        .collect();
    files.push(("$IZZZ999".to_string(), b"damaged".to_vec()));
    let named: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(name, contents)| (name.as_str(), contents.clone()))
        .collect();
    assert!(volume::existing_records_are_known(bin_with(&named).path()));
    // One valid file fewer and the damaged one is part of the sample.
    assert!(!volume::existing_records_are_known(
        bin_with(&named[1..]).path()
    ));
}

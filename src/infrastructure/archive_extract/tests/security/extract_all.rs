use super::*;

#[test]
fn every_native_format_preserves_the_tree_and_numbers_conflicts() -> io::Result<()> {
    let tar = tar_files()?;
    for (ext, bytes) in [
        (
            "zip",
            zip_files(&[("a/file.txt", b"one"), ("b/file.txt", b"two")]),
        ),
        ("7z", solid_seven_zip()),
        ("rar", rar_files()),
        ("tar", tar.clone()),
        ("tgz", encode_archive("tar.gz", &tar)?),
        ("tbz2", encode_archive("tar.bz2", &tar)?),
        ("txz", encode_archive("tar.xz", &tar)?),
        ("tzst", encode_archive("tar.zst", &tar)?),
    ] {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join(format!("archive.{ext}"));
        fs::write(&archive, &bytes)?;
        let streams = zone::supports_streams(&File::open(&archive)?)?;
        if streams {
            fs::write(downloaded_mark(&archive), b"[ZoneTransfer]\nZoneId=3\n")?;
        }
        let dest = temp.path().join("new/output");
        let progress = new_shared_progress();
        assert!(supports_archive(&archive));
        for _ in 0..2 {
            extract_all(&archive, &dest, &progress, &new_cancel_flag())
                .unwrap_or_else(|error| panic!("{ext}: {error:?}"));
            assert!(progress.lock().unwrap().is_none());
        }
        for (folder, expected) in [("a", b"one"), ("b", b"two")] {
            for name in ["file.txt", "file (1).txt"] {
                let file = dest.join(folder).join(name);
                assert_eq!(fs::read(&file)?, expected, "{ext}");
                if streams {
                    assert_eq!(
                        fs::read(downloaded_mark(&file))?,
                        b"[ZoneTransfer]\r\nZoneId=3\r\n"
                    );
                }
            }
        }
        assert_eq!(fs::read(&archive)?, bytes);
    }
    for name in ["file.gz", "file.gzip", "file.txt"] {
        assert!(!supports_archive(Path::new(name)));
    }
    Ok(())
}

#[test]
fn extracting_beside_the_source_keeps_the_archive_intact() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.zip");
    let bytes = zip_files(&[("archive.zip", b"nested")]);
    fs::write(&archive, &bytes)?;
    extract_all(
        &archive,
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap();
    assert_eq!(fs::read(archive)?, bytes);
    assert_eq!(fs::read(temp.path().join("archive (1).zip"))?, b"nested");
    Ok(())
}

#[test]
fn tar_links_and_special_entries_are_never_written_as_empty_files() -> io::Result<()> {
    use tar::EntryType;

    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.tar");
    let dest = temp.path().join("output");
    for kind in [EntryType::Link, EntryType::Symlink, EntryType::Fifo] {
        let mut tar = tar::Builder::new(Vec::new());
        append_entry(&mut tar, "entry", kind.as_byte(), b"")?;
        fs::write(&archive, tar.into_inner()?)?;
        let failure =
            extract_all(&archive, &dest, &new_shared_progress(), &new_cancel_flag()).unwrap_err();
        assert_eq!(failure.problem, ExtractionProblem::InvalidArchive);
        assert!(!dest.exists());
    }
    Ok(())
}

#[test]
fn an_archive_with_only_empty_directories_succeeds() -> io::Result<()> {
    use crate::infrastructure::archive_create::{self, CompressionFormat};

    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir_all(root.join("folder/empty"))?;
    for format in [CompressionFormat::Zip, CompressionFormat::SevenZip] {
        archive_create::create_archive(
            &[root.join("folder")],
            &root.join(format!("archive.{}", format.extension())),
            format,
            &archive_create::new_shared_progress(),
            &new_cancel_flag(),
        )?;
    }
    let mut tar = tar::Builder::new(Vec::new());
    append_entry(&mut tar, "pax_global_header", b'g', b"16 comment=test\n")?;
    append_entry(&mut tar, "folder/empty/", b'5', b"")?;
    fs::write(root.join("archive.tar"), tar.into_inner()?)?;
    for ext in ["zip", "7z", "tar"] {
        let dest = root.join(ext);
        extract_all(
            &root.join(format!("archive.{ext}")),
            &dest,
            &new_shared_progress(),
            &new_cancel_flag(),
        )
        .unwrap_or_else(|error| panic!("{ext}: {error:?}"));
        assert!(dest.join("folder/empty").is_dir(), "{ext}");
        assert_eq!(fs::read_dir(&dest)?.count(), 1);
    }
    Ok(())
}

#[test]
fn invalid_cancelled_and_traversing_archives_leave_no_destination() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.zip");
    let dest = temp.path().join("output");
    let progress = new_shared_progress();
    for (bytes, cancelled, problem) in [
        (single_entry_zip(), true, ExtractionProblem::Cancelled),
        (
            b"invalid".to_vec(),
            false,
            ExtractionProblem::InvalidArchive,
        ),
        (
            zip_files(&[("ok.txt", b"one"), ("../outside.txt", b"two")]),
            false,
            ExtractionProblem::InvalidArchive,
        ),
    ] {
        fs::write(&archive, bytes)?;
        let cancel = new_cancel_flag();
        cancel.store(cancelled, Ordering::Relaxed);
        let failure = extract_all(&archive, &dest, &progress, &cancel).unwrap_err();
        assert_eq!(failure.problem, problem);
        assert_eq!(failure.completed, 0);
        assert!(progress.lock().unwrap().is_none());
        assert!(!dest.exists());
        assert!(!temp.path().join("outside.txt").exists());
    }
    Ok(())
}

#[test]
fn junctions_cannot_redirect_the_suggested_folder_or_a_subfolder() -> io::Result<()> {
    use crate::infrastructure::windows::relative_file::test_junction;
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.zip");
    let outside = temp.path().join("outside");
    fs::create_dir(&outside)?;
    fs::write(&archive, zip_files(&[("folder/file.txt", b"data")]))?;
    for (output, link) in [("first", "first"), ("second", r"second\folder")] {
        let link = temp.path().join(link);
        fs::create_dir_all(link.parent().unwrap())?;
        test_junction(&link, &outside)?;
        let failure = extract_all(
            &archive,
            &temp.path().join(output),
            &new_shared_progress(),
            &new_cancel_flag(),
        )
        .unwrap_err();
        assert_eq!(failure.problem, ExtractionProblem::Io);
        assert_eq!(fs::read_dir(&outside)?.count(), 0);
    }
    Ok(())
}

use super::*;

#[test]
fn selected_junction_accepts_normal_descendants_and_refuses_nested_redirection() -> io::Result<()> {
    use crate::infrastructure::windows::relative_file::test_junction;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let selected = root.join("selected");
    let destination = root.join("destination");
    let outside = root.join("outside");
    fs::create_dir_all(destination.join("folder"))?;
    fs::create_dir(&outside)?;
    test_junction(&selected, &destination)?;
    test_junction(&destination.join("folder").join("link"), &outside)?;
    let archive = root.join("archive.zip");
    fs::write(
        &archive,
        zip_files(&[
            ("folder/sub/写真.txt", b"kept"),
            ("folder/link/file.txt", b"blocked"),
        ]),
    )?;
    let progress = new_shared_progress();
    let error = extract_files_from_archive(
        &[archive.join("folder")],
        &selected,
        &progress,
        &new_cancel_flag(),
    )
    .unwrap_err();
    assert_eq!(error.completed, 1);
    assert_eq!(error.problem, ExtractionProblem::Io);
    assert_eq!(fs::read(destination.join("folder/sub/写真.txt"))?, b"kept");
    assert_eq!(fs::read_dir(outside)?.count(), 0);
    assert!(progress.lock().unwrap().is_none());
    Ok(())
}

#[test]
fn parent_and_output_stay_pinned_during_an_active_write() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let file = Path::new("folder/nested/file.txt");
    let mut budget = Budget::default();
    let mut job = Job {
        output: OutputTree::open(root)?,
        budget: &mut budget,
        progress: &new_shared_progress(),
        cancel: &new_cancel_flag(),
        zone: None,
    };
    job.write(file, 4, |writer| {
        writer.write_all(b"da")?;
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    for part in [Path::new("folder"), Path::new("folder/nested"), file] {
                        assert!(fs::rename(root.join(part), root.join("other")).is_err());
                    }
                })
                .join()
                .unwrap()
        });
        writer.write_all(b"ta")
    })?;
    assert_eq!(fs::read(root.join(file))?, b"data");
    drop(job);
    fs::rename(root.join("folder"), root.join("other"))?;
    Ok(())
}

#[test]
fn inaccessible_mark_is_not_treated_as_an_unmarked_archive() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.zip");
    fs::write(&archive, single_entry_zip())?;
    if !zone::supports_streams(&File::open(&archive)?)? {
        return Ok(());
    }
    let mark = downloaded_mark(&archive);
    fs::write(&mark, b"[ZoneTransfer]\nZoneId=3\n")?;
    let _exclusive = File::options().read(true).share_mode(0).open(&mark)?;
    let error = extract_files_from_archive(
        &[archive.join("local.txt")],
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap_err();
    assert_eq!(error.problem, ExtractionProblem::Zone);
    assert_eq!(error.completed, 0);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn colliding_names_in_one_request_keep_each_archives_own_zone() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut paths = Vec::new();
    for id in [0u8, 3, 4] {
        let archive = temp.path().join(format!("archive-{id}.zip"));
        fs::write(&archive, zip_files(&[("folder/file.bin", &[id])]))?;
        if !zone::supports_streams(&File::open(&archive)?)? {
            return Ok(());
        }
        if id != 0 {
            fs::write(
                downloaded_mark(&archive),
                format!("[ZoneTransfer]\nZoneId={id}\nHostUrl=private\n"),
            )?;
        }
        paths.push(archive.join("folder"));
    }
    extract_files_from_archive(
        &paths,
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap();
    // Archive groups have no defined order. Match each mark to its payload.
    let folder = temp.path().join("folder");
    let mut seen = Vec::new();
    for name in ["file.bin", "file (1).bin", "file (2).bin"] {
        let file = folder.join(name);
        let bytes = fs::read(&file)?;
        assert_eq!(bytes.len(), 1);
        let id = bytes[0];
        let mark = downloaded_mark(&file);
        if id == 0 {
            assert!(!mark.try_exists()?);
        } else {
            assert_eq!(
                fs::read_to_string(mark)?,
                format!("[ZoneTransfer]\r\nZoneId={id}\r\n")
            );
        }
        seen.push(id);
    }
    seen.sort_unstable();
    assert_eq!(seen, [0, 3, 4]);
    assert_eq!(fs::read_dir(folder)?.count(), 3);
    Ok(())
}

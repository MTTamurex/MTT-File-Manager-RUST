use super::*;
use crate::infrastructure::windows::file_properties::general::downloaded_mark;
use base64::{engine::general_purpose::STANDARD, Engine};

mod destination;
mod extract_all;

fn zip_files(items: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for &(name, bytes) in items {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn solid_seven_zip() -> Vec<u8> {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
    let mut writer = ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
    writer
        .push_archive_entries(
            vec![
                ArchiveEntry::new_file("a/file.txt"),
                // Streamless entries inside a solid block are visited by the
                // block decoder. The trailing empty file is outside the block.
                ArchiveEntry {
                    has_stream: false,
                    ..ArchiveEntry::new_file("b/empty.txt")
                },
                ArchiveEntry::new_file("b/file.txt"),
            ],
            vec![
                SourceReader::new(b"one".as_slice()),
                SourceReader::new(b"".as_slice()),
                SourceReader::new(b"two".as_slice()),
            ],
        )
        .unwrap();
    writer
        .push_archive_entry(ArchiveEntry::new_file("empty.txt"), None::<File>)
        .unwrap();
    writer.finish().unwrap().into_inner()
}

// Synthetic, store-only RAR 4.x with a/file.txt = one and b/file.txt = two.
pub(in crate::infrastructure::archive_extract) fn rar_files() -> Vec<u8> {
    STANDARD
        .decode(concat!(
            "UmFyIRoHAM+QcwAADQAAAAAAAAAMFnQAgCoAAwAAAAMAAAAC8YZsegAAAAAUMAoAIAAAAGFcZmls",
            "ZS50eHRvbmXpqnQAgCoAAwAAAAMAAAACZorKEQAAAAAUMAoAIAAAAGJcZmlsZS50eHR0d2/EPXsAQAcA"
        ))
        .unwrap()
}

fn tar_files() -> io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    append_entry(&mut builder, "a/file.txt", b'0', b"one")?;
    append_entry(&mut builder, "b/file.txt", b'0', b"two")?;
    builder.into_inner()
}

#[test]
fn all_formats_select_only_the_full_name_and_mark_only_the_new_output() -> io::Result<()> {
    for (extension, bytes) in [
        (
            "zip",
            zip_files(&[("a/file.txt", b"one"), ("b/file.txt", b"two")]),
        ),
        ("7z", solid_seven_zip()),
        ("rar", rar_files()),
        ("tar", tar_files()?),
    ] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let archive = root.join(format!("archive.{extension}"));
        let original = root.join("file.txt");
        fs::write(&archive, bytes)?;
        fs::write(&original, b"original")?;
        let streams = zone::supports_streams(&File::open(&archive)?)?;
        if streams {
            fs::write(
                downloaded_mark(&archive),
                b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=private\r\n",
            )?;
        }
        let progress = new_shared_progress();
        extract_files_from_archive(
            &[archive.join("b/file.txt")],
            root,
            &progress,
            &new_cancel_flag(),
        )
        .unwrap_or_else(|e| panic!("failed to extract {extension}: {e:?}"));
        assert!(progress.lock().unwrap().is_none());
        assert_eq!(fs::read(&original)?, b"original");
        assert!(!downloaded_mark(&original).exists());
        let out = root.join("file (1).txt");
        assert_eq!(fs::read(&out)?, b"two", "{extension}");
        assert_eq!(fs::read_dir(root)?.count(), 3, "{extension}");
        if streams {
            assert_eq!(
                fs::read(downloaded_mark(&out))?,
                b"[ZoneTransfer]\r\nZoneId=3\r\n"
            );
        }
    }
    Ok(())
}

#[test]
fn seven_zip_empty_files_and_selected_solid_subfolders_are_written_once() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.7z");
    fs::write(&archive, solid_seven_zip())?;
    extract_files_from_archive(
        &[archive.join("b"), archive.join("empty.txt")],
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap();
    assert_eq!(fs::read(temp.path().join("b/file.txt"))?, b"two");
    assert_eq!(fs::metadata(temp.path().join("b/empty.txt"))?.len(), 0);
    assert_eq!(fs::read_dir(temp.path().join("b"))?.count(), 2);
    assert_eq!(fs::metadata(temp.path().join("empty.txt"))?.len(), 0);
    assert_eq!(fs::read_dir(temp.path())?.count(), 3);
    Ok(())
}

#[test]
fn unmarked_local_and_restricted_archives_keep_the_correct_zone() -> io::Result<()> {
    for zone_id in [None, Some(2), Some(4)] {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("archive.zip");
        fs::write(&archive, single_entry_zip())?;
        if !zone::supports_streams(&File::open(&archive)?)? {
            return Ok(());
        }
        if let Some(id) = zone_id {
            let mut data = vec![0xff, 0xfe];
            data.extend(
                format!("[ZoneTransfer]\nZoneId={id}\nReferrerUrl=private\n")
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            );
            fs::write(downloaded_mark(&archive), data)?;
        }
        extract_files_from_archive(
            &[archive.join("local.txt")],
            temp.path(),
            &new_shared_progress(),
            &new_cancel_flag(),
        )
        .unwrap();
        let mark = downloaded_mark(&temp.path().join("local.txt"));
        if zone_id == Some(4) {
            assert_eq!(fs::read(mark)?, b"[ZoneTransfer]\r\nZoneId=4\r\n");
        } else {
            assert!(!mark.exists());
        }
    }
    Ok(())
}

#[test]
fn ambiguous_basename_never_selects_a_nested_file() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.tar");
    fs::write(&archive, tar_files()?)?;
    let error = extract_files_from_archive(
        &[archive.join("file.txt")],
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap_err();
    assert_eq!(error.problem, ExtractionProblem::InvalidArchive);
    assert_eq!(error.completed, 0);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn a_valid_selection_does_not_hide_a_missing_or_ambiguous_one() -> io::Result<()> {
    for (extension, bytes) in [
        (
            "zip",
            zip_files(&[("a/file.txt", b"one"), ("b/file.txt", b"two")]),
        ),
        ("7z", solid_seven_zip()),
        ("rar", rar_files()),
        ("tar", tar_files()?),
    ] {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join(format!("archive.{extension}"));
        fs::write(&archive, bytes)?;
        let failure = extract_files_from_archive(
            &[archive.join("a/file.txt"), archive.join("file.txt")],
            temp.path(),
            &new_shared_progress(),
            &new_cancel_flag(),
        )
        .unwrap_err();
        assert_eq!(failure.problem, ExtractionProblem::InvalidArchive);
        // TAR is streamed in one pass. Other readers preflight the selection.
        let completed = usize::from(extension == "tar");
        assert_eq!(failure.completed, completed, "{extension}");
        assert_eq!(fs::read_dir(temp.path())?.count(), completed + 1);
        if completed == 1 {
            assert_eq!(fs::read(temp.path().join("file.txt"))?, b"one");
        }
    }
    Ok(())
}

#[test]
fn failed_or_cancelled_write_keeps_completed_files_and_cleans_only_its_partial() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dest = temp.path();
    let progress = new_shared_progress();
    let mut budget = Budget::default();
    let cancel = new_cancel_flag();
    let mut job = Job {
        output: OutputTree::open(dest)?,
        budget: &mut budget,
        progress: &progress,
        cancel: &cancel,
        zone: None,
    };
    job.copy(Path::new("file.txt"), 3, &mut b"one".as_slice())?;
    let error = job
        .copy(Path::new("file.txt"), 2, &mut b"two".as_slice())
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(
        job.copy(Path::new("file.txt"), 4, &mut b"two".as_slice())
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert!(job
        .write(Path::new("file.txt"), 3, |writer| {
            writer.write_all(b"two")?;
            cancel.store(true, Ordering::Relaxed);
            Ok(())
        })
        .is_err());
    assert_eq!(job.budget.completed, 1);
    assert_eq!(fs::read(dest.join("file.txt"))?, b"one");
    assert_eq!(fs::read_dir(dest)?.count(), 1);
    Ok(())
}

#[test]
fn cancellation_and_io_failure_are_distinct_and_clear_progress() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let progress = new_shared_progress();
    let cancel = new_cancel_flag();
    for (cancelled, problem) in [
        (false, ExtractionProblem::Io),
        (true, ExtractionProblem::Cancelled),
    ] {
        cancel.store(cancelled, Ordering::Relaxed);
        let error = extract_files_from_archive(
            &[temp.path().join("missing.zip/item.txt")],
            temp.path(),
            &progress,
            &cancel,
        )
        .unwrap_err();
        assert_eq!(error.problem, problem);
        assert_eq!(error.completed, 0);
        assert!(progress.lock().unwrap().is_none());
    }
    Ok(())
}

#[test]
fn small_budgets_bound_metadata_and_skipped_data_before_publishing() -> io::Result<()> {
    for (extension, bytes, work_left, scanned_left) in [
        ("tar", tar_files()?, 1023, 10),
        ("7z", solid_seven_zip(), 5, 10),
        ("rar", rar_files(), 20, 1),
        (
            "zip",
            zip_files(&[("a/file.txt", b"one"), ("b/file.txt", b"two")]),
            20,
            1,
        ),
    ] {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join(format!("archive.{extension}"));
        fs::write(&archive, bytes)?;
        let mut budget = Budget {
            work_left,
            scanned_left,
            ..Budget::default()
        };
        let error = Job {
            output: OutputTree::open(temp.path())?,
            budget: &mut budget,
            progress: &new_shared_progress(),
            cancel: &new_cancel_flag(),
            zone: None,
        }
        .extract(&archive, &["b/file.txt"])
        .unwrap_err();
        assert_eq!(
            error.kind(),
            io::ErrorKind::FileTooLarge,
            "{extension}: {error:?}"
        );
        assert_eq!(budget.completed, 0);
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    }
    Ok(())
}

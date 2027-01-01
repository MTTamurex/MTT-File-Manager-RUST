use super::*;
use std::io::{self, Write};
use std::sync::mpsc::channel;
use std::time::Duration;

#[test]
fn only_success_returns_the_requested_panel_and_every_job_finishes_once() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("archive.zip");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive)?);
    for name in ["first.txt", "folder/file.txt"] {
        writer.start_file(name, zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"data")?;
    }
    writer.finish()?;
    let (tx, rx) = channel();
    let (sender, results) = channel();
    start_archive_extraction_worker(
        rx,
        sender,
        archive_extract::new_shared_progress(),
        archive_extract::new_cancel_flag(),
    );
    for (folder, open_in, blocked) in [
        ("first", Some(ActivePanel::Right), true),
        ("second", None, false),
        ("third", Some(ActivePanel::Left), false),
    ] {
        let dest = temp.path().join(folder);
        if blocked {
            std::fs::create_dir(&dest)?;
            std::fs::write(dest.join("folder"), b"original")?;
        }
        tx.send(ArchiveExtractionRequest::ExtractAll(ExtractAllRequest {
            archive: archive.clone(),
            dest_folder: dest.clone(),
            open_in,
        }))
        .unwrap();
        let next = || results.recv_timeout(Duration::from_secs(15)).unwrap();
        let FileOperationResult::ExtractionFinished {
            dest_folder,
            result,
        } = next()
        else {
            panic!("missing extraction result");
        };
        assert_eq!(dest_folder, dest);
        assert_eq!(std::fs::read(dest.join("first.txt"))?, b"data");
        if blocked {
            assert_eq!(std::fs::read(dest.join("folder"))?, b"original");
            assert_eq!(
                result.unwrap_err(),
                failure_message(ExtractionFailure {
                    problem: ExtractionProblem::Io,
                    completed: 1,
                })
            );
        } else {
            assert_eq!(result.unwrap(), open_in);
        }
        assert!(matches!(
            next(),
            FileOperationResult::UndoRecorded(UndoEntry::Copy { left_behind: 1, .. })
        ));
        assert!(matches!(next(), FileOperationResult::FinishedNoRefresh));
    }
    Ok(())
}

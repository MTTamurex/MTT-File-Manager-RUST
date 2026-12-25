use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn lzma() -> Vec<u8> {
    // Python zipfile.ZIP_LZMA, one entry "file.txt" containing "test stream".
    STANDARD
        .decode(concat!(
            "UEsDBD8AAgAOAB2PmF3wGRB9HgAAAAsAAAAIAAAAZmlsZS50eHQJBAUAXQAAgAAAOhlKzhz6Abu1",
            "Nj53psC///ed8ABQSwECPwA/AAIADgAdj5hd8BkQfR4AAAALAAAACAAAAAAAAAAAAAAAgAEAAAAA",
            "ZmlsZS50eHRQSwUGAAAAAAEAAQA2AAAARAAAAAAA"
        ))
        .unwrap()
}

fn encode(method: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(method)
        .compression_level(Some(1));
    writer.start_file("file.txt", options).unwrap();
    writer.write_all(b"test stream").unwrap();
    writer.finish().unwrap().into_inner()
}

fn central(bytes: &[u8]) -> usize {
    bytes.windows(4).position(|m| m == b"PK\x01\x02").unwrap()
}

fn check(bytes: &[u8], expected: Option<ExtractionProblem>) -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.zip");
    fs::write(&path, bytes)?;
    let result = extract_files_from_archive(
        &[path.join("file.txt")],
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    );
    if let Some(problem) = expected {
        let failure = result.unwrap_err();
        assert_eq!(failure.problem, problem);
        assert_eq!(failure.completed, 0);
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    } else {
        result.unwrap();
        assert_eq!(fs::read(temp.path().join("file.txt"))?, b"test stream");
    }
    Ok(())
}

#[test]
fn compressed_members_require_correct_crc_before_publication() -> io::Result<()> {
    for mut bytes in [
        lzma(),
        encode(CompressionMethod::Xz),
        encode(CompressionMethod::Zstd),
    ] {
        check(&bytes, None)?;
        // Both headers agree, but the checksum does not match the contents.
        let cd = central(&bytes);
        bytes[14] ^= 1;
        bytes[cd + 16] ^= 1;
        check(&bytes, Some(ExtractionProblem::InvalidArchive))?;
    }
    Ok(())
}

#[test]
fn lzma_dictionary_and_probability_model_are_checked_together() -> io::Result<()> {
    let mut bytes = lzma();
    let dictionary = 30 + "file.txt".len() + 5;
    for size in [u32::MAX, (limits::DECODER_KIB * 1024) as u32] {
        bytes[dictionary..dictionary + 4].copy_from_slice(&size.to_le_bytes());
        check(&bytes, Some(ExtractionProblem::Limit))?;
    }
    Ok(())
}

#[test]
fn gaps_may_contain_padding_but_never_an_unlisted_local_header() -> io::Result<()> {
    let bytes = lzma();
    let mut prefixed = vec![0; 65534];
    prefixed.extend_from_slice(&bytes);
    check(&prefixed, None)?;
    // Make the unlisted header span the gap scanner's buffer boundary.
    prefixed.splice(65534..65534, bytes[..central(&bytes)].iter().copied());
    check(&prefixed, Some(ExtractionProblem::InvalidArchive))
}

#[test]
fn duplicate_names_and_overlapping_entries_prevent_all_writes() -> io::Result<()> {
    let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
    for name in ["file.txt", "next.txt"] {
        writer
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(b"test stream")?;
    }
    let bytes = writer.finish().unwrap().into_inner();
    check(&bytes, None)?;
    let mut duplicate = bytes.clone();
    for index in bytes
        .windows(8)
        .enumerate()
        .filter_map(|(i, n)| (n == b"next.txt").then_some(i))
    {
        duplicate[index..index + 8].copy_from_slice(b"file.txt");
    }
    check(&duplicate, Some(ExtractionProblem::InvalidArchive))?;
    let cd = central(&bytes);
    let mut overlap = bytes;
    for offset in [18, 22, cd + 20, cd + 24] {
        overlap[offset] += 1;
    }
    check(&overlap, Some(ExtractionProblem::InvalidArchive))
}

#[test]
fn metadata_quota_carries_over_to_the_next_archive() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.zip");
    fs::write(&path, single_entry_zip())?;
    let mut budget = Budget::default();
    let mut job = Job {
        output: OutputTree::open(temp.path())?,
        budget: &mut budget,
        progress: &new_shared_progress(),
        cancel: &new_cancel_flag(),
        zone: None,
    };
    let before = job.budget.zip_metadata_left;
    job.extract(&path, &["local.txt"])?;
    let used = before - job.budget.zip_metadata_left;
    job.budget.zip_metadata_left = used - 1;
    assert_eq!(
        job.extract(&path, &["local.txt"]).unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    assert_eq!(job.budget.completed, 1);
    assert_eq!(fs::read_dir(temp.path())?.count(), 2);
    Ok(())
}

#[test]
fn read_ahead_stays_inside_each_member_and_exact_budgets_succeed() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.zip");
    let mut writer = ZipWriter::new(File::create(&path)?);
    let entries = [
        ("small", CompressionMethod::Deflated, 4096),
        ("large", CompressionMethod::Stored, (1 << 20) + 1),
        ("empty", CompressionMethod::Stored, 0),
        ("last", CompressionMethod::Xz, 8192),
    ];
    let mut total = 0;
    for (name, method, len) in entries {
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file(format!("folder/{name}"), options)?;
        writer.write_all(&vec![b'x'; len])?;
        total += len as u64;
    }
    drop(writer.finish()?);
    let mut budget = Budget {
        files_left: entries.len(),
        work_left: total,
        bytes_left: total,
        ..Budget::default()
    };
    Job {
        output: OutputTree::open(temp.path())?,
        budget: &mut budget,
        progress: &new_shared_progress(),
        cancel: &new_cancel_flag(),
        zone: None,
    }
    .extract(&path, &["folder"])?;
    assert_eq!(
        (budget.files_left, budget.work_left, budget.bytes_left),
        (0, 0, 0)
    );
    for (name, _, len) in entries {
        assert_eq!(
            fs::read(temp.path().join("folder").join(name))?,
            vec![b'x'; len]
        );
    }
    Ok(())
}

#[test]
fn zip64_extensible_sector_must_fit_the_metadata_window() -> io::Result<()> {
    let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
    writer.set_raw_zip64_extensible_data_sector(vec![0; 96 * 1024].into_boxed_slice());
    writer
        .start_file("file.txt", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"test stream")?;
    let mut bytes = writer.finish().unwrap().into_inner();
    // Make the legacy entry counts explicitly defer to the ZIP64 record.
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    bytes[end + 8..end + 12].fill(0xff);
    check(&bytes, None)?;

    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.zip");
    fs::write(&path, bytes)?;
    let mut budget = Budget {
        zip_metadata_left: 80 * 1024,
        ..Budget::default()
    };
    let error = Job {
        output: OutputTree::open(temp.path())?,
        budget: &mut budget,
        progress: &new_shared_progress(),
        cancel: &new_cancel_flag(),
        zone: None,
    }
    .extract(&path, &["file.txt"])
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn data_and_local_headers_can_precede_the_metadata_window() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.zip");
    let mut writer = ZipWriter::new(File::create(&path)?);
    let content = vec![1; 256 * 1024];
    writer
        .start_file(
            "file.txt",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
    writer.write_all(&content)?;
    drop(writer.finish().unwrap());
    let mut budget = Budget {
        zip_metadata_left: 80 * 1024,
        ..Budget::default()
    };
    Job {
        output: OutputTree::open(temp.path())?,
        budget: &mut budget,
        progress: &new_shared_progress(),
        cancel: &new_cancel_flag(),
        zone: None,
    }
    .extract(&path, &["file.txt"])?;
    assert_eq!(fs::read(temp.path().join("file.txt"))?, content);
    assert!(budget.zip_metadata_left > 0);
    Ok(())
}

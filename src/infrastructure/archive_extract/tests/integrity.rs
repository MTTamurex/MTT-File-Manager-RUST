use super::*;
use sevenz_rust2::{Archive, ArchiveEntry, ArchiveWriter, BlockDecoder, Password};

fn seven_zip() -> Vec<u8> {
    let mut writer = ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
    writer
        .push_archive_entry(
            ArchiveEntry::new_file("file.txt"),
            Some(io::repeat(1).take(2 << 20)),
        )
        .unwrap();
    writer.finish().unwrap().into_inner()
}

#[test]
fn seven_zip_limits_the_encoded_header_and_the_data_decoder_separately() {
    let mut writer = ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
    for i in 0..256 {
        writer
            .push_archive_entry(
                ArchiveEntry::new_file(&format!("directory/file{i}.txt")),
                None::<File>,
            )
            .unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    let offset = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    assert_eq!(
        bytes[32 + offset as usize],
        0x17,
        "expected an encoded header"
    );
    let password = Password::empty();
    let mut source = io::Cursor::new(bytes);
    assert!(matches!(
        Archive::read_with_memory_limit(&mut source, &password, 4),
        Err(sevenz_rust2::Error::MaxMemLimited { .. })
    ));

    let mut source = io::Cursor::new(seven_zip());
    let archive = Archive::read_with_memory_limit(&mut source, &password, 128).unwrap();
    let decoder = BlockDecoder::new(1, 0, &archive, &password, &mut source);
    let result = decoder.for_each_entries(&mut |_, _| panic!("oversized decoder created"));
    assert!(matches!(
        result,
        Err(sevenz_rust2::Error::MaxMemLimited { .. })
    ));
}

#[test]
fn corrupted_rar_and_seven_zip_never_leave_a_partial_file() -> io::Result<()> {
    let mut rar = security::rar_files();
    let start = rar.windows(3).position(|part| part == b"one").unwrap();
    rar[start] ^= 1;
    let mut seven = seven_zip();
    // The first stream immediately follows the 32-byte signature header.
    seven[32] ^= 1;
    for (ext, bytes, entry) in [("rar", rar, "a/file.txt"), ("7z", seven, "file.txt")] {
        let dir = tempfile::tempdir()?;
        let archive = dir.path().join(format!("archive.{ext}"));
        fs::write(&archive, bytes)?;
        let failure = extract_files_from_archive(
            &[archive.join(entry)],
            dir.path(),
            &new_shared_progress(),
            &new_cancel_flag(),
        )
        .unwrap_err();
        assert_eq!(failure.completed, 0, "{ext}");
        assert_eq!(failure.problem, ExtractionProblem::InvalidArchive, "{ext}");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1, "{ext}");
    }
    Ok(())
}

#[test]
fn solid_rar_charges_the_unselected_predecessor_and_writes_only_the_second_file() -> io::Result<()>
{
    use base64::{engine::general_purpose::STANDARD, Engine};

    // Synthetic RAR 5, 1 MiB dictionary. Both entries contain the same text
    // followed by a single distinguishing byte; the second uses the first.
    let bytes = STANDARD
        .decode(concat!(
            "UmFyIRoHAQDGWuDQDAEFCAQHAQGAgICAABAwofocAgK7gAAEgeAGIFQD7cmAGwAKYS9maWxlLnR4",
            "dMGjODMAUy91BC7iK8ghDiU0J45H1NiQftOGT+52Srup+6RWfPZ51mOtorTjve5tP1s8sf+gAAAH",
            "/k0As3olsRwCAp6AAASB4AYg7lLkUMAbAApiL2ZpbGUudHh0x4YbMgL8Mqu3+EjHHt+PyQEDCOm2",
            "vK//5AAAALksHXdWUQMFBAA="
        ))
        .unwrap();
    let mut expected = b"A sequence of sample text.\n".repeat(4096);
    expected.push(b'b');
    let size = expected.len() as u64;
    for available in [2 * size - 1, 2 * size] {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("archive.rar");
        fs::write(&path, &bytes)?;
        let mut budget = Budget {
            files_left: 1,
            bytes_left: size,
            work_left: available,
            ..Budget::default()
        };
        let result = Job {
            output: OutputTree::open(temp.path())?,
            budget: &mut budget,
            progress: &new_shared_progress(),
            cancel: &new_cancel_flag(),
            zone: None,
        }
        .extract(&path, &["b/file.txt"]);
        if available < 2 * size {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::FileTooLarge);
            assert_eq!(budget.completed, 0);
            assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        } else {
            result?;
            assert_eq!(
                (budget.completed, budget.bytes_left, budget.work_left),
                (1, 0, 0)
            );
            assert_eq!(fs::read(temp.path().join("file.txt"))?, expected);
            assert_eq!(fs::read_dir(temp.path())?.count(), 2);
        }
    }
    Ok(())
}

#[test]
fn damaged_gzip_trailer_reports_partial_extraction() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let archive = dir.path().join("archive.tar.gz");
    let mut compressed = encode_archive("tar.gz", &archive_bytes(false)?)?;
    let crc = compressed.len() - 8;
    compressed[crc] ^= 1;
    fs::write(&archive, compressed)?;
    let failure = extract_files_from_archive(
        &[archive.join("first.txt")],
        dir.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap_err();
    assert_eq!(failure.problem, ExtractionProblem::InvalidArchive);
    assert_eq!(failure.completed, 1);
    assert_eq!(fs::read(dir.path().join("first.txt"))?, [b'A'; 2048]);
    Ok(())
}

#[test]
fn gnu_long_name_cannot_consume_the_payload_budget() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("archive.tar");
    let mut header = tar::Header::new_gnu();
    header.set_path("longname")?;
    header.set_entry_type(tar::EntryType::GNULongName);
    header.set_size(8 << 20);
    header.set_cksum();
    let mut file = File::create(&path)?;
    file.write_all(header.as_bytes())?;
    file.set_len(512 + (8 << 20))?;
    drop(file);
    let failure = extract_files_from_archive(
        &[path.join("file.txt")],
        temp.path(),
        &new_shared_progress(),
        &new_cancel_flag(),
    )
    .unwrap_err();
    assert_eq!(failure.problem, ExtractionProblem::Limit);
    assert_eq!(failure.completed, 0);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

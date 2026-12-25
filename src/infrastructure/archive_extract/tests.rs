use super::*;
use std::fs;

mod integrity;
pub(super) mod security;
mod zip_cases;

fn extract_from_archive(
    archive_path: &Path,
    internal_paths: &[&str],
    destination: &Path,
    progress: &SharedExtractionProgress,
    cancel: &ExtractionCancelFlag,
    extracted: &mut usize,
    extracted_bytes: &mut u64,
) -> io::Result<usize> {
    let mut budget = Budget::default();
    let before = budget.bytes_left;
    let result = Job {
        output: OutputTree::open(destination)?,
        budget: &mut budget,
        progress,
        cancel,
        zone: None,
    }
    .extract(archive_path, internal_paths);
    *extracted = budget.completed;
    *extracted_bytes = before - budget.bytes_left;
    result.map(|()| budget.completed)
}

fn append_entry(
    builder: &mut tar::Builder<Vec<u8>>,
    name: &str,
    entry_type: u8,
    data: &[u8],
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_path(name)?;
    header.set_entry_type(tar::EntryType::new(entry_type));
    header.set_mode(0o644);
    header.set_size(data.len() as u64);
    header.set_cksum();
    builder.append(&header, data)
}

fn archive_bytes(with_pax: bool) -> io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    if with_pax {
        // GHSA-3pv8-6f4r-ffg2: size belongs to the file, not the GNU longname header.
        append_entry(&mut builder, "pax", b'x', b"13 size=2048\n")?;
        append_entry(&mut builder, "longname", b'L', b"renamed.txt\0")?;

        // Only PAX supplies the actual size. Ignoring PAX must also fail this fixture.
        let mut header = tar::Header::new_gnu();
        header.set_path("first.txt")?;
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(0);
        header.set_cksum();
        builder.append(&header, &[b'A'; 2048][..])?;
    } else {
        append_entry(&mut builder, "first.txt", b'0', &[b'A'; 2048])?;
    }
    append_entry(&mut builder, "second.txt", b'0', b"second file")?;
    builder.into_inner()
}

fn encode_archive(extension: &str, bytes: &[u8]) -> io::Result<Vec<u8>> {
    match extension {
        "tar" => Ok(bytes.to_vec()),
        "tar.gz" => {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Default::default());
            encoder.write_all(bytes)?;
            encoder.finish()
        }
        "tar.bz2" => {
            let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), Default::default());
            encoder.write_all(bytes)?;
            encoder.finish()
        }
        "tar.xz" => {
            let mut encoder = xz2::write::XzEncoder::new(Vec::new(), 1);
            encoder.write_all(bytes)?;
            encoder.finish()
        }
        "tar.zst" => zstd::stream::encode_all(bytes, 1),
        _ => unreachable!(),
    }
}

fn assert_tar_extraction(with_pax: bool, internal_paths: &[&str]) -> io::Result<()> {
    let bytes = archive_bytes(with_pax)?;
    let first_name = if with_pax { "renamed.txt" } else { "first.txt" };
    let expected_first = internal_paths.contains(&first_name);
    for extension in ["tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst"] {
        let temp = tempfile::tempdir()?;
        let archive_path = temp.path().join(format!("archive.{extension}"));
        let destination = temp.path().join("output");
        fs::create_dir(&destination)?;
        fs::write(&archive_path, encode_archive(extension, &bytes)?)?;

        let mut extracted = 0;
        let mut extracted_bytes = 0;
        let count = extract_from_archive(
            &archive_path,
            internal_paths,
            &destination,
            &new_shared_progress(),
            &new_cancel_flag(),
            &mut extracted,
            &mut extracted_bytes,
        )
        .unwrap_or_else(|error| panic!("extraction failed for {extension}: {error}"));

        assert_eq!(count, internal_paths.len(), "{extension}");
        assert_eq!(extracted, internal_paths.len(), "{extension}");
        let expected_bytes = if expected_first { 2048 + 11 } else { 11 };
        assert_eq!(extracted_bytes, expected_bytes, "{extension}");
        if expected_first {
            assert_eq!(fs::read(destination.join(first_name))?, vec![b'A'; 2048]);
        } else {
            assert!(!destination.join(first_name).exists(), "{extension}");
        }
        assert_eq!(fs::read(destination.join("second.txt"))?, b"second file");
        assert_eq!(
            fs::read_dir(&destination)?.count(),
            internal_paths.len(),
            "{extension}"
        );
    }
    Ok(())
}

#[test]
fn tar_pax_size_does_not_desynchronize_extension_headers() -> io::Result<()> {
    assert_tar_extraction(true, &["renamed.txt", "second.txt"])
}

#[test]
fn tar_pax_unselected_entry_does_not_hide_selected_entry() -> io::Result<()> {
    assert_tar_extraction(true, &["second.txt"])
}

#[test]
fn tar_regular_entries_extract_without_regression() -> io::Result<()> {
    assert_tar_extraction(false, &["first.txt", "second.txt"])
}

#[test]
fn unicode_selection_keeps_only_the_requested_file_or_subtree_in_all_formats() -> io::Result<()> {
    use crate::infrastructure::archive_create::{self, CompressionFormat};
    use base64::{engine::general_purpose::STANDARD, Engine};

    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in [("a/测试.txt", b"one"), ("b/Área/测试.txt", b"two")] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, data)?;
        append_entry(&mut tar, name, b'0', data)?;
    }
    fs::write(root.join("例.tar"), tar.into_inner()?)?;
    // Store-only RAR 5 with the same two synthetic files and no timestamps.
    let rar = STANDARD
        .decode(concat!(
            "UmFyIRoHAQAzkrXlCgEFBgAFAQGAgADMNrHWHAICgwAEgwAg8YZseoAAAAxhL+a1i+ivlS50eHRv",
            "bmVkGMorIgICgwAEgwAgZorKEYAAABJiL8OBcmVhL+a1i+ivlS50eHR0d28dd1ZRAwUEAA=="
        ))
        .unwrap();
    fs::write(root.join("例.rar"), rar)?;
    for format in [CompressionFormat::Zip, CompressionFormat::SevenZip] {
        archive_create::create_archive(
            &[root.join("a"), root.join("b")],
            &root.join(format!("例.{}", format.extension())),
            format,
            &archive_create::new_shared_progress(),
            &new_cancel_flag(),
        )?;
    }

    for ext in ["zip", "7z", "rar", "tar"] {
        let archive = root.join(format!("例.{ext}"));
        for (selected, relative) in [("b/Área/测试.txt", "测试.txt"), ("b/Área", "Área/测试.txt")]
        {
            let output = tempfile::tempdir_in(root)?;
            extract_files_from_archive(
                &[archive.join(selected)],
                output.path(),
                &new_shared_progress(),
                &new_cancel_flag(),
            )
            .unwrap_or_else(|e| panic!("{ext}: {e:?}"));
            let path = output.path().join(relative);
            assert_eq!(fs::read(&path)?, b"two", "{ext}");
            assert_eq!(fs::read_dir(output.path())?.count(), 1, "{ext}");
            assert_eq!(fs::read_dir(path.parent().unwrap())?.count(), 1, "{ext}");
        }
    }
    Ok(())
}

fn single_entry_zip() -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    writer
        .start_file("local.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"archive content").unwrap();
    writer.finish().unwrap().into_inner()
}

#[test]
fn zip_header_mismatch_is_rejected_without_changing_existing_files() -> io::Result<()> {
    let mut bytes = single_entry_zip();
    let central = bytes
        .windows(4)
        .position(|signature| signature == b"PK\x01\x02")
        .unwrap();
    bytes[central + 46..central + 55].copy_from_slice(b"alias.pdf");

    let temp = tempfile::tempdir()?;
    let archive_path = temp.path().join("archive.zip");
    let destination = temp.path().join("output");
    fs::create_dir(&destination)?;
    fs::write(&archive_path, bytes)?;
    fs::write(destination.join("local.txt"), b"original local content")?;
    fs::write(destination.join("alias.pdf"), b"original alias content")?;

    let mut extracted = 0;
    let mut extracted_bytes = 0;
    let error = extract_from_archive(
        &archive_path,
        &["alias.pdf"],
        &destination,
        &new_shared_progress(),
        &new_cancel_flag(),
        &mut extracted,
        &mut extracted_bytes,
    )
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(extracted, 0);
    assert_eq!(extracted_bytes, 0);
    assert_eq!(
        fs::read(destination.join("local.txt"))?,
        b"original local content"
    );
    assert_eq!(
        fs::read(destination.join("alias.pdf"))?,
        b"original alias content"
    );
    assert_eq!(fs::read_dir(&destination)?.count(), 2);
    Ok(())
}

#[test]
fn zip_consistent_headers_extract_without_regression() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let archive_path = temp.path().join("archive.zip");
    let destination = temp.path().join("output");
    fs::create_dir(&destination)?;
    fs::write(&archive_path, single_entry_zip())?;

    let mut extracted = 0;
    let mut extracted_bytes = 0;
    let count = extract_from_archive(
        &archive_path,
        &["local.txt"],
        &destination,
        &new_shared_progress(),
        &new_cancel_flag(),
        &mut extracted,
        &mut extracted_bytes,
    )?;

    assert_eq!(count, 1);
    assert_eq!(extracted, 1);
    assert_eq!(extracted_bytes, b"archive content".len() as u64);
    assert_eq!(fs::read(destination.join("local.txt"))?, b"archive content");
    Ok(())
}

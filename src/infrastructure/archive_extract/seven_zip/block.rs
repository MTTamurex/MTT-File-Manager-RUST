//! One block can keep several LZMA dictionaries alive at once. The reader
//! limits them individually and allows four times that limit in aggregate.
//! Account for the whole chain before opening even its first decoder.
use std::io;

use sevenz_rust2::{Block, EncoderMethod};

use super::{limit_exceeded, limits::Budget, DECODER_KIB};

pub(super) fn check(
    block: &Block,
    budget: &mut Budget,
    mut remaining_kib: usize,
) -> io::Result<()> {
    for (index, coder) in block.coders.iter().enumerate() {
        let size = block.get_unpack_size_at_index(index);
        budget.charge_work(size)?;
        let kib = memory_kib(coder.encoder_method_id(), coder.properties(), size)?;
        remaining_kib = remaining_kib.checked_sub(kib).ok_or_else(limit_exceeded)?;
    }
    Ok(())
}

fn memory_kib(method: &[u8], properties: &[u8], size: u64) -> io::Result<usize> {
    // The limited, single-threaded reader sizes dictionaries to the bytes
    // this coder produces. A larger configured window on a small file is OK.
    let used = |window: u32| {
        let size = u32::try_from(size).unwrap_or(u32::MAX);
        window.min(size).max(lzma_rust2::DICT_SIZE_MIN)
    };
    let kib = match method {
        EncoderMethod::ID_LZMA => {
            let [props, a, b, c, d, ..] = *properties else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            let window = used(u32::from_le_bytes([a, b, c, d]));
            if window as usize > DECODER_KIB * 1024 {
                return Err(limit_exceeded());
            }
            lzma_rust2::lzma_get_memory_usage_by_props(window, props)
                .map_err(|_| io::ErrorKind::InvalidData)?
        }
        EncoderMethod::ID_LZMA2 => {
            // LZMA2 stores its window as a single property byte (0..=40).
            let window = match properties.first().copied() {
                Some(n @ 0..=39) => (2 | u32::from(n & 1)) << (n / 2 + 11),
                Some(40) => u32::MAX,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            };
            lzma_rust2::lzma2_get_memory_usage(used(window))
        }
        // Four 256 KiB input buffers. Other enabled filters have no
        // archive-sized allocations. Unsupported methods fail in the reader.
        EncoderMethod::ID_BCJ2 => 1024,
        _ => 0,
    };
    Ok(kib as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sevenz_rust2::{Archive, ArchiveEntry, ArchiveWriter, Password};
    use std::io::Read;

    #[test]
    fn window_limits_include_the_model_and_take_the_stream_length_into_account() {
        let lzma = EncoderMethod::ID_LZMA;
        let lzma2 = EncoderMethod::ID_LZMA2;
        let big = 1 << 30;
        assert!(memory_kib(lzma, &[93, 0, 0, 0, 32], big).unwrap() > DECODER_KIB);
        assert!(memory_kib(lzma2, &[40], big).unwrap() > DECODER_KIB);
        assert!(memory_kib(lzma2, &[40], 10).unwrap() < 1024);
        assert!(memory_kib(lzma2, &[41], 10).is_err());
        assert!(memory_kib(lzma, &[93, 0], 10).is_err());
    }

    #[test]
    fn memory_and_work_include_every_stage_before_a_decoder_is_started() {
        let mut writer = ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
        writer.set_content_methods(vec![
            EncoderMethod::LZMA2.into(),
            EncoderMethod::LZMA2.into(),
        ]);
        writer
            .push_archive_entry(
                ArchiveEntry::new_file("file.bin"),
                Some(io::repeat(1).take(4096)),
            )
            .unwrap();
        let mut data = writer.finish().unwrap();
        data.set_position(0);
        let archive =
            Archive::read_with_memory_limit(&mut data, &Password::empty(), DECODER_KIB).unwrap();
        let block = &archive.blocks[0];
        assert_eq!(block.coders.len(), 2);
        let mut budget = Budget {
            work_left: block.get_unpack_size(),
            ..Budget::default()
        };
        assert_eq!(
            check(block, &mut budget, DECODER_KIB).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        let per_coder = memory_kib(EncoderMethod::ID_LZMA2, &[0], 4096).unwrap();
        assert_eq!(
            check(block, &mut Budget::default(), per_coder)
                .unwrap_err()
                .kind(),
            io::ErrorKind::FileTooLarge
        );
        check(block, &mut Budget::default(), per_coder * 2).unwrap();
    }
}

//! Bounded reads of container headers. Ambiguous tracks, unsupported versions
//! and truncated metadata fall through to the existing Windows handlers.
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::ops::Range;
use std::path::Path;

pub(super) fn read(path: &Path) -> Option<[u32; 2]> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let open = || Some(BufReader::with_capacity(32 * 1024, File::open(path).ok()?));
    let size = match ext.as_str() {
        "avi" => avi(open()?.fill_buf().ok()?)?,
        "mkv" | "webm" => matroska(open()?.fill_buf().ok()?)?,
        "mp4" | "mov" | "m4v" => mp4(open()?)?,
        _ => return None,
    };
    super::valid(size)
}

fn le32(bytes: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(start..start + 4)?.try_into().ok()?,
    ))
}

fn avi(bytes: &[u8]) -> Option<[u32; 2]> {
    if bytes.get(..4)? != b"RIFF"
        || bytes.get(8..16)? != b"AVI LIST"
        || bytes.get(20..28)? != b"hdrlavih"
        || le32(bytes, 28)? != 56
    {
        return None;
    }
    let header = bytes.get(20..)?.get(..le32(bytes, 16)? as usize)?;
    let mut chunks = header.get(68..)?;
    let mut video = false;
    let mut streams = 0;
    while !chunks.is_empty() {
        let len = le32(chunks, 4)? as usize;
        let chunk = chunks.get(8..)?.get(..len)?;
        if chunks.starts_with(b"LIST") && chunk.starts_with(b"strl") {
            if !chunk.starts_with(b"strlstrh") {
                return None;
            }
            streams += 1;
            if chunk.get(12..16)? == b"vids" {
                if video {
                    return None;
                }
                video = true;
            }
        }
        chunks = chunks.get(8 + len + (len & 1)..)?;
    }
    (video && streams == le32(bytes, 56)?).then_some([le32(bytes, 64)?, le32(bytes, 68)?])
}

// Read an EBML element identifier (marker retained) or size (marker removed).
fn vint(bytes: &mut &[u8], id: bool) -> Option<u64> {
    let first = *bytes.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len > if id { 4 } else { 8 } {
        return None;
    }
    let (prefix, rest) = bytes.split_at_checked(len)?;
    *bytes = rest;
    let first = if id {
        first
    } else {
        first & (0xffu16 >> len) as u8
    };
    Some(
        prefix[1..]
            .iter()
            .fold(u64::from(first), |v, b| v << 8 | u64::from(*b)),
    )
}

fn element<'a>(bytes: &mut &'a [u8], wanted: u64) -> Option<&'a [u8]> {
    while !bytes.is_empty() {
        let id = vint(bytes, true)?;
        let len = usize::try_from(vint(bytes, false)?).ok()?;
        let (body, rest) = bytes.split_at_checked(len)?;
        *bytes = rest;
        if id == wanted {
            return Some(body);
        }
    }
    None
}

fn number(mut bytes: &[u8], id: u64) -> Option<u32> {
    let value = element(&mut bytes, id)?;
    (1..=4)
        .contains(&value.len())
        .then(|| value.iter().fold(0, |v, b| v << 8 | u32::from(*b)))
}

fn matroska(mut bytes: &[u8]) -> Option<[u32; 2]> {
    element(&mut bytes, 0x1a45dfa3)?; // EBML header
    if vint(&mut bytes, true)? != 0x18538067 {
        return None;
    }
    // Segment can extend beyond our buffer or have unknown length. The
    // complete Tracks element, including all TrackEntry children, must fit.
    let len = usize::try_from(vint(&mut bytes, false)?).ok()?;
    let mut segment = &bytes[..bytes.len().min(len)];
    let mut tracks = element(&mut segment, 0x1654ae6b)?;
    let mut size = None;
    while !tracks.is_empty() {
        let mut track = element(&mut tracks, 0xae)?;
        if number(track, 0x83)? == 1 {
            if size.is_some() {
                return None;
            }
            let video = element(&mut track, 0xe0)?;
            size = Some([number(video, 0xb0)?, number(video, 0xba)?]);
        }
    }
    size
}

/// ISO BMFF: skip mdat and sample tables by their declared offsets, including
/// files with moov at the end. Bound seeks even for a long chain of tiny boxes.
struct Boxes {
    file: BufReader<File>,
    position: u64,
    remaining: u16,
}

impl Boxes {
    fn bytes<const N: usize>(&mut self, range: &Range<u64>) -> Option<[u8; N]> {
        if range.end.checked_sub(range.start)? < N as u64 {
            return None;
        }
        self.file
            .seek_relative(i64::try_from(range.start).ok()? - self.position as i64)
            .ok()?;
        let mut bytes = [0; N];
        self.file.read_exact(&mut bytes).ok()?;
        self.position = range.start + N as u64;
        Some(bytes)
    }

    fn next(&mut self, parent: &mut Range<u64>) -> Option<([u8; 4], Range<u64>)> {
        self.remaining = self.remaining.checked_sub(1)?;
        let header = self.bytes::<8>(parent)?;
        let mut start = parent.start + 8;
        let end = match u32::from_be_bytes(header[..4].try_into().ok()?) {
            0 => parent.end,
            1 => {
                let len = u64::from_be_bytes(self.bytes(&(start..parent.end))?);
                start += 8;
                parent.start.checked_add(len)?
            }
            len => parent.start.checked_add(u64::from(len))?,
        };
        if end < start || end > parent.end {
            return None;
        }
        parent.start = end;
        Some((header[4..].try_into().ok()?, start..end))
    }

    fn find(&mut self, mut parent: Range<u64>, id: &[u8; 4]) -> Option<Range<u64>> {
        loop {
            let (kind, body) = self.next(&mut parent)?;
            if &kind == id {
                return Some(body);
            }
        }
    }
}

fn mp4(file: BufReader<File>) -> Option<[u32; 2]> {
    let len = file.get_ref().metadata().ok()?.len();
    if len > i64::MAX as u64 {
        return None;
    }
    let mut boxes = Boxes {
        file,
        position: 0,
        remaining: 128,
    };
    let mut movie = boxes.find(0..len, b"moov")?;
    let mut size = None;
    while !movie.is_empty() {
        let (kind, track) = boxes.next(&mut movie)?;
        if &kind != b"trak" {
            continue;
        }
        let media = boxes.find(track, b"mdia")?;
        let handler = boxes.find(media.clone(), b"hdlr")?;
        if &boxes.bytes::<12>(&handler)?[8..] != b"vide" {
            continue;
        }
        if size.is_some() {
            return None;
        }
        let info = boxes.find(media, b"minf")?;
        let table = boxes.find(info, b"stbl")?;
        let description = boxes.find(table, b"stsd")?;
        let header = boxes.bytes::<8>(&description)?;
        if header != [0, 0, 0, 0, 0, 0, 0, 1] {
            return None;
        }
        let (codec, sample) = boxes.next(&mut (description.start + 8..description.end))?;
        if !matches!(
            &codec,
            b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01" | b"vp09" | b"mp4v"
        ) {
            return None;
        }
        let entry = boxes.bytes::<78>(&sample)?;
        size = Some([
            u16::from_be_bytes([entry[24], entry[25]]).into(),
            u16::from_be_bytes([entry[26], entry[27]]).into(),
        ]);
    }
    size
}

#[cfg(test)]
#[path = "video_header_tests.rs"]
mod tests;

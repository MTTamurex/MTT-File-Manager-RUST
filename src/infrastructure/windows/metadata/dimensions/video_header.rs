//! Bounded reads of container headers. Ambiguous tracks, unsupported versions
//! and truncated metadata fall through to the existing Windows handlers.
use super::{valid, Dimensions, Size};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) fn read(path: &Path, size: Size) -> Option<Dimensions> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let open = || Some(BufReader::with_capacity(32 * 1024, File::open(path).ok()?));
    let info = match ext.as_str() {
        "avi" => avi(open()?.fill_buf().ok()?)?,
        "mkv" | "webm" => {
            let mut input = open()?;
            let frame = matroska(input.fill_buf().ok()?);
            if size == Size::Display && ext == "mkv" {
                let deadline = Instant::now() + Duration::from_millis(250);
                if let Some(cover) = mtt_mpv_thumbnail::embedded_cover_header(input, deadline)
                    .and_then(|bytes| imagesize::blob_size(&bytes).ok())
                {
                    return Some(Dimensions {
                        encoded: frame.and_then(|track| track.encoded),
                        display: Some(valid([
                            cover.width.try_into().ok()?,
                            cover.height.try_into().ok()?,
                        ])?),
                    });
                }
            }
            frame?
        }
        "mp4" | "mov" | "m4v" => mp4(open()?, size)?,
        "mpg" | "mpeg" | "m2v" => mpeg(open()?.fill_buf().ok()?)?,
        _ => return None,
    };
    info.get(size)?;
    Some(info)
}

/// The MPEG sequence header packs two 12-bit dimensions into three bytes.
/// Inspect only the first buffer; a Windows property lookup for each MPG
/// can otherwise occupy all the readers during a scroll.
fn mpeg(bytes: &[u8]) -> Option<Dimensions> {
    const SEQUENCE: &[u8] = b"\0\0\x01\xb3";
    if !bytes.starts_with(b"\0\0\x01\xba") && !bytes.starts_with(SEQUENCE) {
        return None;
    }
    let start = bytes.windows(4).position(|code| code == SEQUENCE)? + 4;
    let data = bytes.get(start..)?;
    let header = data.get(..8)?;
    if header[6] & 0x20 == 0 || !(1..=8).contains(&(header[3] & 15)) {
        return None;
    }
    let dimensions = u32::from_be_bytes([0, header[0], header[1], header[2]]);
    let pixels = valid([dimensions >> 12, dimensions & 0xfff])?;
    let aspect = header[3] >> 4;
    // Skip optional intra and non-intra quantization matrices.
    let mut next = 8;
    if header[7] & 2 != 0 {
        next += 64;
    }
    if data.get(next - 1)? & 1 != 0 {
        next += 64;
    }
    let following = data.get(next..)?.strip_prefix(b"\0\0\x01")?;
    if *following.first()? != 0xb5 {
        // MPEG-1 codes other than 1 describe pixel shape, not display width.
        if !matches!(*following.first()?, 0 | 0xb2 | 0xb8) || !(1..=14).contains(&aspect) {
            return None;
        }
        return Some(Dimensions {
            encoded: Some(pixels),
            display: (aspect == 1).then_some(pixels),
        });
    }
    let extension = following.get(1..7)?;
    if extension[0] >> 4 != 1 || extension[3] & 1 == 0 {
        return None; // Not a sequence extension or missing the marker bit.
    }
    if extension[1] & 1 != 0 || extension[2] & 0xe0 != 0 {
        return None; // Dimensions exceeding 12 bits need the full decoder.
    }
    let display = match aspect {
        1 => pixels,
        2 => [4, 3],
        3 => [16, 9],
        4 => [221, 100],
        _ => return None,
    };
    Some(Dimensions {
        encoded: Some(pixels),
        display: Some(display),
    })
}

fn le32(bytes: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(start..start + 4)?.try_into().ok()?,
    ))
}

// AVI's video properties header stores the display aspect as two 16-bit
// integers. Anamorphic sources have a different ratio in the pixel header.
fn avi_display_aspect(mut stream: &[u8]) -> Option<[u32; 2]> {
    while !stream.is_empty() {
        let len = le32(stream, 4)? as usize;
        if stream.starts_with(b"vprp") {
            let aspect = le32(stream.get(8..)?.get(..len)?, 20)?;
            return valid([aspect >> 16, aspect & 0xffff]);
        }
        stream = stream.get(8 + len + (len & 1)..)?;
    }
    None
}

fn avi(bytes: &[u8]) -> Option<Dimensions> {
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
    let mut display = None;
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
                display = avi_display_aspect(&chunk[4..]);
            }
        }
        chunks = chunks.get(8 + len + (len & 1)..)?;
    }
    if !video || streams != le32(bytes, 56)? {
        return None;
    }
    let [w, h] = [le32(bytes, 64)?, le32(bytes, 68)?];
    let display = match display {
        Some([x, y]) if u64::from(x) * u64::from(h) != u64::from(y) * u64::from(w) => [x, y],
        _ => [w, h],
    };
    Some(Dimensions {
        encoded: valid([w, h]),
        display: valid(display),
    })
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

fn matroska(mut bytes: &[u8]) -> Option<Dimensions> {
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
            let pixels = [number(video, 0xb0)?, number(video, 0xba)?];
            size = Some(Dimensions {
                encoded: valid(pixels),
                display: valid([
                    number(video, 0x54b0).unwrap_or(pixels[0]),
                    number(video, 0x54ba).unwrap_or(pixels[1]),
                ]),
            });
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

    /// The MP4 track header stores a 3x3 transform followed by the display
    /// width and height in 16.16 fixed point. A quarter turn swaps the axes.
    fn display_size(&mut self, track: Range<u64>) -> Option<[u32; 2]> {
        let header = self.find(track, b"tkhd")?;
        let offset = match self.bytes::<1>(&header)?[0] {
            0 => 40,
            1 => 52,
            _ => return None,
        };
        let bytes = self.bytes::<44>(&(header.start + offset..header.end))?;
        let words = bytes.as_chunks::<4>().0;
        let [a, b, c, d] = [0, 1, 3, 4].map(|i| i32::from_be_bytes(words[i]));
        let mut size = [9, 10].map(|i| u32::from_be_bytes(words[i]) >> 16);
        if a == 0 && d == 0 && b != 0 && c != 0 {
            size.swap(0, 1);
        }
        valid(size)
    }

    fn sample_size(&mut self, media: Range<u64>) -> Option<[u32; 2]> {
        let info = self.find(media, b"minf")?;
        let table = self.find(info, b"stbl")?;
        let description = self.find(table, b"stsd")?;
        let header = self.bytes::<8>(&description)?;
        if header != [0, 0, 0, 0, 0, 0, 0, 1] {
            return None;
        }
        let (codec, sample) = self.next(&mut (description.start + 8..description.end))?;
        if !matches!(
            &codec,
            b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01" | b"vp09" | b"mp4v"
        ) {
            return None;
        }
        let entry = self.bytes::<78>(&sample)?;
        valid([
            u16::from_be_bytes([entry[24], entry[25]]).into(),
            u16::from_be_bytes([entry[26], entry[27]]).into(),
        ])
    }
}

fn mp4(file: BufReader<File>, requested: Size) -> Option<Dimensions> {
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
        let media = boxes.find(track.clone(), b"mdia")?;
        let handler = boxes.find(media.clone(), b"hdlr")?;
        if &boxes.bytes::<12>(&handler)?[8..] != b"vide" {
            continue;
        }
        if size.is_some() {
            return None;
        }
        let display = (requested == Size::Display)
            .then(|| boxes.display_size(track))
            .flatten();
        let encoded = boxes.sample_size(media);
        size = Some(Dimensions {
            encoded,
            display: display.or(encoded),
        });
    }
    size
}

#[cfg(test)]
#[path = "video_header_tests.rs"]
mod tests;

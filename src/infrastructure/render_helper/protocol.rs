//! Both directions use a fixed header. Validate dimensions, page count and
//! the exact byte length against the original request before allocating.
use crate::domain::thumbnail::is_valid_rgba_buffer;
use crate::image_viewer::loader::svg;
use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"MTTRND01";
const PDF: u32 = 1;
const SVG_PANEL: u32 = 2;
const SVG_VIEWER: u32 = 3;

#[derive(Clone, Copy, Debug)]
pub(super) enum Operation {
    Pdf { page: u32, width: u32 },
    Svg { panel: bool, side: u32 },
}

pub(super) struct Request {
    pub operation: Operation,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct Frame {
    pub width: u32,
    pub height: u32,
    pub pages: u32,
    pub rgba: Vec<u8>,
}

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid render message")
}

impl Operation {
    fn check_input(self, len: usize) -> io::Result<()> {
        let valid = match self {
            Self::Pdf { page, width } => {
                page < u16::MAX as u32
                    && (64..=1200).contains(&width)
                    && len.is_multiple_of(2)
                    && len <= 32767 * 2
            }
            Self::Svg { panel, side } => svg::valid_input(panel, side, len),
        };
        if len == 0 || !valid {
            return Err(invalid());
        }
        Ok(())
    }

    fn check_output(self, width: u32, height: u32, pages: u32, len: usize) -> io::Result<()> {
        let side = match self {
            Self::Pdf {
                page,
                width: requested,
            } if page < pages && pages <= u16::MAX as u32 && width <= requested => requested * 2,
            Self::Svg { side, .. } if pages == 0 => side,
            _ => return Err(invalid()),
        };
        if !is_valid_rgba_buffer(width, height, side, len) {
            return Err(invalid());
        }
        Ok(())
    }
}

fn write_packet(out: &mut impl Write, id: u64, fields: [u32; 3], data: &[u8]) -> io::Result<()> {
    let mut header = [0; 32];
    header[..8].copy_from_slice(MAGIC);
    header[8..16].copy_from_slice(&id.to_le_bytes());
    for (word, field) in header[16..28].as_chunks_mut::<4>().0.iter_mut().zip(fields) {
        *word = field.to_le_bytes();
    }
    header[28..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out.write_all(&header)?;
    out.write_all(data)?;
    out.flush()
}

fn read_header(input: &mut impl Read, id: u64) -> io::Result<Option<[u32; 4]>> {
    let mut header = [0; 32];
    if input.read(&mut header[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut header[1..])?;
    if &header[..8] != MAGIC || header[8..16] != id.to_le_bytes() {
        return Err(invalid());
    }
    let mut fields = [0; 4];
    for (field, word) in fields.iter_mut().zip(header[16..].as_chunks::<4>().0) {
        *field = u32::from_le_bytes(*word);
    }
    Ok(Some(fields))
}

pub(super) fn write_request(out: &mut impl Write, id: u64, request: Request) -> io::Result<()> {
    request.operation.check_input(request.data.len())?;
    let fields = match request.operation {
        Operation::Pdf { page, width } => [PDF, page, width],
        Operation::Svg { panel, side } => [if panel { SVG_PANEL } else { SVG_VIEWER }, 0, side],
    };
    write_packet(out, id, fields, &request.data)
}

pub(super) fn read_request(input: &mut impl Read, id: u64) -> io::Result<Option<Request>> {
    let Some([kind, page, side, len]) = read_header(input, id)? else {
        return Ok(None);
    };
    let operation = match kind {
        PDF => Operation::Pdf { page, width: side },
        SVG_PANEL | SVG_VIEWER if page == 0 => Operation::Svg {
            panel: kind == SVG_PANEL,
            side,
        },
        _ => return Err(invalid()),
    };
    operation.check_input(len as usize)?;
    let mut data = vec![0; len as usize];
    input.read_exact(&mut data)?;
    Ok(Some(Request { operation, data }))
}

pub(super) fn write_frame(
    out: &mut impl Write,
    id: u64,
    operation: Operation,
    frame: Frame,
) -> io::Result<()> {
    let Frame {
        width,
        height,
        pages,
        rgba,
    } = frame;
    operation.check_output(width, height, pages, rgba.len())?;
    write_packet(out, id, [width, height, pages], &rgba)
}

pub(super) fn read_frame(
    input: &mut impl Read,
    id: u64,
    operation: Operation,
) -> io::Result<Frame> {
    let [width, height, pages, len] = read_header(input, id)?.ok_or_else(invalid)?;
    operation.check_output(width, height, pages, len as usize)?;
    let mut rgba = vec![0; len as usize];
    input.read_exact(&mut rgba)?;
    Ok(Frame {
        width,
        height,
        pages,
        rgba,
    })
}

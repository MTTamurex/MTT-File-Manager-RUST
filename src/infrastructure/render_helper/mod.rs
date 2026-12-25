//! Supervised rendering for PDF previews and SVG documents. Built-in icons
//! and the standalone PDF viewer have separate rendering paths.
mod process;
mod protocol;
#[cfg(test)]
mod tests;

use crate::image_viewer::loader::svg;
use crate::pdf_viewer;
use process::Renderer;
use protocol::{Frame, Operation, Request};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::time::Duration;

pub const HELPER_FLAG: &str = "--internal-render-helper";
const SVG_TIMEOUT: Duration = Duration::from_secs(10);
const PDF_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn pdf_preview(
    path: &Path,
    page_index: usize,
    width: u32,
) -> io::Result<pdf_viewer::PdfPreviewPage> {
    static PDF: Renderer = Renderer::new();
    let page = u32::try_from(page_index).map_err(|_| protocol::invalid())?;
    let request = Request {
        operation: Operation::Pdf {
            page,
            width: width.clamp(64, 1200),
        },
        data: path
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect(),
    };
    let frame = PDF.render(request, PDF_TIMEOUT)?;
    Ok(pdf_viewer::PdfPreviewPage {
        width: frame.width,
        height: frame.height,
        pixels: frame.rgba,
        page_index,
        page_count: frame.pages as usize,
    })
}

pub(crate) fn svg_frame(
    data: Vec<u8>,
    target: svg::Target,
    max_side: Option<u32>,
) -> io::Result<crate::image_viewer::loader::DecodedFrame> {
    // A slow prefetch must not block interactive opens or panel navigation.
    static PANEL: Renderer = Renderer::new();
    static INTERACTIVE: Renderer = Renderer::new();
    static BACKGROUND: Renderer = Renderer::new();
    let renderer = match target {
        svg::Target::Panel => &PANEL,
        svg::Target::Interactive => &INTERACTIVE,
        svg::Target::Background => &BACKGROUND,
    };
    let operation = Operation::Svg {
        panel: matches!(target, svg::Target::Panel),
        side: target.side(max_side),
    };
    let frame = renderer
        .render(Request { operation, data }, SVG_TIMEOUT)
        .map_err(|error| {
            // The viewer and conversion worker display this message directly.
            let message = if error.kind() == io::ErrorKind::TimedOut {
                rust_i18n::t!("imageviewer.svg_timeout")
            } else {
                rust_i18n::t!("imageviewer.svg_render_failed")
            };
            io::Error::new(error.kind(), message.into_owned())
        })?;
    Ok(crate::image_viewer::loader::DecodedFrame {
        width: frame.width,
        height: frame.height,
        original_width: frame.width,
        original_height: frame.height,
        rgba: frame.rgba,
    })
}

fn render(request: Request) -> io::Result<Frame> {
    match request.operation {
        Operation::Pdf { page, width } => {
            let units: Vec<_> = request
                .data
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            let path = OsString::from_wide(&units);
            let path = Path::new(&path);
            if !path.is_absolute() {
                return Err(protocol::invalid());
            }
            let result = pdf_viewer::render_in_helper(path, page as usize, width)
                .map_err(|_| protocol::invalid())?;
            Ok(Frame {
                width: result.width,
                height: result.height,
                pages: result.page_count as u32,
                rgba: result.pixels,
            })
        }
        Operation::Svg { panel, side } => {
            let image = svg::render_in_helper(&request.data, panel, side)?;
            Ok(Frame {
                width: image.width,
                height: image.height,
                pages: 0,
                rgba: image.rgba,
            })
        }
    }
}

fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    // No document parsing or PDFium loading before the parent assigns the job.
    for id in 1..=u64::MAX {
        let Some(request) = protocol::read_request(input, id)? else {
            return Ok(());
        };
        let operation = request.operation;
        let frame = render(request)?;
        protocol::write_frame(output, id, operation, frame)?;
    }
    Ok(())
}

pub fn run_helper() -> i32 {
    use windows::Win32::System::Diagnostics::Debug::{
        SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
    };
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    // On failure close the pipe. No paths, native diagnostics or log output.
    i32::from(serve(&mut io::stdin().lock(), &mut io::stdout().lock()).is_err())
}

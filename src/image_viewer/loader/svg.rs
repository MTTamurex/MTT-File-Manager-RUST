//! SVG input policy shared by the details panel, viewer, prefetch and export.
use std::io::{self, Cursor, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::{open_image_file, DecodePriority, DecodedFrame};

#[derive(Clone, Copy)]
struct Limits {
    bytes: u64,
    side: u32,
    gzip: bool,
}

const PANEL: Limits = Limits {
    bytes: 4 << 20,
    side: 2048,
    gzip: false,
};
const VIEWER: Limits = Limits {
    bytes: 50 << 20,
    side: 4096,
    gzip: true,
};
const GZIP: &[u8] = &[0x1f, 0x8b];

fn input_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "SVG input exceeds policy")
}

fn read_limited(reader: impl Read, size: u64, limit: u64) -> io::Result<Vec<u8>> {
    if size > limit {
        return Err(input_error());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(input_error());
    }
    Ok(bytes)
}

fn read_svg(path: &Path, priority: DecodePriority, limits: Limits) -> io::Result<Vec<u8>> {
    let file = open_image_file(path, priority)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(input_error());
    }
    read_limited(file, meta.len(), limits.bytes)
}

fn expand(bytes: &[u8], limits: Limits) -> io::Result<Vec<u8>> {
    if !limits.gzip {
        return Err(input_error());
    }
    // Never pass compressed bytes back to usvg's unbounded inflater.
    let decoded = read_limited(flate2::read::GzDecoder::new(bytes), 0, limits.bytes)?;
    if decoded.starts_with(GZIP) {
        return Err(input_error());
    }
    Ok(decoded)
}

fn charge(remaining: &AtomicU64, amount: u64) -> Option<()> {
    remaining
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            n.checked_sub(amount)
        })
        .ok()
        .map(|_| ())
}

fn options(limits: Limits) -> usvg::Options<'static> {
    let mut options = usvg::Options::default();
    // Even checking existence can contact a UNC server. Local # references
    // are resolved inside the SVG tree, without this callback.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let default_data = usvg::ImageHrefResolver::default_data_resolver();
    let max_pixels = u64::from(limits.side).pow(2);
    let remaining_pixels = AtomicU64::new(4 * max_pixels);
    let remaining_bytes = AtomicU64::new(limits.bytes);
    options.image_href_resolver.resolve_data = Box::new(move |mime, data, options| {
        let data = if data.starts_with(GZIP) {
            let budget = Limits {
                bytes: remaining_bytes.load(Ordering::Relaxed),
                ..limits
            };
            Arc::new(expand(&data, budget).ok()?)
        } else {
            data
        };
        charge(&remaining_bytes, data.len() as u64)?;
        // Check the actual format before resvg allocates an embedded surface.
        // usvg disables both image resolvers inside nested SVG images.
        if let Ok(format) = image::guess_format(&data) {
            let reader = image::ImageReader::with_format(Cursor::new(data.as_slice()), format);
            let (width, height) = reader.into_dimensions().ok()?;
            let count = u64::from(width) * u64::from(height);
            if count > max_pixels {
                return None;
            }
            charge(&remaining_pixels, count)?;
        } else if !matches!(mime, "image/svg+xml" | "text/plain") {
            return None;
        }
        default_data(mime, data, options)
    });
    options
}

pub(crate) fn decode_svg_preview(path: &Path) -> io::Result<DecodedFrame> {
    let bytes = read_svg(path, DecodePriority::Background, PANEL)?;
    render(&bytes, PANEL, None)
}

pub(super) fn decode_svg_frame(
    path: &Path,
    max_side: Option<u32>,
    priority: DecodePriority,
) -> io::Result<DecodedFrame> {
    let bytes = read_svg(path, priority, VIEWER)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("svg-render".into())
        .spawn(move || {
            let _ = tx.send(decode_svg_bytes(&bytes, max_side));
        })?;
    // This only bounds the caller's wait. Memory limits also apply in the worker.
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "SVG rasterization timed out (10s limit)",
        )
    })?
}

pub(super) fn decode_svg_bytes(bytes: &[u8], max_side: Option<u32>) -> io::Result<DecodedFrame> {
    render(bytes, VIEWER, max_side)
}

fn render(bytes: &[u8], limits: Limits, max_side: Option<u32>) -> io::Result<DecodedFrame> {
    if bytes.len() as u64 > limits.bytes {
        return Err(input_error());
    }
    let expanded;
    let bytes = if bytes.starts_with(GZIP) {
        expanded = expand(bytes, limits)?;
        expanded.as_slice()
    } else {
        bytes
    };
    let tree = usvg::Tree::from_data(bytes, &options(limits))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
    let size = tree.size();
    let base_width = size.width().max(1.0);
    let base_height = size.height().max(1.0);
    let side = max_side
        .filter(|&side| side > 0)
        .unwrap_or(limits.side)
        .min(limits.side);
    let scale = (side as f32 / base_width.max(base_height)).min(1.0);
    let width = (base_width * scale).round().max(1.0) as u32;
    let height = (base_height * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| io::Error::other("failed to allocate SVG render surface"))?;
    let transform =
        tiny_skia::Transform::from_scale(width as f32 / base_width, height as f32 / base_height);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Reuse the surface instead of allocating a second full RGBA frame.
    let mut rgba = pixmap.take();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255) / u32::from(alpha)).min(255) as u8;
            }
        }
    }
    Ok(DecodedFrame {
        width,
        height,
        original_width: width,
        original_height: height,
        rgba,
    })
}

#[cfg(test)]
mod tests;

//! Decode once, including orientation, and prepare progressively softer
//! textures. Moving either slider must not read the file or run a blur.
use eframe::egui::{Color32, ColorImage};
use image::{imageops, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::fs::File;
use std::io::{BufReader, Read};
use std::sync::Arc;

const MAX_FILE_BYTES: u64 = 64 << 20;
const MAX_DECODE_BYTES: u64 = 128 << 20;
const MAX_DIMENSION: u32 = 16_384;
const MAX_TEXTURE_SIDE: usize = 3072;
const PREVIEW_SIDE: u32 = 512;

pub(super) struct Decoded {
    pub sharp: ColorImage,
    pub preview: Arc<ColorImage>,
    pub blurred: Vec<Arc<ColorImage>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Unavailable,
    TooLarge,
}

impl From<image::ImageError> for Failure {
    fn from(error: image::ImageError) -> Self {
        match error {
            image::ImageError::Limits(_) => Self::TooLarge,
            _ => Self::Unavailable,
        }
    }
}

pub(super) fn load(path: &str, texture_limit: usize) -> Result<Decoded, Failure> {
    let file = File::open(path).map_err(|_| Failure::Unavailable)?;
    let meta = file.metadata().map_err(|_| Failure::Unavailable)?;
    if !meta.is_file() {
        return Err(Failure::Unavailable);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(Failure::TooLarge);
    }
    // Some decoders read to EOF. Keep the limit even if the file grows.
    let mut reader = ImageReader::new(BufReader::new(file.take(meta.len())))
        .with_guessed_format()
        .map_err(|_| Failure::Unavailable)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Bmp)
    ) {
        return Err(Failure::Unavailable);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(Failure::Unavailable);
    }
    if decoder.total_bytes() > MAX_DECODE_BYTES
        || u64::from(width) * u64::from(height) * 4 > MAX_DECODE_BYTES
    {
        return Err(Failure::TooLarge);
    }
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(prepare(image, texture_limit))
}

fn color_image(image: &RgbaImage) -> ColorImage {
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::from_rgba_premultiplied(size, image)
}

fn reduce(image: RgbaImage, side: u32) -> RgbaImage {
    if image.width().max(image.height()) <= side {
        return image;
    }
    DynamicImage::ImageRgba8(image)
        .thumbnail(side, side)
        .into_rgba8()
}

pub(super) fn prepare(image: DynamicImage, texture_limit: usize) -> Decoded {
    let alpha = image.color().has_alpha();
    let side = texture_limit.clamp(1, MAX_TEXTURE_SIDE) as u32;
    // Large JPEG files can be reduced before expanding RGB to RGBA.
    let mut rgba = if !alpha && image.width().max(image.height()) > side {
        image.thumbnail(side, side).into_rgba8()
    } else {
        image.into_rgba8()
    };
    if alpha {
        // Filter premultiplied pixels so invisible RGB in transparent PNGs
        // cannot bleed through the edges of the blurred image.
        for pixel in rgba.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            if a != 255 {
                pixel.0 = Color32::from_rgba_unmultiplied(r, g, b, a).to_array();
            }
        }
    }
    let mut rgba = reduce(rgba, side);
    let sharp = color_image(&rgba);
    rgba = reduce(rgba, PREVIEW_SIDE);
    // Only the small preview and blurred levels are kept on the CPU for GDI.
    let preview = Arc::new(color_image(&rgba));
    let mut blurred = Vec::new();
    for side in [PREVIEW_SIDE, 256, 128, 64, 32, 16, 8] {
        rgba = reduce(rgba, side);
        rgba = imageops::fast_blur(&rgba, 1.5);
        blurred.push(Arc::new(color_image(&rgba)));
    }
    Decoded {
        sharp,
        preview,
        blurred,
    }
}

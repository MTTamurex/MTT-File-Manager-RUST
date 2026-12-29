use fast_image_resize::{
    images::{Image, ImageRef},
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
};
use image::RgbaImage;

/// Resize straight RGBA in one pass, sampling only the rows that will be drawn.
/// A tall cover in a classic folder can extend far beyond the front flap.
pub(crate) fn resize_rgba(
    pixels: &[u8],
    [width, height]: [u32; 2],
    [scaled_w, scaled_h]: [u32; 2],
    max_height: u32,
) -> Option<RgbaImage> {
    let out_h = scaled_h.min(max_height);
    if width == 0 || height == 0 || scaled_w == 0 || out_h == 0 {
        return None;
    }
    let src = ImageRef::new(width, height, pixels, PixelType::U8x4).ok()?;
    let mut dst = Image::new(scaled_w, out_h, PixelType::U8x4);
    // Match the existing Catmull-Rom filter on independent RGBA channels.
    let mut options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .use_alpha(false);
    if out_h < scaled_h {
        let visible = f64::from(height) * f64::from(out_h) / f64::from(scaled_h);
        options = options.crop(0.0, 0.0, f64::from(width), visible);
    }
    Resizer::new().resize(&src, &mut dst, &options).ok()?;
    RgbaImage::from_raw(scaled_w, out_h, dst.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_clips_after_scaling_without_squeezing_the_cover() {
        let pixels = RgbaImage::from_fn(48, 192, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let full = resize_rgba(&pixels, [48, 192], [118, 472], 472).unwrap();
        let clipped = resize_rgba(&pixels, [48, 192], [118, 472], 44).unwrap();
        assert_eq!(clipped.dimensions(), (118, 44));
        assert_eq!(clipped.as_raw(), &full.as_raw()[..118 * 44 * 4]);
    }

    #[test]
    fn narrow_cover_only_allocates_the_visible_height() {
        let pixels = [20, 60, 100, 255].repeat(512);
        let preview = resize_rgba(&pixels, [1, 512], [472, 472 * 512], 174).unwrap();
        assert_eq!(preview.dimensions(), (472, 174));
        assert_eq!(preview.get_pixel(471, 173).0, [20, 60, 100, 255]);
    }
}

use super::{extract_to_size_with_original_size, is_wic_candidate};
use std::path::Path;

#[test]
fn wic_accepts_image_types_known_to_the_app() {
    for ext in ["avif", "AVIF", "heic", "HEIF", "raw", "jfif"] {
        let path = Path::new("image").with_extension(ext);
        assert!(is_wic_candidate(&path), "{ext}");
    }
}

#[test]
fn wic_follows_windows_image_associations() {
    // These associations depend on the codecs and applications installed.
    for ext in ["jxl", "jxr", "dng", "cr2", "nef", "arw"] {
        let path = Path::new("image").with_extension(ext);
        assert_eq!(
            is_wic_candidate(&path),
            crate::infrastructure::windows::is_image_extension(ext),
            "{ext}"
        );
    }
}

#[test]
fn wic_skips_non_images_and_paths_without_extensions() {
    for name in ["clip.mp4", "audio.mp3", "notes.txt", "file"] {
        assert!(!is_wic_candidate(Path::new(name)), "{name}");
    }
}

#[test]
fn wic_decodes_jfif_and_preserves_native_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.JFIF");
    image::RgbImage::from_pixel(64, 32, image::Rgb([240, 30, 10]))
        .save_with_format(&path, image::ImageFormat::Jpeg)
        .unwrap();

    let (pixels, w, h, original_w, original_h) =
        extract_to_size_with_original_size(&path, Some(16)).unwrap();
    assert_eq!((w, h, original_w, original_h), (16, 8, 64, 32));
    assert_eq!(pixels.len(), 16 * 8 * 4);
}

#[test]
#[ignore = "requires a Windows AVIF decoder (HEIF Image Extensions and AV1 Video Extension)"]
fn viewer_decodes_avif_with_windows_codec() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.AVIF");
    image::RgbImage::from_pixel(64, 32, image::Rgb([240, 30, 10]))
        .save(&path)
        .unwrap();

    let frame = crate::image_viewer::loader::decode_full_frame(&path).unwrap();
    assert_eq!((frame.width, frame.height), (64, 32));
    assert_eq!(frame.rgba.len(), 64 * 32 * 4);
    assert!(frame.rgba[0] > 200 && frame.rgba[2] < 50);

    let (_, w, h, original_w, original_h) =
        extract_to_size_with_original_size(&path, Some(16)).unwrap();
    assert_eq!((w, h, original_w, original_h), (16, 8, 64, 32));
}

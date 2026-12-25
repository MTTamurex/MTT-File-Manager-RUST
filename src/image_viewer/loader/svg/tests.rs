use super::*;
use crate::image_viewer::loader;
use base64::Engine;
use std::io::Write;

const DRAWING: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="3" height="1">
    <defs><rect id="shape" width="1" height="1" fill="red"/></defs>
    <use href="#shape"/><rect x="1" width="1" height="1" fill="blue" opacity="0.5"/>
</svg>"##;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba([255, 0, 0, 255]))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    writer.write_all(bytes).unwrap();
    writer.finish().unwrap()
}

#[test]
fn neither_resolver_consults_external_images() {
    for limits in [PANEL, VIEWER] {
        let options = options(limits);
        for target in [
            "image.png",
            r"C:\Folder\image.png",
            "file:///C:/Folder/image.png",
            "https://example.org/image.png",
            r"\\server\share\image.png",
        ] {
            assert!((options.image_href_resolver.resolve_string)(target, &options).is_none());
        }
    }
}

#[test]
fn preview_prefetch_and_export_keep_embedded_images_but_skip_external_ones() {
    let dir = tempfile::tempdir().unwrap();
    let external = dir.path().join("image.png");
    let path = dir.path().join("drawing.SVG");
    let bytes = png(1, 1);
    std::fs::write(&external, &bytes).unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let external = external.to_str().unwrap().replace('&', "&amp;");
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1">
            <image width="1" height="1" href="{external}"/>
            <image x="1" width="1" height="1" href="data:image/png;base64,{encoded}"/>
        </svg>"#
    );
    std::fs::write(&path, svg).unwrap();
    for frame in [
        decode_svg_preview(&path),
        loader::decode_full_frame(&path),
        loader::decode_preview_frame_with_priority(&path, 32, DecodePriority::Background),
        loader::decode_export_frame(&path),
    ] {
        assert_eq!(frame.unwrap().rgba, [0, 0, 0, 0, 255, 0, 0, 255]);
    }
}

#[test]
fn internal_references_alpha_and_standalone_gzip_are_preserved() {
    let compressed = gzip(DRAWING);
    let frame = decode_svg_bytes(&compressed, None).unwrap();
    assert_eq!(frame.rgba, render(DRAWING, PANEL, None).unwrap().rgba);
    assert_eq!(frame.rgba[..7], [255, 0, 0, 255, 0, 0, 255]);
    assert!((127..=128).contains(&frame.rgba[7]));
    assert_eq!(frame.rgba[8..], [0; 4]);
    assert!(render(&compressed, PANEL, None).is_err());
    let error = decode_svg_bytes(&gzip(&compressed), None).unwrap_err();
    assert_eq!(
        error.to_string(),
        rust_i18n::t!("imageviewer.svg_render_failed")
    );
    let small = Limits {
        bytes: DRAWING.len() as u64 - 1,
        ..VIEWER
    };
    assert!(compressed.len() < DRAWING.len() - 1);
    assert!(render(&compressed, small, None).is_err());
    assert!(render(DRAWING, small, None).is_err());
}

#[test]
fn file_size_and_actual_bytes_are_bounded_before_rendering() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(VIEWER.bytes + 1).unwrap();
    assert!(read_svg(file.path(), DecodePriority::Interactive, VIEWER).is_err());
    assert!(read_limited(io::empty(), u64::MAX, 4).is_err());
    let mut reader = Cursor::new(b"1234567");
    assert!(read_limited(&mut reader, 2, 4).is_err());
    assert_eq!(reader.position(), 5);
    assert_eq!(read_limited(&b"1234"[..], 4, 4).unwrap(), b"1234");
}

#[test]
fn embedded_images_obey_per_image_and_per_document_budgets() {
    let small = Limits { side: 2, ..VIEWER };
    let policy = options(small);
    let resolve = &policy.image_href_resolver.resolve_data;
    assert!(resolve("image/png", Arc::new(png(3, 2)), &policy).is_none());
    let valid = Arc::new(png(2, 2));
    for _ in 0..4 {
        assert!(resolve("image/png", valid.clone(), &policy).is_some());
    }
    assert!(resolve("image/png", valid, &policy).is_none());
    let policy = options(Limits {
        bytes: DRAWING.len() as u64,
        ..VIEWER
    });
    let resolve = &policy.image_href_resolver.resolve_data;
    let embedded = Arc::new(gzip(DRAWING));
    assert!(resolve("image/svg+xml", embedded.clone(), &policy).is_some());
    assert!(resolve("image/svg+xml", embedded, &policy).is_none());
}

#[test]
fn output_limit_is_independent_of_requested_size() {
    let drawing = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="2"/>"#;
    assert_eq!(render(drawing, PANEL, Some(u32::MAX)).unwrap().width, 2048);
    assert_eq!(decode_svg_bytes(drawing, Some(0)).unwrap().width, 4096);
    assert_eq!(decode_svg_bytes(drawing, Some(128)).unwrap().width, 128);
}

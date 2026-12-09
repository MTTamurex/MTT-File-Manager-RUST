//! Turns clipboard text or a picture into a new file in a folder.

use crate::infrastructure::windows_clipboard::content::Pasted;
use rust_i18n::t;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Names tried before giving up on finding a free one.
const MAX_NAME_ATTEMPTS: u32 = 1000;

/// Writes `pasted` into `folder` under a name of its kind and `stamp`
/// ("Pasted text 2026-01-02 03.04.05.txt"), numbered when that name is taken.
/// Nothing that exists is ever replaced.
pub fn create(folder: &Path, pasted: Pasted, stamp: &str) -> Result<PathBuf, String> {
    let (stem, extension, bytes) = match pasted {
        Pasted::Text(text) => (
            t!("operations.pasted_text", stamp = stamp),
            "txt",
            text.into_bytes(),
        ),
        Pasted::Png(bytes) => (t!("operations.pasted_image", stamp = stamp), "png", bytes),
        Pasted::Bitmap(bmp) => (
            t!("operations.pasted_image", stamp = stamp),
            "png",
            bitmap_to_png(&bmp)?,
        ),
    };
    write_new(folder, &stem, extension, &bytes)
}

fn bitmap_to_png(bmp: &[u8]) -> Result<Vec<u8>, String> {
    let picture = image::load_from_memory_with_format(bmp, image::ImageFormat::Bmp)
        .map_err(|error| t!("operations.error_paste_image", error = error).to_string())?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|error| t!("operations.error_paste_image", error = error).to_string())?;
    Ok(png.into_inner())
}

/// Creates the file with `create_new`, so a name taken between two attempts is
/// skipped instead of overwritten.
fn write_new(folder: &Path, stem: &str, extension: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    for n in 1..=MAX_NAME_ATTEMPTS {
        let name = if n == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({n}).{extension}")
        };
        let path = folder.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(t!("operations.error_paste_write", error = error).to_string());
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(t!("operations.error_paste_write", error = error).to_string()),
        }
    }
    Err(t!("operations.error_paste_name_limit").to_string())
}

/// The local date and time as it goes into a file name (no ':' allowed).
pub fn local_stamp() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}.{:02}.{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "2026-01-02 03.04.05";

    #[test]
    fn text_is_written_as_utf8_and_a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        let first = create(dir.path(), Pasted::Text("olá\r\nworld".into()), STAMP).unwrap();
        let second = create(dir.path(), Pasted::Text("again".into()), STAMP).unwrap();
        assert_eq!(first.extension().unwrap(), "txt");
        assert!(first.file_name().unwrap().to_string_lossy().contains(STAMP));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "olá\r\nworld");
        assert!(second
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(" (2).txt"));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "again");
    }

    #[test]
    fn a_png_is_kept_as_it_came() {
        let dir = tempfile::tempdir().unwrap();
        let png = encode(image::ImageFormat::Png);
        let path = create(dir.path(), Pasted::Png(png.clone()), STAMP).unwrap();
        assert_eq!(path.extension().unwrap(), "png");
        assert_eq!(std::fs::read(path).unwrap(), png);
    }

    #[test]
    fn a_bitmap_becomes_a_png_with_the_same_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = create(
            dir.path(),
            Pasted::Bitmap(encode(image::ImageFormat::Bmp)),
            STAMP,
        )
        .unwrap();
        assert_eq!(path.extension().unwrap(), "png");
        let picture = image::open(&path).unwrap().to_rgb8();
        assert_eq!(picture.dimensions(), (3, 2));
        assert_eq!(picture.get_pixel(2, 1).0, [200, 100, 50]);
    }

    #[test]
    fn a_broken_bitmap_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(create(
            dir.path(),
            Pasted::Bitmap(b"BM not a bitmap".to_vec()),
            STAMP
        )
        .is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    fn encode(format: image::ImageFormat) -> Vec<u8> {
        let mut picture = image::RgbImage::new(3, 2);
        picture.put_pixel(2, 1, image::Rgb([200, 100, 50]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(picture)
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }
}

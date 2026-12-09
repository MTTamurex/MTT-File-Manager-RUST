//! Text and pictures on the clipboard, for pasting them as new files.

use clipboard_win::{formats, Clipboard, Getter};

/// What the clipboard holds besides files.
#[derive(Debug, PartialEq, Eq)]
pub enum Pasted {
    Text(String),
    /// A picture already encoded as PNG by the program that copied it.
    Png(Vec<u8>),
    /// A picture as a BMP file (Windows makes one from any copied bitmap).
    Bitmap(Vec<u8>),
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn png_format() -> Option<u32> {
    clipboard_win::register_format("PNG").map(|id| id.get())
}

/// Whether the clipboard has text or a picture. Only asks which formats are
/// there: the clipboard is not opened and no data is rendered.
pub fn has_text_or_image() -> bool {
    clipboard_win::is_format_avail(formats::CF_UNICODETEXT)
        || clipboard_win::is_format_avail(formats::CF_BITMAP)
        || clipboard_win::is_format_avail(formats::CF_DIB)
        || png_format().is_some_and(clipboard_win::is_format_avail)
}

/// Text first: programs that copy text often add a picture of it too (a
/// spreadsheet's cells), while a copied picture rarely comes with text.
/// Can wait on the program that copied (delayed rendering): never call it on
/// the UI thread.
pub fn read() -> Result<Option<Pasted>, String> {
    let _clipboard = Clipboard::new_attempts(10)
        .map_err(|error| format!("Failed to open the clipboard: {error:?}"))?;
    if clipboard_win::is_format_avail(formats::CF_UNICODETEXT) {
        let mut text = String::new();
        if formats::Unicode.read_clipboard(&mut text).is_ok() {
            let text = text.trim_end_matches('\0').to_string();
            if !text.is_empty() {
                return Ok(Some(Pasted::Text(text)));
            }
        }
    }
    if let Some(png) = png_format().filter(|&id| clipboard_win::is_format_avail(id)) {
        let mut bytes = Vec::new();
        if formats::RawData(png).read_clipboard(&mut bytes).is_ok()
            && bytes.starts_with(PNG_SIGNATURE)
        {
            return Ok(Some(Pasted::Png(bytes)));
        }
    }
    if clipboard_win::is_format_avail(formats::CF_BITMAP) {
        let mut bytes = Vec::new();
        if formats::Bitmap.read_clipboard(&mut bytes).is_ok() && !bytes.is_empty() {
            return Ok(Some(Pasted::Bitmap(bytes)));
        }
    }
    Ok(None)
}

//! PDF page rendering and text extraction using Pdfium.

use crate::infrastructure::windows::command_prompt::system_directory;
use pdfium_render::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfTextBounds {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl PdfTextBounds {
    pub fn from_points(left: f32, right: f32, top: f32, bottom: f32) -> Self {
        Self {
            left: left.min(right),
            right: left.max(right),
            top: top.max(bottom),
            bottom: top.min(bottom),
        }
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.top - self.bottom
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && self.right > other.left
            && self.bottom < other.top
            && self.top > other.bottom
    }
}

#[derive(Clone, Debug)]
pub struct PdfTextSegment {
    pub bounds: PdfTextBounds,
}

/// Error returned when opening a PDF document.
#[derive(Debug)]
pub enum PdfOpenError {
    /// The document is password-protected and no (or wrong) password was provided.
    PasswordRequired,
    /// Any other failure (library load error, corrupt file, etc.).
    Other(String),
}

impl PdfOpenError {
    pub fn is_password_required(&self) -> bool {
        matches!(self, Self::PasswordRequired)
    }
}

impl std::fmt::Display for PdfOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PasswordRequired => write!(f, "PDF is password-protected"),
            Self::Other(s) => write!(f, "{s}"),
        }
    }
}

/// A rendered PDF page as raw RGBA pixels.
pub struct RenderedPage {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// A single page rendered for the details panel.
pub struct PdfPreviewPage {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub page_index: usize,
    pub page_count: usize,
}

/// The details panel never initializes PDFium in the file manager.
pub fn render_preview_page(
    path: &std::path::Path,
    page_index: usize,
    width: u32,
) -> Result<PdfPreviewPage, String> {
    // Leave filesystem access inside the supervised operation.
    super::validate_pdf_path_syntax(path)?;
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    crate::infrastructure::render_helper::pdf_preview(&path, page_index, width)
        .map_err(|error| error.to_string())
}

/// Check the exact file passed to PDFium, including on each password retry.
pub(super) fn open_document<'a>(
    pdfium: &'a Pdfium,
    path: &std::path::Path,
    password: Option<&str>,
) -> Result<PdfDocument<'a>, PdfOpenError> {
    // Avoid opening a known oversized file, then check the opened handle in
    // case the file changed between the metadata query and the open.
    super::validate_pdf_path(path).map_err(PdfOpenError::Other)?;
    let file = std::fs::File::open(path).map_err(|e| PdfOpenError::Other(e.to_string()))?;
    super::validate_pdf_metadata(path, file.metadata()).map_err(PdfOpenError::Other)?;
    pdfium
        .load_pdf_from_reader(file, password)
        .map_err(classify_open_error)
}

pub(crate) fn render_in_helper(
    path: &std::path::Path,
    page_index: usize,
    width: u32,
) -> Result<PdfPreviewPage, String> {
    let pdfium = pdfium()?;
    let document = open_document(&pdfium, path, None).map_err(|error| error.to_string())?;
    let page_count = usize::from(page_count(&document)?);
    if page_index >= page_count {
        return Err("PDF page is out of range".into());
    }

    let page = document
        .pages()
        .get(page_index as PdfPageIndex)
        .map_err(|error| error.to_string())?;
    let render_width = width.clamp(64, 1200) as Pixels;
    let bitmap = page
        .render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(render_width)
                .set_maximum_height(render_width * 2),
        )
        .map_err(|error| format!("PDF page render failed: {error}"))?;

    Ok(PdfPreviewPage {
        pixels: bitmap.as_rgba_bytes(),
        width: bitmap.width() as u32,
        height: bitmap.height() as u32,
        page_index,
        page_count,
    })
}

fn classify_open_error(error: PdfiumError) -> PdfOpenError {
    if matches!(
        error,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
    ) {
        PdfOpenError::PasswordRequired
    } else {
        PdfOpenError::Other(format!("LoadPdf: {error}"))
    }
}

// pdfium-render 0.9 widened the page count to a signed integer. Keep the
// existing limit for the panel, metadata arrays and full-document searches.
pub(super) fn page_count(document: &PdfDocument<'_>) -> Result<u16, String> {
    u16::try_from(document.pages().len()).map_err(|_| "Invalid PDF page count".into())
}

pub(super) fn pdfium() -> Result<parking_lot::MappedMutexGuard<'static, Pdfium>, String> {
    // Version 0.9 binds once per process. Retain the instance loaded by
    // absolute path and serialize document lifetimes, including password retries.
    static RUNTIME: parking_lot::Mutex<Option<Pdfium>> = parking_lot::Mutex::new(None);
    let mut runtime = RUNTIME.lock();
    if runtime.is_none() {
        *runtime = Some(load_runtime()?);
    }
    Ok(parking_lot::MutexGuard::map(runtime, |slot| {
        slot.as_mut().unwrap()
    }))
}

fn load_runtime() -> Result<Pdfium, String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let installed = exe.parent().map(std::path::Path::to_owned);
    let system = std::iter::once_with(system_directory).filter_map(Result::ok);
    for dir in installed
        .into_iter()
        .chain(system)
        .filter(|dir| dir.is_absolute())
    {
        let path = Pdfium::pdfium_platform_library_name_at_path(&dir);
        match Pdfium::bind_to_library(path) {
            Ok(bindings) => return Ok(Pdfium::new(bindings)),
            Err(PdfiumError::LoadLibraryError(_)) => continue,
            Err(err) => return Err(format!("Failed to load Pdfium: {err}")),
        }
    }
    Err("Failed to load pdfium.dll. Place a compatible Pdfium runtime next to the executable or install it system-wide.".into())
}

pub(super) fn pdfium_rect_to_bounds(rect: PdfRect) -> PdfTextBounds {
    PdfTextBounds::from_points(
        rect.left().value,
        rect.right().value,
        rect.top().value,
        rect.bottom().value,
    )
}

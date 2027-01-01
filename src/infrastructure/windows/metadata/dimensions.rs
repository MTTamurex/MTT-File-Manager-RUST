//! Original pixel dimensions for columns and Gallery. Only run on workers.
use super::property_keys::{PKEY_VIDEO_FRAMEHEIGHT, PKEY_VIDEO_FRAMEWIDTH};
use crate::domain::{file_entry::SyncStatus, list_columns::PropertyId};
use crate::infrastructure::{
    onedrive,
    windows::{
        column_properties::{PropertyReadError, PropertyReader},
        file_type::{get_perceived_type, get_perceived_type_fast, PerceivedType},
        media_foundation, mpeg_ts,
    },
};
use std::io::{BufRead, BufReader, Seek};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

mod video_header;

type ReadResult = Result<Option<Dimensions>, PropertyReadError>;

#[derive(Clone, Copy, PartialEq)]
enum Size {
    Encoded,
    Display,
}

/// A display aspect or a cover can be known even when the track's pixel
/// dimensions are unavailable. Only `encoded` belongs in the resolution cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dimensions {
    pub encoded: Option<[u32; 2]>,
    pub display: Option<[u32; 2]>,
}

impl Dimensions {
    fn pixels(size: [u32; 2]) -> Self {
        Self {
            encoded: Some(size),
            display: Some(size),
        }
    }

    fn get(self, requested: Size) -> Option<[u32; 2]> {
        match requested {
            Size::Encoded => self.encoded,
            Size::Display => self.display,
        }
    }
}

/// Share the same four readers for columns and visible Gallery files.
/// Keep blocking file access off the CPU pool for thumbnails and listings.
pub(crate) fn readers() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .thread_name(|i| format!("dimension-reader-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// The UI can exclude known non-media extensions without a registry lookup.
/// Unknown extensions still go to the worker for classification.
pub(crate) fn may_have_dimensions(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            !matches!(
                get_perceived_type_fast(ext),
                Some(PerceivedType::Audio | PerceivedType::Other)
            )
        })
}

fn valid(size: [u32; 2]) -> Option<[u32; 2]> {
    (!size.contains(&0)).then_some(size)
}

fn image_header(path: &Path) -> Option<[u32; 2]> {
    let mut reader = BufReader::new(std::fs::File::open(path).ok()?);
    let header = reader.fill_buf().ok()?;
    let format = image::guess_format(header)
        .ok()
        .or_else(|| image::ImageFormat::from_path(path).ok())?;
    if format == image::ImageFormat::Jpeg {
        // image's JPEG decoder reads the entire compressed file even for
        // into_dimensions(). Usually the frame marker is in the first buffer;
        // larger EXIF segments can be skipped with seeks on the same handle.
        if let Ok(size) =
            imagesize::blob_size(header).or_else(|_| imagesize::reader_size(&mut reader))
        {
            return valid([size.width.try_into().ok()?, size.height.try_into().ok()?]);
        }
        reader.rewind().ok()?;
    }
    let (width, height) = image::ImageReader::with_format(reader, format)
        .into_dimensions()
        .ok()?;
    valid([width, height])
}

fn shell_size(reader: &PropertyReader, video: bool) -> Option<[u32; 2]> {
    let [width, height] = if video {
        [PKEY_VIDEO_FRAMEWIDTH, PKEY_VIDEO_FRAMEHEIGHT].map(|key| PropertyId {
            fmtid: key.fmtid.to_u128(),
            pid: key.pid,
        })
    } else {
        // System.Image.HorizontalSize and System.Image.VerticalSize (propkey.h).
        [3, 4].map(|pid| PropertyId {
            fmtid: 0x6444048f_4c8b_11d1_8b70_080036b11a03,
            pid,
        })
    };
    valid([
        reader.read(width)?.as_u32()?,
        reader.read(height)?.as_u32()?,
    ])
}

fn drive_content_available(status: Option<SyncStatus>) -> Result<bool, PropertyReadError> {
    match status {
        Some(SyncStatus::Pinned | SyncStatus::LocallyAvailable) => Ok(true),
        Some(SyncStatus::CloudOnly | SyncStatus::Syncing | SyncStatus::None) => Ok(false),
        None => Err(PropertyReadError::Deferred),
    }
}

fn probe(path: &Path, video: bool, size: Size) -> ReadResult {
    // Search results and Miller ancestors may not have a sync badge. Check
    // attributes before the lock probe opens a handle, even outside known roots.
    if !onedrive::is_locally_available(path) {
        return Ok(None);
    }
    // These are file entries, so the directory exception in the generic
    // property reader would add a redundant filesystem query to every probe.
    if crate::infrastructure::windows::file_flags::is_file_unsafe_to_read(path) {
        return Err(PropertyReadError::Deferred);
    }
    if mpeg_ts::has_ts_extension(path) {
        // A .ts file can be TypeScript. Only confirmed transport streams need the helper.
        if !mpeg_ts::is_mpeg_ts_file(path) {
            return Ok(None);
        }
        let meta = super::extract_media_metadata(path);
        return Ok(meta
            .width
            .zip(meta.height)
            .and_then(|(w, h)| valid([w, h]))
            .map(Dimensions::pixels));
    }
    let header = if video {
        video_header::read(path, size)
    } else {
        image_header(path).map(Dimensions::pixels)
    };
    if let Some(size) = header {
        return Ok(Some(size));
    }
    let _com = super::utils::ComGuard::new().ok_or(PropertyReadError::Unavailable)?;
    match PropertyReader::open(path) {
        Ok(reader) => {
            if let Some(size) = shell_size(&reader, video) {
                return Ok(Some(Dimensions::pixels(size)));
            }
        }
        Err(PropertyReadError::Deferred) => return Err(PropertyReadError::Deferred),
        Err(PropertyReadError::Unavailable) => {}
    }
    Ok(if video {
        media_foundation::extract_video_metadata_mf(path)
            .and_then(|meta| valid([meta.width?, meta.height?]))
            .map(Dimensions::pixels)
    } else {
        None
    })
}

pub(crate) fn read(path: &Path) -> Result<Option<[u32; 2]>, PropertyReadError> {
    Ok(read_size(path, Size::Encoded)?.and_then(|info| info.encoded))
}

/// Gallery needs the shape of the displayed frame. File properties and
/// exports continue to use the original pixel dimensions.
pub(crate) fn read_for_gallery(path: &Path) -> Option<Dimensions> {
    read_size(path, Size::Display).ok().flatten()
}

fn read_size(path: &Path, size: Size) -> ReadResult {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return Ok(None);
    };
    let video = mpeg_ts::has_ts_extension(path)
        || match get_perceived_type(extension) {
            PerceivedType::Image => false,
            PerceivedType::Video => true,
            _ => return Ok(None),
        };
    // DriveFS does not expose Cloud Files attributes. A missing overlay cannot
    // establish that the data is local, even if GetFileAttributesW succeeds.
    let drive = onedrive::is_google_drive_sync_path(path);
    if drive && !drive_content_available(onedrive::google_drive_status_on_worker(path))? {
        return Ok(None);
    }
    if !video && !drive && !onedrive::is_cloud_sync_path(path) {
        return probe(path, false, size);
    }
    // A native video handler or cloud filter can block. Keep the same bounded
    // pool and deadline used for preview metadata, without reading codecs or tags.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let path = path.to_path_buf();
    if !onedrive::onedrive_io_pool_execute(move || {
        let _ = tx.send(probe(&path, video, size));
    }) {
        return Err(PropertyReadError::Deferred);
    }
    rx.recv_timeout(Duration::from_millis(super::METADATA_EXTRACTION_TIMEOUT_MS))
        .unwrap_or(Err(PropertyReadError::Deferred))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "local I/O benchmark for isolating filesystem and header costs"]
    fn dimension_probe_timings() {
        use rayon::prelude::*;
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<_> = (0..512)
            .map(|i| {
                let path = dir.path().join(format!("file{i}.png"));
                image::RgbImage::new(32, 16).save(&path).unwrap();
                path
            })
            .collect();
        for count in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(count)
                .build()
                .unwrap();
            let measure = |name: &str, action: fn(&Path) -> bool| {
                let start = Instant::now();
                assert!(pool.install(|| files.par_iter().all(|path| action(path))));
                eprintln!("{count} readers: {name} {:?}", start.elapsed());
            };
            measure("availability", onedrive::is_locally_available);
            measure("directory check", |p| !p.is_dir());
            measure("write safety", |p| {
                !crate::infrastructure::windows::file_flags::is_file_unsafe_to_read(p)
            });
            measure("header", |p| image_header(p) == Some([32, 16]));
            measure("combined", |p| read(p) == Ok(Some([32, 16])));
        }
    }

    #[test]
    fn jpeg_header_can_skip_a_large_metadata_segment_before_the_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&image::RgbImage::new(123, 67))
            .unwrap();
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1, 0x80, 0x00];
        bytes.resize(bytes.len() + 32_766, 0);
        bytes.extend_from_slice(&jpeg[2..]);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(image_header(&path), Some([123, 67]));
    }

    #[test]
    fn drive_dimensions_require_confirmation_before_opening_content() {
        assert_eq!(
            drive_content_available(None),
            Err(PropertyReadError::Deferred)
        );
        for status in [SyncStatus::None, SyncStatus::CloudOnly, SyncStatus::Syncing] {
            assert_eq!(drive_content_available(Some(status)), Ok(false));
        }
        for status in [SyncStatus::Pinned, SyncStatus::LocallyAvailable] {
            assert_eq!(drive_content_available(Some(status)), Ok(true));
        }
    }
}

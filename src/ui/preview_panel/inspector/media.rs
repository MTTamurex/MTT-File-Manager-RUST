//! Media metadata already read for the selected file, grouped as summary
//! tiles and Video, Audio, Track, Camera and Exposure sections.

use super::section::Blocks;
use super::style::field;
use super::summary::Tile;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::{
    approximate_bitrate, format_bitrate, format_media_duration, format_metadata_date,
    is_video_extension, MediaMetadata,
};
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

type Rows = Vec<(String, String)>;

fn push(rows: &mut Rows, key: &str, value: Option<String>) {
    if let Some(value) = value {
        rows.push((field(t!(key)), value));
    }
}

/// Duration and resolution, shown next to the file size.
pub(crate) fn summary_tiles(meta: Option<&MediaMetadata>) -> Vec<Tile> {
    let Some(meta) = meta else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if let Some(duration) = meta.duration_100ns {
        items.push(Tile::new(
            format_media_duration(duration),
            field(t!("file_info.duration")),
        ));
    }
    if let (Some(width), Some(height)) = (meta.width, meta.height) {
        items.push(Tile::new(
            format!("{width} × {height}"),
            t!("inspector.resolution").to_string(),
        ));
    }
    items
}

/// Media facts that belong with the file's general properties.
pub(crate) fn general_rows(meta: Option<&MediaMetadata>) -> Rows {
    let mut rows = Rows::new();
    let Some(meta) = meta else {
        return rows;
    };
    push(&mut rows, "file_info.format", meta.format.clone());
    push(&mut rows, "file_info.subject", meta.subject.clone());
    push(
        &mut rows,
        "file_info.bit_depth",
        meta.color_depth.map(|depth| format!("{depth} bits")),
    );
    rows
}

fn channels_text(channels: u32) -> String {
    let name = match channels {
        1 => t!("file_info.channel_mono").to_string(),
        2 => t!("file_info.channel_stereo").to_string(),
        6 => "5.1".to_string(),
        8 => "7.1".to_string(),
        _ => t!("file_info.channel_other").to_string(),
    };
    format!("{channels} ({name})")
}

/// Overall bitrate, estimated from size and duration when the file has none.
fn overall_bitrate(file: &FileEntry, meta: &MediaMetadata) -> Option<u32> {
    let mut bitrate = meta.bitrate;
    if bitrate.unwrap_or(0) == 0 {
        if let Some(duration) = meta.duration_100ns {
            bitrate = approximate_bitrate(file.size, duration);
        }
    }
    bitrate.filter(|&bps| bps > 0)
}

fn is_video(file: &FileEntry, meta: &MediaMetadata) -> bool {
    meta.video_codec.is_some()
        || meta.frame_rate.is_some()
        // The panel only passes TS metadata after confirming the signature.
        || crate::infrastructure::windows::mpeg_ts::has_ts_extension(&file.path)
        || file
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(is_video_extension)
}

fn video_rows(meta: &MediaMetadata, bitrate: Option<u32>) -> Rows {
    let mut rows = Rows::new();
    push(&mut rows, "inspector.codec", meta.video_codec.clone());
    push(
        &mut rows,
        "file_info.frame_rate",
        meta.frame_rate.map(|fps| format!("{fps:.2} fps")),
    );
    push(&mut rows, "file_info.bitrate", bitrate.map(format_bitrate));
    rows
}

fn audio_rows(meta: &MediaMetadata, overall: Option<u32>) -> Rows {
    let mut rows = Rows::new();
    push(&mut rows, "inspector.codec", meta.audio_codec.clone());
    match (meta.audio_bitrate, overall) {
        // An audio file's overall bitrate is its audio bitrate unless both
        // are known and differ.
        (Some(audio), Some(overall)) if audio != overall => {
            push(
                &mut rows,
                "file_info.audio_bitrate",
                Some(format_bitrate(audio)),
            );
            push(
                &mut rows,
                "file_info.bitrate",
                Some(format_bitrate(overall)),
            );
        }
        (Some(bitrate), _) | (None, Some(bitrate)) => {
            push(
                &mut rows,
                "file_info.bitrate",
                Some(format_bitrate(bitrate)),
            );
        }
        (None, None) => {}
    }
    push(
        &mut rows,
        "file_info.channels",
        meta.audio_channels.map(channels_text),
    );
    push(
        &mut rows,
        "file_info.sample_rate",
        meta.audio_sample_rate.map(|rate| format!("{rate} Hz")),
    );
    rows
}

fn track_rows(meta: &MediaMetadata) -> Rows {
    let mut rows = Rows::new();
    push(&mut rows, "file_info.track_title", meta.track_title.clone());
    push(&mut rows, "file_info.artist", meta.artist.clone());
    push(&mut rows, "file_info.album", meta.album.clone());
    push(&mut rows, "file_info.genre", meta.genre.clone());
    push(
        &mut rows,
        "file_info.year",
        meta.year.map(|year| year.to_string()),
    );
    rows
}

fn camera_rows(meta: &MediaMetadata) -> Rows {
    let mut rows = Rows::new();
    push(
        &mut rows,
        "file_info.camera_maker",
        meta.camera_maker.clone(),
    );
    push(
        &mut rows,
        "file_info.camera_model",
        meta.camera_model.clone(),
    );
    push(
        &mut rows,
        "file_info.capture_date",
        meta.date_taken.as_deref().map(format_metadata_date),
    );
    rows
}

fn exposure_rows(meta: &MediaMetadata) -> Rows {
    let mut rows = Rows::new();
    push(&mut rows, "file_info.fstop", meta.f_stop.clone());
    rows.extend(
        meta.exposure_time
            .clone()
            .map(|time| (t!("inspector.exposure_time").to_string(), time)),
    );
    push(
        &mut rows,
        "file_info.iso",
        meta.iso_speed.map(|iso| format!("ISO-{iso}")),
    );
    push(
        &mut rows,
        "file_info.focal_length",
        meta.focal_length.clone(),
    );
    push(&mut rows, "file_info.aperture", meta.max_aperture.clone());
    push(&mut rows, "file_info.metering", meta.metering_mode.clone());
    push(&mut rows, "file_info.flash", meta.flash_mode.clone());
    rows
}

/// Sections of the technical and descriptive metadata; empty ones are skipped.
pub(crate) fn sections(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    file: &FileEntry,
    meta: Option<&MediaMetadata>,
) {
    let Some(meta) = meta else {
        return;
    };
    let overall = overall_bitrate(file, meta);
    if is_video(file, meta) {
        blocks.rows(
            ui,
            SettingsIcon::Video,
            &t!("inspector.section_video"),
            &video_rows(meta, overall),
        );
        blocks.rows(
            ui,
            SettingsIcon::Audio,
            &t!("inspector.section_audio"),
            &audio_rows(meta, None),
        );
    } else {
        blocks.rows(
            ui,
            SettingsIcon::Audio,
            &t!("inspector.section_audio"),
            &audio_rows(meta, overall),
        );
    }
    blocks.rows(
        ui,
        SettingsIcon::Audio,
        &t!("inspector.section_track"),
        &track_rows(meta),
    );
    blocks.rows(
        ui,
        SettingsIcon::Image,
        &t!("inspector.section_camera"),
        &camera_rows(meta),
    );

    blocks.rows(
        ui,
        SettingsIcon::Sliders,
        &t!("inspector.section_exposure"),
        &exposure_rows(meta),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn photos_without_exif_get_no_camera_or_exposure_rows() {
        let meta = MediaMetadata {
            width: Some(640),
            height: Some(480),
            ..Default::default()
        };
        assert!(camera_rows(&meta).is_empty());
        assert!(exposure_rows(&meta).is_empty());
        assert_eq!(summary_tiles(Some(&meta)).len(), 1);
    }

    #[test]
    fn audio_files_keep_both_bitrates_only_when_they_differ() {
        let meta = MediaMetadata {
            audio_bitrate: Some(320_000),
            ..Default::default()
        };
        assert_eq!(audio_rows(&meta, Some(320_000)).len(), 1);
        assert_eq!(audio_rows(&meta, Some(330_000)).len(), 2);
        assert_eq!(audio_rows(&meta, None).len(), 1);
    }

    #[test]
    fn video_is_detected_from_its_video_stream() {
        let file = FileEntry::from_path(PathBuf::from("media.bin"), false);
        let video = MediaMetadata {
            video_codec: Some("H264".into()),
            ..Default::default()
        };
        assert!(is_video(&file, &video));
        assert!(!is_video(&file, &MediaMetadata::default()));
    }
}

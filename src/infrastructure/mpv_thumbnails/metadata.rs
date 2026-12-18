//! Only technical fields cross the helper pipe. Track titles, tags and paths stay out.
use crate::infrastructure::windows::MediaMetadata;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct StreamMetadata {
    pub duration_100ns: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<u32>,
    pub audio_sample_rate: Option<u32>,
    pub audio_bitrate: Option<u32>,
}

fn positive(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok().filter(|&n| n > 0)
}

fn duration_ticks(seconds: f64) -> Option<u64> {
    let ticks = (seconds * 10_000_000.0).round();
    (ticks > 0.0 && ticks < u64::MAX as f64).then_some(ticks as u64)
}

fn codec(track: &Value) -> Option<String> {
    let name = track["codec"].as_str()?.trim();
    Some(match name {
        "h264" => "H.264/AVC".into(),
        "hevc" => "H.265/HEVC".into(),
        "mpeg2video" => "MPEG-2".into(),
        "aac" | "aac_latm" => "AAC".into(),
        "ac3" => "AC-3".into(),
        "eac3" => "E-AC-3".into(),
        "" => return None,
        other if other.len() <= 64 => other.to_ascii_uppercase(),
        _ => return None,
    })
}

impl StreamMetadata {
    pub fn from_tracks(seconds: Option<f64>, tracks: &Value) -> Option<Self> {
        let tracks = tracks.as_array()?;
        let first = |kind: &str| {
            tracks
                .iter()
                .find(|t| t["type"] == kind && t["external"] != true && t["albumart"] != true)
        };
        let video = first("video")?;
        let audio = first("audio");
        Some(Self {
            duration_100ns: seconds
                .and_then(duration_ticks)
                .or_else(|| duration_ticks(video["demux-duration"].as_f64()?)),
            width: positive(&video["demux-w"]),
            height: positive(&video["demux-h"]),
            frame_rate: video["demux-fps"]
                .as_f64()
                .map(|fps| fps as f32)
                .filter(|fps| fps.is_finite() && *fps > 0.0),
            video_codec: codec(video),
            audio_codec: audio.and_then(codec),
            audio_channels: audio.and_then(|t| positive(&t["demux-channel-count"])),
            audio_sample_rate: audio.and_then(|t| positive(&t["demux-samplerate"])),
            audio_bitrate: audio.and_then(|t| positive(&t["demux-bitrate"])),
        })
    }
}

impl From<StreamMetadata> for MediaMetadata {
    fn from(info: StreamMetadata) -> Self {
        Self {
            format: Some("TS".into()),
            duration_100ns: info.duration_100ns,
            width: info.width,
            height: info.height,
            frame_rate: info.frame_rate,
            video_codec: info.video_codec,
            audio_codec: info.audio_codec,
            audio_channels: info.audio_channels,
            audio_sample_rate: info.audio_sample_rate,
            audio_bitrate: info.audio_bitrate,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_internal_tracks_and_converts_seconds_to_ticks() {
        let tracks = json!([
            {"type":"video", "albumart":true, "codec":"mjpeg"},
            {"type":"audio", "external":true, "codec":"mp3"},
            {"type":"audio", "codec":"aac", "demux-channel-count":2,
             "demux-samplerate":48000, "demux-bitrate":128000},
            {"type":"video", "codec":"h264", "demux-w":1280, "demux-h":720, "demux-fps":29.97}
        ]);
        let meta: MediaMetadata = StreamMetadata::from_tracks(Some(12.125), &tracks)
            .unwrap()
            .into();
        assert_eq!(meta.duration_100ns, Some(121_250_000));
        assert_eq!((meta.width, meta.height), (Some(1280), Some(720)));
        assert_eq!(meta.frame_rate, Some(29.97));
        assert_eq!(meta.video_codec.as_deref(), Some("H.264/AVC"));
        assert_eq!(meta.audio_codec.as_deref(), Some("AAC"));
        assert_eq!(meta.audio_channels, Some(2));
        assert_eq!(meta.audio_sample_rate, Some(48000));
        assert_eq!(meta.audio_bitrate, Some(128000));
    }

    #[test]
    fn preserves_resolution_when_timestamps_are_missing_or_invalid() {
        let tracks = json!([{"type":"video", "demux-w":640, "demux-h":360, "demux-fps":0}]);
        for duration in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            let info = StreamMetadata::from_tracks(duration, &tracks).unwrap();
            assert_eq!((info.width, info.height), (Some(640), Some(360)));
            assert!(info.duration_100ns.is_none());
            assert!(info.frame_rate.is_none());
            assert!(info.audio_codec.is_none());
        }
        assert!(StreamMetadata::from_tracks(None, &json!([{"type":"audio"}])).is_none());
    }

    #[test]
    fn video_timestamps_can_supply_a_missing_container_duration() {
        let tracks = json!([{"type":"video", "demux-duration":5.5}]);
        let info = StreamMetadata::from_tracks(None, &tracks).unwrap();
        assert_eq!(info.duration_100ns, Some(55_000_000));
    }
}

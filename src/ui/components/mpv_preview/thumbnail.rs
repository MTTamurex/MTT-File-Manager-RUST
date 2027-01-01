use super::MpvPreview;
use crate::infrastructure::windows::{is_video_extension, mpeg_ts::has_ts_extension};
use mtt_mpv_thumbnail::PlayerFrame;
use std::path::Path;
use std::sync::atomic::Ordering;

impl MpvPreview {
    fn showing_video(&self, path: &Path) -> bool {
        self.show_player
            && self.is_visible
            && self.is_docked()
            && self.path == path
            && self.loaded_path.as_deref() == Some(path)
            && self.first_frame_ready.load(Ordering::Acquire)
            && !self.file_load_gate.is_parked()
            // The same player can display an audio waveform. A .ts file can
            // only reach the player after the panel confirms MPEG-TS video.
            && (has_ts_extension(path)
                || path.extension().and_then(|e| e.to_str()).is_some_and(is_video_extension))
    }

    /// The tooltip uses the cached state; only a click queries the player.
    pub(crate) fn shows_paused_video(&self, path: &Path) -> bool {
        self.showing_video(path) && self.state.read().is_ok_and(|state| !state.is_playing)
    }

    /// `None` keeps automatic regeneration. An error must preserve the old
    /// thumbnail instead of silently choosing a different frame.
    pub(crate) fn request_thumbnail_frame(&self, path: &Path) -> Result<Option<PlayerFrame>, ()> {
        if !self.showing_video(path) {
            return Ok(None);
        }
        let player = self.mpv.as_ref().ok_or(())?;
        PlayerFrame::request_if_paused(player, path).map_err(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_ready_docked_video_for_the_selected_path_offers_a_frame() {
        let path = Path::new("clip.mp4");
        let mut preview = MpvPreview::new(path.into());
        preview.show_player = true;
        preview.loaded_path = Some(path.into());
        assert!(!preview.shows_paused_video(path));
        preview.first_frame_ready.store(true, Ordering::Release);
        assert!(preview.shows_paused_video(path));
        assert!(!preview.shows_paused_video(Path::new("other.mp4")));
        preview.state.write().unwrap().is_playing = true;
        assert!(!preview.shows_paused_video(path));
        preview.state.write().unwrap().is_playing = false;
        preview.detach();
        assert!(!preview.shows_paused_video(path));
        preview.dock();
        preview.begin_file_load();
        assert!(!preview.shows_paused_video(path));
    }

    #[test]
    fn paused_audio_keeps_automatic_regeneration() {
        let path = Path::new("audio.mp3");
        let mut preview = MpvPreview::new(path.into());
        preview.show_player = true;
        preview.loaded_path = Some(path.into());
        preview.first_frame_ready.store(true, Ordering::Release);
        assert!(matches!(preview.request_thumbnail_frame(path), Ok(None)));
    }
}

//! One screenshot on the embedded player. A separate client keeps the reply
//! (including the pixels omitted by libmpv2's Event) out of the playback loop.
use crate::{ffi::CommandReply, pixels};
use anyhow::{bail, ensure, Context, Result};
use image::RgbaImage;
use libmpv2_sys as sys;
use mpv::events::mpv_event_id as event;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::time::{Duration, Instant};

pub struct PlayerFrame(NonNull<sys::mpv_handle>);

// SAFETY: libmpv clients may move between threads. Only the consuming
// `receive` method reads this private client's event queue.
unsafe impl Send for PlayerFrame {}

impl Drop for PlayerFrame {
    fn drop(&mut self) {
        // SAFETY: releases just the client created by request, exactly once.
        unsafe { sys::mpv_destroy(self.0.as_ptr()) };
    }
}

impl PlayerFrame {
    /// Submit at click time, before a subsequent seek or resume can run.
    /// A playing video keeps the application's usual automatic selection.
    pub fn request_if_paused(player: &mpv::Mpv, path: &Path) -> Result<Option<Self>> {
        match player.get_property::<bool>("pause") {
            Ok(false) => return Ok(None),
            Ok(true) => {}
            Err(_) => bail!("Cannot check playback state"),
        }
        ensure!(
            player
                .get_property::<String>("path")
                .is_ok_and(|loaded| Path::new(&loaded) == path)
                && player.get_property::<bool>("seeking") == Ok(false)
                && player.get_property::<i64>("vid").is_ok_and(|id| id > 0),
            "Selected video frame is unavailable"
        );
        // SAFETY: player owns a live handle. A null name lets mpv pick one.
        let handle = unsafe { sys::mpv_create_client(player.ctx.as_ptr(), ptr::null()) };
        let client = Self(NonNull::new(handle).context("Cannot create screenshot client")?);
        // `video` omits subtitles, OSD, and window decorations.
        let mut args = [c"screenshot-raw".as_ptr(), c"video".as_ptr(), ptr::null()];
        // SAFETY: mpv copies the null-terminated arguments before returning.
        let status = unsafe { sys::mpv_command_async(handle, 1, args.as_mut_ptr()) };
        ensure!(status >= 0, "Screenshot request failed: {status}");
        Ok(Some(client))
    }

    /// Wait and resize off the UI thread. The reply belongs to the client
    /// until the next wait or destruction; only owned pixels leave this method.
    pub fn receive(self, max_side: u32, timeout: Duration) -> Result<RgbaImage> {
        ensure!((1..=4096).contains(&max_side), "Invalid thumbnail size");
        let start = Instant::now();
        loop {
            let left = timeout.saturating_sub(start.elapsed());
            ensure!(!left.is_zero(), "Screenshot timed out");
            // SAFETY: this client has a single reader and is alive throughout.
            let reply =
                unsafe { sys::mpv_wait_event(self.0.as_ptr(), left.as_secs_f64()).as_ref() }
                    .context("Missing screenshot event")?;
            match reply.event_id {
                event::CommandReply if reply.reply_userdata == 1 => {
                    ensure!(reply.error >= 0, "Screenshot failed: {}", reply.error);
                    // SAFETY: a successful command reply carries mpv_event_command
                    // in the same client.h layout as our extractor's CommandReply.
                    let command = unsafe { reply.data.cast::<CommandReply>().as_ref() }
                        .context("Missing screenshot reply")?;
                    return Ok(pixels::screenshot(&command.result, max_side)?.image);
                }
                event::None
                | event::Shutdown
                | event::QueueOverflow
                | event::EndFile
                | event::StartFile
                | event::Seek => bail!("Screenshot interrupted"),
                _ => {}
            }
        }
    }
}

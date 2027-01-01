//! Run software-only thumbnail sessions in an isolated process. The optional
//! player integration only reads an already displayed frame from a live player.
mod attachment;
mod capture;
mod cover;
mod cover_recovery;
#[cfg(test)]
mod cover_tests;
mod extract;
mod ffi;
#[cfg(test)]
mod native_tests;
mod node;
mod pixels;
#[cfg(feature = "player")]
mod player;
mod quality;
mod selection;

pub use attachment::embedded_cover_header;
pub use capture::Session;
pub use extract::Capture;
pub use ffi::Api;
#[cfg(feature = "player")]
pub use player::PlayerFrame;

//! Dedicated, software-only libmpv thumbnail sessions. Run in an isolated process:
//! native calls may block or crash; this crate is not a crash/security sandbox.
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
mod quality;
mod selection;

pub use attachment::embedded_cover_header;
pub use capture::Session;
pub use extract::Capture;
pub use ffi::Api;

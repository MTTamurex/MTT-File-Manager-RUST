mod chrome;
mod page_input;
mod search;
mod thumbnails;
pub(crate) mod virtual_layout;

pub(crate) use chrome::*;
pub(crate) use page_input::PageInput;
pub(crate) use search::*;
pub(crate) use thumbnails::*;

pub(crate) const MIN_ZOOM: f32 = 0.1;
pub(crate) const MAX_ZOOM: f32 = 5.0;
pub(crate) const ZOOM_STEP: f32 = 1.25;

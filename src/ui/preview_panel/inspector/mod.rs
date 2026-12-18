//! Property inspector of the details panel: shared building blocks (header,
//! preview frame, sections, summary, capacity, hash) and the body of each
//! kind of item built from them.

pub(crate) mod capacity;
pub(crate) mod computer;
pub(crate) mod drive;
pub(crate) mod file;
pub(crate) mod folder;
pub(crate) mod hash;
pub(crate) mod header;
pub(crate) mod link;
pub(crate) mod media;
pub(crate) mod multi;
pub(crate) mod preview_frame;
pub(crate) mod section;
pub(crate) mod style;
pub(crate) mod summary;

/// Live size lookup of a file that may still be growing.
pub(crate) struct LiveSize<'a> {
    pub cache: &'a mut crate::app::live_file_size::LiveFileSizeCache,
    pub loading: &'a mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    pub sender: &'a std::sync::mpsc::Sender<crate::app::live_file_size::LiveFileSizeRequest>,
}

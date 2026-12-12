// Background workers for async operations

pub mod archive_compression_worker;
pub mod archive_extraction_worker;
pub(crate) mod everything_window_worker;
pub mod file_operation_worker;
pub mod folder_preview_worker;
pub mod global_search_worker;
pub mod idle_warmup;
pub mod image_conversion_worker;
pub mod prefetch_worker;
pub mod subtree_search_worker;
pub mod tagged_results_worker;
pub mod thumbnail;

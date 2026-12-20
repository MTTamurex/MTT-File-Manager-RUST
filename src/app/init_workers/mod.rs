mod background_jobs;
mod batch_size_cancellation;
pub(crate) mod consistency_probe_worker;
mod cover_worker;
mod filesystem_workers;
pub(crate) mod folder_load_pool;
mod folder_size_batch;
mod folder_size_diagnostics;
mod folder_size_indexing;
mod folder_size_service;
mod metadata_worker;
mod pipeline_workers;
mod visual_workers;

pub(crate) use background_jobs::stop_gc_worker;
pub(super) use background_jobs::{
    spawn_file_icon_cache_gc_worker, spawn_incremental_gc_worker,
    spawn_organizer_history_retention_worker,
};
pub(super) use consistency_probe_worker::spawn_consistency_probe_worker;
pub(super) use cover_worker::{
    can_restore_folder_cover, spawn_cover_worker, CoverRequests, CoverScan,
};
pub(crate) use filesystem_workers::CacheInvalidationEntry;
pub(super) use filesystem_workers::{
    spawn_disk_cache_invalidation_worker, spawn_folder_preview_workers,
    spawn_folder_size_batch_worker, spawn_folder_size_worker,
};
pub(crate) use metadata_worker::MetadataLoading;
pub(super) use metadata_worker::{spawn_metadata_worker, MetadataResponse};
pub(super) use pipeline_workers::{
    spawn_file_operation_worker, spawn_global_search_worker, spawn_prefetching_workers,
    PrefetchWorkerHandles,
};
pub(crate) use visual_workers::font_definitions_with_embedded_icons;
pub(super) use visual_workers::{
    spawn_async_font_loader, spawn_file_hash_worker, spawn_icon_worker, spawn_live_file_size_worker,
};
pub(crate) use visual_workers::{IconRequest, IconResponse};

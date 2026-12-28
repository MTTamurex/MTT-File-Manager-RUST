use crate::app::init_workers::folder_load_pool::FolderLoadJob;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::adaptive_batch::AdaptiveBatchConfig;
use crate::infrastructure::directory_cache::ListingView;
use crate::infrastructure::io_priority;
use crate::infrastructure::onedrive;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Instant;

mod batches;
mod cached_covers;
mod fast_paths;
mod network_server;
mod optimized_tiers;
mod publication;
mod tier3_fallback;

pub(super) fn directory_path(path: &str) -> PathBuf {
    if path.len() == 2 && path.ends_with(':') {
        PathBuf::from(format!("{path}\\"))
    } else {
        PathBuf::from(path)
    }
}

fn folder_load_lane(
    active_panel: crate::app::dual_panel::ActivePanel,
    is_active_panel_load: bool,
) -> crate::app::init_workers::folder_load_pool::FolderLoadLane {
    use crate::app::dual_panel::ActivePanel;
    use crate::app::init_workers::folder_load_pool::FolderLoadLane;

    match (active_panel, is_active_panel_load) {
        (ActivePanel::Left, true) | (ActivePanel::Right, false) => FolderLoadLane::LeftPanel,
        (ActivePanel::Right, true) | (ActivePanel::Left, false) => FolderLoadLane::RightPanel,
    }
}

impl ImageViewerApp {
    pub(super) fn start_folder_load_pipeline(
        &mut self,
        force_refresh: bool,
        is_active_panel_load: bool,
    ) {
        let mut diagnostic_stage =
            crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
                "folder_job_prepare",
            );
        let my_gen = self.generation;
        let gen_clone = self.folder_load_generation.clone();
        let current_path = self.navigation_state.current_path.clone();
        let dirty_path = directory_path(&current_path);

        let job = FolderLoadJob {
            lane: folder_load_lane(self.dual_panel_active, is_active_panel_load),
            my_gen,
            gen_clone,
            current_path,
            force_refresh,
            file_entry_sender: self.file_entry_sender.clone(),
            folder_load_failure_sender: self.folder_load_failure_sender.clone(),
            ctx: self.ui_ctx.clone(),
            app_state_db: self.app_state_db.clone(),
            directory_cache: self.directory_cache.clone(),
            directory_dirty_registry: self.directory_dirty_registry.clone(),
            publication_order: self.directory_cache.publication_order(&dirty_path),
            observation: self.directory_dirty_registry.observe(&dirty_path),
            directory_index_opt: self.directory_index.clone(),
            show_hidden: self.show_hidden_files,
            diagnostic_trace:
                crate::infrastructure::diagnostic_logger::navigation_trace::Worker::queued(my_gen),
        };

        // EST-02: submit to the bounded persistent pool instead of spawning a
        // detached thread per navigation. Stale jobs exit instantly via the
        // generation guard; workers blocked in kernel I/O cap thread growth
        // at the pool size instead of accumulating one thread per navigation.
        diagnostic_stage.lap("folder_job_submit");
        self.listing_dirty_version = job.observation.version();
        let lane = job.lane;
        let accepted_at = self
            .folder_load_pool
            .submit(job, self.startup_listings.is_some());
        if let Some(listings) = &mut self.startup_listings {
            listings.record(lane, my_gen, &self.folder_load_generation, accepted_at);
        }
    }
}

struct Load<'a> {
    job: &'a FolderLoadJob,
    path: PathBuf,
    scan_start: Instant,
    config: AdaptiveBatchConfig,
    view: ListingView,
}

impl<'a> Load<'a> {
    fn new(
        job: &'a FolderLoadJob,
        path: PathBuf,
        scan_start: Instant,
        is_ssd: bool,
        cloud: bool,
    ) -> Self {
        let config = AdaptiveBatchConfig {
            is_ssd,
            total_items: job
                .directory_index_opt
                .as_ref()
                .and_then(|di| di.file_count_hint(&path)),
        };
        Self {
            job,
            path,
            scan_start,
            config,
            view: ListingView {
                show_hidden: job.show_hidden,
                cloud,
            },
        }
    }

    fn active(&self) -> bool {
        self.job.gen_clone.load(Ordering::Relaxed) == self.job.my_gen
    }
}

/// EST-02: folder-load pipeline body, executed by the pool workers.
pub(crate) fn run_folder_load_pipeline(mut job: FolderLoadJob) {
    let mut diagnostic_trace = job.diagnostic_trace.take();
    if let Some(trace) = &mut diagnostic_trace {
        trace.start();
    }

    // Immediate generation check: if a newer load was already started
    // before this job was picked up, exit instantly without doing
    // any I/O. This prevents stale work from rapid navigation.
    if job.gen_clone.load(Ordering::Relaxed) != job.my_gen {
        return;
    }

    let scan_start = Instant::now();
    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("network_server_check");
    }

    if network_server::try_load_network_server(
        &job.current_path,
        job.show_hidden,
        job.my_gen,
        &job.gen_clone,
        &job.file_entry_sender,
        &job.folder_load_failure_sender,
        &job.ctx,
    ) {
        return;
    }

    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("drive_policy_and_directory_index");
    }
    let path = directory_path(&job.current_path);
    let is_ssd = io_priority::is_ssd(&path);
    // String-only detection: querying cloud attributes can block indefinitely.
    let cloud = onedrive::is_cloud_sync_path(&path);
    let load = Load::new(&job, path, scan_start, is_ssd, cloud);
    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("filesystem_policy");
    }
    let mut prefer_reliable_scan = !load.can_reuse_listing()
        || (!cloud
            && !crate::infrastructure::windows::path_is_usn_filesystem(&load.path).unwrap_or(true));
    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("cached_fast_paths");
    }
    if fast_paths::try_handle_fast_paths(&load, &mut prefer_reliable_scan) || !load.active() {
        return;
    }

    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("optimized_enumeration");
    }
    if (!prefer_reliable_scan
        && !is_ssd
        && load.can_reuse_listing()
        && optimized_tiers::try_handle_optimized_tiers(&load))
        || !load.active()
    {
        return;
    }

    if let Some(trace) = &mut diagnostic_trace {
        trace.lap("fallback_enumeration");
    }
    tier3_fallback::run_tier3_fallback(&load, cloud);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::dual_panel::ActivePanel;
    use crate::app::init_workers::folder_load_pool::FolderLoadLane;

    #[test]
    fn folder_load_lane_follows_physical_panel_across_focus_changes() {
        assert!(matches!(
            folder_load_lane(ActivePanel::Left, false),
            FolderLoadLane::RightPanel
        ));
        assert!(matches!(
            folder_load_lane(ActivePanel::Right, true),
            FolderLoadLane::RightPanel
        ));
        assert!(matches!(
            folder_load_lane(ActivePanel::Right, false),
            FolderLoadLane::LeftPanel
        ));
        assert!(matches!(
            folder_load_lane(ActivePanel::Left, true),
            FolderLoadLane::LeftPanel
        ));
    }
}

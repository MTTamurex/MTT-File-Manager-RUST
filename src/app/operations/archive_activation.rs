//! Resolve synthetic archive folders without filesystem probes or tab mutations
//! during rendering (especially while an inactive pane is swapped into the app).
use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use eframe::egui;

/// What a resolved archive file does once the probe confirms it is a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArchiveIntent {
    NewTab,
    DefaultApp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActivationSource {
    outer_tab: usize,
    inner_tab: Option<usize>,
    dual_panel: bool,
    panel: ActivePanel,
    path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(panel: ActivePanel) -> ActivationSource {
        ActivationSource {
            outer_tab: 1,
            inner_tab: Some(2),
            dual_panel: true,
            panel,
            path: "D:\\Documents".into(),
        }
    }

    #[test]
    fn background_resolution_preserves_each_physical_pane_until_results_are_consumed() {
        let ctx = egui::Context::default();
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("sample.ZIP");
        std::fs::write(&archive, b"").unwrap();
        for panel in [ActivePanel::Left, ActivePanel::Right] {
            let origin = source(panel);
            let path = archive.to_string_lossy().into_owned();
            resolve_in_background(
                ctx.clone(),
                origin.clone(),
                path.clone(),
                ArchiveIntent::DefaultApp,
            )
            .join()
            .unwrap();
            let results = take_results(&ctx, false);
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].source, origin);
            assert_eq!(results[0].path, path);
            assert!(results[0].is_file);
            assert_eq!(results[0].intent, ArchiveIntent::DefaultApp);
            assert!(take_results(&ctx, false).is_empty());
        }
    }

    #[test]
    fn blocked_navigation_keeps_results_until_they_can_be_consumed() {
        let ctx = egui::Context::default();
        let origin = source(ActivePanel::Right);
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Vec<ResolvedActivation>>(results_id())
                .push(ResolvedActivation {
                    source: origin.clone(),
                    path: r"D:\Documents\archive.zip".into(),
                    is_file: true,
                    intent: ArchiveIntent::NewTab,
                });
        });
        assert!(take_results(&ctx, true).is_empty());
        assert!(take_results(&ctx, true).is_empty());
        let results = take_results(&ctx, false);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].source, origin);
        assert!(take_results(&ctx, false).is_empty());
    }

    #[test]
    fn background_probe_distinguishes_real_folders_missing_files_and_archive_entries() {
        let ctx = egui::Context::default();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder.zip");
        let archive = temp.path().join("sample.zip");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&archive, b"").unwrap();
        for path in [
            folder,
            temp.path().join("missing.zip"),
            archive.join("inner.zip"),
        ] {
            resolve_in_background(
                ctx.clone(),
                source(ActivePanel::Right),
                path.to_string_lossy().into_owned(),
                ArchiveIntent::NewTab,
            )
            .join()
            .unwrap();
            let results = take_results(&ctx, false);
            assert_eq!(results.len(), 1);
            assert!(!results[0].is_file);
        }
    }
}

#[derive(Clone)]
struct ResolvedActivation {
    source: ActivationSource,
    path: String,
    is_file: bool,
    intent: ArchiveIntent,
}

fn results_id() -> egui::Id {
    egui::Id::new("resolved_archive_activations")
}

fn take_results(ctx: &egui::Context, blocked: bool) -> Vec<ResolvedActivation> {
    if blocked {
        return Vec::new();
    }
    ctx.data_mut(|data| {
        let results = data
            .get_temp::<Vec<ResolvedActivation>>(results_id())
            .unwrap_or_default();
        data.remove::<Vec<ResolvedActivation>>(results_id());
        results
    })
}

fn resolve_in_background(
    ctx: egui::Context,
    source: ActivationSource,
    path: String,
    intent: ArchiveIntent,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let is_file = std::path::Path::new(&path).is_file();
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Vec<ResolvedActivation>>(results_id())
                .push(ResolvedActivation {
                    source,
                    path,
                    is_file,
                    intent,
                });
        });
        ctx.request_repaint();
    })
}

impl ImageViewerApp {
    fn archive_activation_source(&self, panel: ActivePanel, path: String) -> ActivationSource {
        let tab = self.tab_manager.active();
        ActivationSource {
            outer_tab: tab.id,
            inner_tab: tab
                .dual_panel_tabs
                .as_ref()
                .and_then(|tabs| tabs.panel(panel).active())
                .map(|tab| tab.id),
            dual_panel: self.dual_panel_enabled,
            panel,
            path,
        }
    }

    /// Opens a location the user explicitly asked to open (double-click,
    /// Enter, "Open"). Archives honor the "open with the default app" mode;
    /// navigation-only paths (Miller single click) use `activate_location`.
    pub(crate) fn open_location_explicitly(&mut self, path: &str) {
        let destination = self.resolve_network_location_path(std::path::Path::new(path));
        let destination = destination.to_string_lossy();
        if self
            .tab_preferences
            .opens_archives_externally(destination.as_ref())
        {
            self.queue_archive_resolution(destination.as_ref(), ArchiveIntent::DefaultApp);
        } else {
            // `activate_location` resolves network locations itself.
            self.activate_location(path);
        }
    }

    pub(super) fn queue_archive_activation(&self, path: &str) {
        self.queue_archive_resolution(path, ArchiveIntent::NewTab);
    }

    fn queue_archive_resolution(&self, path: &str, intent: ArchiveIntent) {
        let panel = if self.in_inactive_panel_context {
            self.dual_panel_active.other()
        } else {
            self.dual_panel_active
        };
        let source =
            self.archive_activation_source(panel, self.navigation_state.current_path.clone());
        let _ = resolve_in_background(self.ui_ctx.clone(), source, path.to_owned(), intent);
    }

    /// Called after both panes finish rendering, outside temporary panel swaps.
    pub(crate) fn process_pending_archive_activations(&mut self) {
        let blocked = self.tab_navigation_blocked() || self.in_inactive_panel_context;
        for result in take_results(&self.ui_ctx, blocked) {
            let panel = result.source.panel;
            let current_path = if self.dual_panel_enabled && panel != self.dual_panel_active {
                self.dual_panel_inactive_state
                    .as_ref()
                    .map(|state| state.path.clone())
            } else {
                Some(self.navigation_state.current_path.clone())
            };
            let Some(current_path) = current_path else {
                continue;
            };
            if result.source != self.archive_activation_source(panel, current_path) {
                continue; // The user navigated or changed tabs while the probe was pending.
            }
            if result.is_file && result.intent == ArchiveIntent::DefaultApp {
                self.open_with_shell_guarded(std::path::Path::new(&result.path));
            } else if result.is_file {
                if self.panel_path_is_pinned(panel) {
                    self.open_pinned_destination(panel, &result.path);
                } else {
                    self.open_location_in_new_tab(panel, &result.path);
                }
            } else if self.dual_panel_enabled && panel != self.dual_panel_active {
                self.with_inactive_panel(|app| app.navigate_to(&result.path));
            } else {
                self.navigate_to(&result.path);
            }
        }
    }
}

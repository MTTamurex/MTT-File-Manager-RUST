use crate::app::copy_panel_state::CopyPanelState;
use crate::app::explorer_preferences::ExplorerPreferences;
use crate::infrastructure::copy_engine::CopyRuntime;
use crate::infrastructure::windows::{shell_operations, ComScope};
use crate::ui::components::copy_progress_panel::{self, indicator};
use crate::workers::file_operation_worker::try_recycle_file;
use eframe::egui;
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

#[derive(Default)]
pub(super) struct DeleteState {
    runtime: Arc<CopyRuntime>,
    panel: CopyPanelState,
    auto_dismiss: bool,
    pending: Option<mpsc::Receiver<DeleteImageOutcome>>,
}

struct DeleteImageOutcome {
    path: PathBuf,
    deleted: bool,
}

// Holding Delete must not delete the next image when confirmations are disabled.
pub(super) fn delete_pressed(input: &egui::InputState) -> bool {
    input.events.iter().any(|event| {
        matches!(
            event,
            egui::Event::Key {
                key: egui::Key::Delete,
                pressed: true,
                repeat: false,
                ..
            }
        )
    })
}

impl DeleteState {
    pub(super) fn in_progress(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn owns_keyboard(&self, ctx: &egui::Context) -> bool {
        (!self.panel.minimized && self.panel.revealed_decision.is_some())
            || copy_progress_panel::has_focus(ctx)
    }

    fn start(
        &mut self,
        path: PathBuf,
        prefs: ExplorerPreferences,
        ctx: &egui::Context,
    ) -> std::io::Result<()> {
        // The engine requires an absolute path. Keep the sequence's original
        // spelling for completion, and never resolve a link to its target.
        let target = std::path::absolute(&path)?;
        prefs.configure_copy_runtime(&self.runtime);
        self.auto_dismiss = prefs.auto_dismiss_successful_deletions;
        let runtime = self.runtime.clone();
        let (tx, rx) = mpsc::channel();
        let repaint_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("image-delete".into())
            .spawn(move || {
                let _com = ComScope::sta();
                let owner = shell_operations::create_shell_op_proxy_window().unwrap_or_default();
                let deleted = target.is_file()
                    && try_recycle_file(&target, owner, &runtime).unwrap_or_else(|| {
                        shell_operations::delete_items_with_shell(
                            std::slice::from_ref(&target),
                            owner,
                        )
                    });
                let _ = tx.send(DeleteImageOutcome { path, deleted });
                repaint_ctx.request_repaint();
            })?;
        self.pending = Some(rx);
        ctx.request_repaint();
        Ok(())
    }

    pub(super) fn render(&mut self, ui: &egui::Ui) {
        copy_progress_panel::render_viewer_deletions(
            ui.ctx(),
            &self.runtime,
            &mut self.panel,
            self.auto_dismiss,
        );
        // The canvas is also available in fullscreen, where there is no status bar.
        if self.panel.minimized {
            if let Some(summary) = indicator::CopyIndicator::from_runtime(&self.runtime) {
                let width = summary.width(ui);
                egui::Area::new(egui::Id::new("image_viewer_delete_indicator"))
                    .fixed_pos(ui.available_rect_before_wrap().left_top() + egui::vec2(8., 8.))
                    .show(ui.ctx(), |ui| {
                        ui.set_width(width);
                        indicator::render(ui, &summary, &mut self.panel);
                    });
            }
        }
    }
}

impl super::DedicatedImageViewerApp {
    pub(super) fn start_delete_current_image(&mut self, ctx: &egui::Context) {
        if self.deletion.in_progress()
            || self.copy_in_progress
            || !self.has_current_texture()
            || self.startup_sequence_rx.is_some()
        {
            return;
        }
        let Some(path) = self.current_path().cloned() else {
            return;
        };
        let Some(prefs) = crate::viewer_runtime::saved_delete_preferences() else {
            // An unreadable preference must not switch engines or skip confirmation.
            self.set_status(t!("imageviewer.delete_cancelled"), true);
            return;
        };
        match self.deletion.start(path, prefs, ctx) {
            Ok(()) => self.set_status(t!("imageviewer.delete_in_progress"), false),
            Err(error) => self.set_status(
                t!("imageviewer.delete_error", error = error.to_string()),
                true,
            ),
        }
    }

    pub(super) fn poll_delete_current_image(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.deletion.pending else {
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => {
                self.deletion.pending = None;
                if outcome.deleted {
                    let name = super::actions::file_name(&outcome.path);
                    self.apply_deleted_path(&outcome.path, ctx);
                    self.set_status(t!("imageviewer.delete_success", name = name), false);
                } else {
                    self.set_status(t!("imageviewer.delete_cancelled"), false);
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.deletion.pending = None;
                self.set_status(
                    t!("imageviewer.delete_error", error = "worker stopped"),
                    true,
                );
            }
            Err(mpsc::TryRecvError::Empty) => {
                // The first frame can precede publication of the confirmation.
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
}

#[cfg(test)]
mod tests;

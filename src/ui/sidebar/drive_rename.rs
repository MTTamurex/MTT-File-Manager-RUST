//! Inline editor for a drive's label, opened from the drive's context menu.

use super::{SidebarAction, SidebarContext};
use eframe::egui::{self, Rect};

/// Shows the editor in `text_rect` while `disk_path` is the drive being
/// renamed. Returns the edit, commit or cancel action.
pub(crate) fn render(
    ui: &mut egui::Ui,
    text_rect: Rect,
    disk_path: &str,
    ctx: &SidebarContext,
) -> Option<SidebarAction> {
    let (renaming_path, edit_text) = ctx.sidebar_renaming?;
    if renaming_path != disk_path {
        return None;
    }
    let text_edit_id = egui::Id::new("sidebar_drive_rename");
    let mut buf = edit_text.to_string();
    let te = ui.put(
        text_rect,
        egui::TextEdit::singleline(&mut buf)
            .id(text_edit_id)
            .font(egui::FontId::proportional(11.5))
            .desired_width(text_rect.width())
            .margin(egui::Margin::symmetric(4, 2)),
    );

    if ctx.sidebar_rename_focus {
        te.request_focus();
        // Select all text on first frame
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), text_edit_id) {
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(buf.len()),
                )));
            state.store(ui.ctx(), text_edit_id);
        }
    }

    let committed = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let cancelled = te.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Enter));

    if committed {
        Some(SidebarAction::CommitDriveRename {
            drive_path: disk_path.to_string(),
            new_label: buf,
        })
    } else if cancelled {
        Some(SidebarAction::CancelDriveRename)
    } else if te.changed() {
        // Propagate text change — the panels handler will update sidebar_renaming
        Some(SidebarAction::CommitDriveRename {
            drive_path: String::new(), // sentinel: empty path = text update only
            new_label: buf,
        })
    } else {
        None
    }
}

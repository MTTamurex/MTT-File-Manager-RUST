//! Shared editor and window-wide finder for both kinds of tab strip.
mod finder;

use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use crate::domain::file_tag::TagColor;
use crate::domain::tab_appearance::TabAppearance;
use crate::tabs::TabTarget;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(crate) struct TabDialog {
    focus: bool,
    content: Content,
}

enum Content {
    Edit {
        target: TabTarget,
        automatic: String,
        draft: TabAppearance,
        composing: bool,
    },
    Find(finder::Finder),
}

fn automatic_title(app: &ImageViewerApp, path: &str) -> String {
    app.virtual_view_display_name_for_path(path)
        .unwrap_or_else(|| {
            super::appearance::display_title_for_tab_path(
                path,
                &crate::tabs::tab_title_for_path(path),
                &app.tag_definitions,
            )
        })
}

pub(crate) fn open_editor(app: &mut ImageViewerApp, panel: Option<ActivePanel>, index: usize) {
    if app.tab_navigation_blocked() || app.show_save_group_dialog {
        return;
    }
    let (target, path, appearance) = if let Some(side) = panel {
        let workspace = app.tab_manager.active();
        let Some(tab) = workspace
            .dual_panel_tabs
            .as_ref()
            .and_then(|tabs| tabs.panel(side).tabs.get(index))
        else {
            return;
        };
        (
            TabTarget {
                workspace: workspace.id,
                panel: Some((side, tab.id)),
            },
            &tab.snapshot.path,
            &tab.appearance,
        )
    } else {
        let Some(tab) = app.tab_manager.tabs.get(index) else {
            return;
        };
        let path = if index == app.tab_manager.active_tab {
            &app.navigation_state.current_path
        } else {
            &tab.path
        };
        (
            TabTarget {
                workspace: tab.id,
                panel: None,
            },
            path,
            &tab.appearance,
        )
    };
    app.tab_dialog = Some(TabDialog {
        focus: true,
        content: Content::Edit {
            target,
            automatic: automatic_title(app, path),
            draft: appearance.clone(),
            composing: false,
        },
    });
    app.ui_ctx.request_repaint();
}

pub(crate) fn open_finder(app: &mut ImageViewerApp) {
    if app.tab_navigation_blocked() || app.show_save_group_dialog {
        return;
    }
    app.sync_to_tab();
    app.tab_dialog = Some(TabDialog {
        focus: true,
        content: Content::Find(finder::Finder::new(app)),
    });
    app.ui_ctx.request_repaint();
}

pub(crate) fn render(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.tab_dialog.take() else {
        return;
    };
    let mut submitted = None;
    let mut cancel = false;
    let id = egui::Id::new("tab_dialog");
    let frame = theme::effects::window_frame(ctx).inner_margin(16.0);
    let modal = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
        let focus = std::mem::take(&mut dialog.focus);
        let width = (ctx.viewport_rect().width() - 48.0).max(1.0);
        match &mut dialog.content {
            Content::Edit {
                target,
                automatic,
                draft,
                composing,
            } => {
                ui.set_width(width.min(380.0));
                if edit(ui, automatic, draft, focus, composing, &mut cancel) {
                    submitted = Some(*target);
                }
            }
            Content::Find(finder) => {
                ui.set_width(width.min(620.0));
                submitted = finder.show(ui, focus, &mut cancel);
            }
        }
    });
    let dismissed = cancel || modal.should_close();
    if !dismissed && submitted.is_none() {
        app.tab_dialog = Some(dialog);
        return;
    }
    crate::ui::held_keys::reserve_on_dismissal(ctx);
    crate::ui::dialog_input::surrender_focus(ctx, id);
    ctx.request_repaint();
    if dismissed {
        return;
    }
    if let Content::Edit { target, draft, .. } = dialog.content {
        if target.set_appearance(&mut app.tab_manager, draft) {
            app.save_preferences();
        }
    } else if let Some((workspace, panel)) =
        submitted.and_then(|target| target.resolve(&app.tab_manager))
    {
        app.activate_tab_at(workspace, panel);
    }
}

fn edit(
    ui: &mut egui::Ui,
    automatic: &str,
    draft: &mut TabAppearance,
    focus: bool,
    composing: &mut bool,
    cancel: &mut bool,
) -> bool {
    ui.heading(t!("tabs.customize"));
    ui.add_space(8.0);
    ui.label(t!("tabs.label"));
    let id = ui.id().with("tab_name");
    let mut save = crate::ui::dialog_input::submit_on_enter(ui, id, focus, composing);
    let name = ui.add(
        egui::TextEdit::singleline(&mut draft.name)
            .id(id)
            .hint_text(automatic)
            .char_limit(TabAppearance::MAX_NAME_CHARS)
            .desired_width(ui.available_width()),
    );
    if focus {
        name.request_focus();
    }
    ui.add_space(6.0);
    ui.label(t!("tabs.accent"));
    ui.horizontal_wrapped(|ui| {
        for color in TagColor::default_palette() {
            let color = color.to_color32();
            let rgb = [color.r(), color.g(), color.b()];
            let (rect, response) =
                ui.allocate_exact_size(egui::Vec2::splat(24.0), egui::Sense::click());
            if response.clicked() {
                draft.color = Some(rgb);
            }
            ui.painter().circle_filled(rect.center(), 9.0, color);
            if draft.color == Some(rgb) || response.hovered() {
                ui.painter().circle_stroke(
                    rect.center(),
                    11.0,
                    egui::Stroke::new(1.5, ui.visuals().text_color()),
                );
            }
        }
        let accent = theme::accent_color(ui.ctx());
        let mut rgb = draft.color.unwrap_or([accent.r(), accent.g(), accent.b()]);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            draft.color = Some(rgb);
        }
        if ui
            .selectable_value(&mut draft.color, None, t!("tabs.no_accent"))
            .changed()
        {
            ui.ctx().request_repaint();
        }
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        save |= ui.button(t!("tabs.save_group_save")).clicked();
        *cancel = ui.button(t!("tabs.save_group_cancel")).clicked();
    });
    save
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_submits_an_empty_name_to_restore_the_automatic_title() {
        let ctx = egui::Context::default();
        let mut draft = TabAppearance {
            name: String::new(),
            color: Some([10, 20, 30]),
        };
        let mut cancel = false;
        let mut composing = false;
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(!edit(
                ui,
                "Folder",
                &mut draft,
                true,
                &mut composing,
                &mut cancel
            ));
        });
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(edit(
                ui,
                "Folder",
                &mut draft,
                false,
                &mut composing,
                &mut cancel
            ));
        });
        assert!(!cancel);
        assert_eq!(draft.color, Some([10, 20, 30]));
        assert_eq!(draft.title("Folder"), "Folder");
    }
}

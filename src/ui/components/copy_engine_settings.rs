use crate::app::explorer_preferences::ExplorerPreferences;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Badge, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;
use std::sync::atomic::Ordering;

pub(crate) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    settings_ui::section_header(
        ui,
        &t!("settings.file_operations"),
        &t!("copy_engine.settings_description"),
    );
    let prefs = &mut app.explorer_preferences;
    let requires_engine = t!("copy_engine.requires_engine");

    let engine_changed = Group::new(&t!("copy_engine.settings_title")).show(ui, |card| {
        card.row(|ui| {
            SettingRow::new(&t!("copy_engine.enable"))
                .icon(SettingsIcon::Cpu)
                .badge(Badge::Experimental)
                .description(&t!("copy_engine.engine_summary"))
                .warning(&t!("copy_engine.engine_warning"))
                .details(&t!("copy_engine.description"))
                .details(&t!("copy_engine.limitations"))
                .toggle(ui, &mut prefs.native_copy_engine)
        })
    });
    let engine_on = prefs.native_copy_engine;

    let (verify_changed, auto_dismiss_changed) = Group::new(&t!("copy_engine.group_copy_move"))
        .show(ui, |card| {
            let verify = card.row(|ui| {
                SettingRow::new(&t!("copy_engine.verify_copies"))
                    .icon(SettingsIcon::ShieldCheck)
                    .description(&t!("copy_engine.verify_copies_summary"))
                    .details(&t!("copy_engine.verify_copies_description"))
                    .enabled(engine_on, &requires_engine)
                    .toggle(ui, &mut prefs.verify_copies)
            });
            let auto_dismiss = card.row(|ui| {
                SettingRow::new(&t!("copy_engine.auto_dismiss_successful_transfers"))
                    .icon(SettingsIcon::CheckCircle)
                    .description(&t!(
                        "copy_engine.auto_dismiss_successful_transfers_description"
                    ))
                    .toggle(ui, &mut prefs.auto_dismiss_successful_transfers)
            });
            (verify, auto_dismiss)
        });

    let (confirm_changed, direct_changed, deletions_changed) =
        Group::new(&t!("copy_engine.group_deletion")).show(ui, |card| {
            let confirm = card.row(|ui| {
                SettingRow::new(&t!("copy_engine.confirm_recycle_delete"))
                    .icon(SettingsIcon::Message)
                    .description(&t!("copy_engine.confirm_recycle_delete_description"))
                    .enabled(engine_on, &requires_engine)
                    .toggle(ui, &mut prefs.confirm_recycle_delete)
            });
            let direct = card.row(|ui| {
                SettingRow::new(&t!("copy_engine.direct_recycle"))
                    .icon(SettingsIcon::Zap)
                    .badge(Badge::Experimental)
                    .description(&t!("copy_engine.direct_recycle_summary"))
                    .warning(&t!("copy_engine.direct_recycle_warning"))
                    .details(&t!("copy_engine.direct_recycle_description"))
                    .enabled(engine_on, &requires_engine)
                    .toggle(ui, &mut prefs.direct_recycle)
            });
            let deletions = card.row(|ui| {
                SettingRow::new(&t!("copy_engine.auto_dismiss_successful_deletions"))
                    .icon(SettingsIcon::Delete)
                    .description(&t!(
                        "copy_engine.auto_dismiss_successful_deletions_description"
                    ))
                    .enabled(engine_on, &requires_engine)
                    .toggle(ui, &mut prefs.auto_dismiss_successful_deletions)
            });
            (confirm, direct, deletions)
        });

    let copy_path_changed = copy_path_group(ui, prefs);

    let runtime = &app.file_operation_state.copy_runtime;
    if engine_changed {
        runtime
            .enabled
            .store(prefs.native_copy_engine, Ordering::Relaxed);
    }
    if confirm_changed {
        runtime
            .skip_recycle_confirmation
            .store(!prefs.confirm_recycle_delete, Ordering::Relaxed);
    }
    if verify_changed {
        runtime
            .verify_copies
            .store(prefs.verify_copies, Ordering::Relaxed);
    }
    if direct_changed {
        runtime
            .direct_recycle
            .store(prefs.direct_recycle, Ordering::Relaxed);
    }
    if engine_changed
        || auto_dismiss_changed
        || confirm_changed
        || direct_changed
        || verify_changed
        || deletions_changed
        || copy_path_changed
    {
        app.save_preferences();
        app.save_preferences_async();
    }
}

fn copy_path_group(ui: &mut egui::Ui, prefs: &mut ExplorerPreferences) -> bool {
    Group::new(&t!("settings.group_copy_path"))
        .description(&t!("settings.copy_path_description"))
        .show(ui, |card| {
            let quotes = card.row(|ui| {
                SettingRow::new(&t!("settings.copy_path_quotes"))
                    .icon(SettingsIcon::Copy)
                    .toggle(ui, &mut prefs.copy_path_quotes)
            });
            let slashes = card.row(|ui| {
                SettingRow::new(&t!("settings.copy_path_forward_slashes"))
                    .icon(SettingsIcon::Terminal)
                    .toggle(ui, &mut prefs.copy_path_forward_slashes)
            });
            quotes || slashes
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Action, ActionRequest, Role, TreeId};

    #[test]
    fn copy_path_switches_work_and_persist_with_the_engine_off() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let mut prefs = ExplorerPreferences::default();
        let draw = |prefs: &mut ExplorerPreferences, events| {
            let mut changed = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.set_width(480.0);
                changed |= copy_path_group(ui, prefs);
            });
            (output, changed)
        };
        let (output, changed) = draw(&mut prefs, vec![]);
        assert!(!changed);
        let tree = output.platform_output.accesskit_update.unwrap();
        for (key, quotes, slashes) in [
            ("settings.copy_path_quotes", false, false),
            ("settings.copy_path_forward_slashes", false, true),
        ] {
            let label = t!(key);
            let (id, _) = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.role() == Role::CheckBox && node.label() == Some(label.as_ref())
                })
                .expect(key);
            let click = egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: *id,
                data: None,
            });
            assert!(draw(&mut prefs, vec![click]).1);
            assert_eq!(prefs.copy_path_quotes, quotes);
            assert_eq!(prefs.copy_path_forward_slashes, slashes);
            assert!(!prefs.native_copy_engine);
        }
        let saved = prefs
            .preferences(false)
            .map(|(k, v)| (k.into(), v))
            .collect();
        assert_eq!(ExplorerPreferences::load(&saved), prefs);
    }
}

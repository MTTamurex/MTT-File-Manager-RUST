use super::keyboard::key;
use super::*;
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::{settings_ui::toggle_switch, settings_window};
use egui::{Key, Modifiers};

#[test]
fn pending_decision_leaves_focus_on_the_command_bar_switch_until_settings_close() {
    for already_visible in [false, true] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let job = runtime.start_delete(vec!["source/file.txt".into()], true);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
        wait_for_request(&job.operation);
        let mut hidden = false;
        let mut canceled_in_settings = false;
        for step in 0..22 {
            let events = match step {
                12 => vec![key(Key::Space, true, Modifiers::NONE)],
                13 => vec![key(Key::Space, false, Modifiers::NONE)],
                21 => vec![key(Key::Enter, true, Modifiers::NONE)],
                _ => vec![],
            };
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                if (6..14).contains(&step) {
                    let pending = settings_window::disable_background(ui);
                    settings_window::render_settings_backdrop(ui.ctx());
                    pending.restore(ui.ctx());
                    egui::Area::new(egui::Id::new("settings_controls"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(80.0, 80.0))
                        .show(ui.ctx(), |ui| {
                            let switch = toggle_switch(ui, &mut hidden, "Hide command bar");
                            if step == 8 {
                                switch.request_focus();
                            }
                        });
                }
                if already_visible || step >= 9 {
                    show(ui.ctx(), &runtime.jobs(), &mut panel);
                }
            });
            if step == 13 {
                canceled_in_settings = job.operation.progress.is_cancelled();
            }
        }
        let canceled = job.operation.progress.is_cancelled();
        job.operation.progress.cancel();
        assert!(!worker.join().unwrap());
        assert!(hidden, "the switch lost keyboard focus");
        assert!(!canceled_in_settings);
        assert!(canceled, "Cancel should regain focus after settings close");
    }
}

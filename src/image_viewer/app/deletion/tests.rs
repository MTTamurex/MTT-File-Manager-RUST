use super::*;
use crate::image_viewer::app::tests::test_app;
use crate::infrastructure::delete_engine::confirmation::{tests::wait_for_request, Kind};
use eframe::App;
use windows::Win32::Foundation::HWND;

fn press(key: egui::Key, repeat: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn delete_requires_a_fresh_key_press() {
    let mut input = egui::InputState::default();
    input.events.push(press(egui::Key::Delete, true));
    assert!(!delete_pressed(&input));
    input.events.push(press(egui::Key::Delete, false));
    assert!(delete_pressed(&input));
}

#[test]
fn only_a_confirmed_removal_advances_the_sequence() {
    let ctx = egui::Context::default();
    let path = PathBuf::from("folder/image.png");
    let mut app = test_app(path.clone());
    for deleted in [false, true] {
        let (tx, rx) = mpsc::channel();
        app.deletion.pending = Some(rx);
        tx.send(DeleteImageOutcome {
            path: path.clone(),
            deleted,
        })
        .unwrap();
        app.poll_delete_current_image(&ctx);
        assert!(!app.deletion.in_progress());
        assert_eq!(app.sequence.entries.is_empty(), deleted);
    }
}

#[test]
fn mtt_recycle_prompt_in_fullscreen_cancels_without_shell_retry() {
    // The worker can ask for confirmation before the item exists. There is
    // deliberately no file here, and the test never grants consent.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    let mut app = test_app(path.clone());
    app.fullscreen = true;
    let runtime = app.deletion.runtime.clone();
    assert_eq!(try_recycle_file(&path, HWND::default(), &runtime), None);
    ExplorerPreferences {
        native_copy_engine: true,
        ..Default::default()
    }
    .configure_copy_runtime(&runtime);
    let worker = std::thread::spawn(move || try_recycle_file(&path, HWND::default(), &runtime));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let operation = loop {
        if let Some((_, op)) = app.deletion.runtime.jobs().pop() {
            break op;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    };
    let request = wait_for_request(&operation);
    assert_eq!(request.kind, Kind::Recycle);
    assert_eq!(request.paths, app.sequence.entries);

    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut frame = eframe::Frame::_new_kittest();
    for step in 0..=6 {
        let mut input = egui::RawInput::default();
        if step == 6 {
            input.events.push(press(egui::Key::Escape, false));
        }
        app.raw_input_hook(&ctx, &mut input);
        let _ = ctx.run_ui(input, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui(ui, &mut frame);
        });
    }
    let cancelled = operation.progress.is_cancelled();
    operation.progress.cancel();
    assert_eq!(worker.join().unwrap(), Some(false));
    assert!(cancelled);
    assert!(app.fullscreen);
    assert_eq!(app.sequence.entries.len(), 1);
}

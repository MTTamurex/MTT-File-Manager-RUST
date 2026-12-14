//! Run each probe in its own test process: PrivateUsage includes the whole heap.
use super::{bytes_to_mb, current_process_memory_snapshot};
use crate::ui::fonts;
use eframe::egui;

fn measure(install: fn(&mut egui::FontDefinitions)) {
    let private = || {
        current_process_memory_snapshot()
            .unwrap()
            .private_usage_bytes
    };
    let ctx = egui::Context::default();
    let mut definitions = crate::app::init_workers::font_definitions_with_embedded_icons();
    let before = private();
    install(&mut definitions);
    let loaded = private();
    fonts::sizing::apply(&mut definitions, 1.25);
    ctx.set_fonts(definitions);
    let _ = ctx.run_ui(Default::default(), |ui| {
        ui.label("Sample 文字 한글 かな");
        ui.monospace("Sample 文字 한글 かな");
    });
    let rendered = private();
    eprintln!(
        "Private Bytes delta: loaded={:.1} MiB, rendered={:.1} MiB",
        bytes_to_mb(loaded.saturating_sub(before)),
        bytes_to_mb(rendered.saturating_sub(before)),
    );
}

#[test]
#[ignore = "manual Windows memory comparison; run separately"]
fn owned_fallbacks() {
    measure(fonts::install_system_fonts);
}

#[test]
#[ignore = "manual Windows memory comparison; run separately"]
fn shared_fallbacks() {
    measure(fonts::install_manager_fonts);
}

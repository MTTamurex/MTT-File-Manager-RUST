//! Native windows for MTT's own Properties. Each is a deferred viewport that
//! must be registered on every root frame while it is open.
mod details;
mod dialogs;
mod drive;
mod general;
mod hashes;
mod icon;
mod security;
mod signatures;
mod stars;
mod title_bar;
pub(crate) mod widgets;
mod window;

use crate::app::properties::loader::{self, Waker};
use crate::app::properties::{clamp_size, DEFAULT_SIZE, MIN_SIZE};
use crate::app::state::ImageViewerApp;
use eframe::egui;
use std::sync::{Arc, OnceLock};

/// Cascade offset between windows opened one after another.
const CASCADE: f32 = 28.0;

pub fn render(app: &mut ImageViewerApp, ctx: &egui::Context, supports_alpha: bool) {
    if app.properties_windows.is_empty() {
        return;
    }
    let size = clamp_size(app.layout.properties_window_size.unwrap_or(DEFAULT_SIZE));
    let parent = ctx.input(|input| input.viewport().outer_rect);
    for (index, window) in app.properties_windows.windows_mut().enumerate() {
        let waker = Waker {
            ctx: ctx.clone(),
            id: window.id,
        };
        if !window.started {
            window.started = true;
            loader::load_general(&window.shared, &waker, None);
        }
        let focus = std::mem::take(&mut window.shared.lock().focus);
        if focus {
            ctx.send_viewport_cmd_to(window.id, egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(window.id, egui::ViewportCommand::Focus);
        }
        let position = *window
            .position
            .get_or_insert_with(|| centered(parent, size, index as f32 * CASCADE));
        let mut builder = egui::ViewportBuilder::default()
            .with_title(rust_i18n::t!("properties.window_title_loading").to_string())
            .with_transparent(supports_alpha)
            .with_inner_size(size)
            .with_min_inner_size(MIN_SIZE)
            .with_resizable(true)
            .with_minimize_button(true)
            .with_maximize_button(false);
        if let Some(position) = position {
            builder = builder.with_position(position);
        }
        // The app's icon until the item's own has loaded.
        if let Some(icon) = icon::window_icon(ctx, &mut window.shared.lock()).or_else(app_icon) {
            builder = builder.with_icon(icon);
        }
        let shared = window.shared.clone();
        ctx.show_viewport_deferred(window.id, builder, move |ui, _class| {
            window::show(ui, &shared, &waker);
        });
    }
}

/// Over the middle of the main window, shifted down-right per window.
fn centered(parent: Option<egui::Rect>, size: [f32; 2], offset: f32) -> Option<egui::Pos2> {
    let parent = parent?;
    let center = parent.center();
    Some(egui::pos2(
        center.x - size[0] / 2.0 + offset,
        center.y - size[1] / 2.0 + offset,
    ))
}

fn app_icon() -> Option<Arc<egui::IconData>> {
    static ICON: OnceLock<Option<Arc<egui::IconData>>> = OnceLock::new();
    ICON.get_or_init(|| {
        let image = image::load_from_memory(crate::embedded_assets::APP_ICON_PNG).ok()?;
        let image = image
            .resize_exact(64, 64, image::imageops::FilterType::CatmullRom)
            .to_rgba8();
        Some(Arc::new(egui::IconData {
            rgba: image.into_raw(),
            width: 64,
            height: 64,
        }))
    })
    .clone()
}

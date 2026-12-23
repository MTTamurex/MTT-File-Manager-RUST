//! SetWindowRgn and the main swapchain reach the desktop independently. During
//! a drag the video can therefore cover the trailing border or expose the
//! black background ahead of it. Move the entire painted dialog as one HWND.
//! The original egui window still owns layout, pointer capture and focus.

use eframe::egui::{self, layers::PaintList};
use native::Phase;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT};

mod native;
#[cfg(test)]
mod tests;

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("settings_drag_preview")
}

// Two presents can be queued, and identical egui passes can skip presentation
// entirely. Cover the transition for two display intervals without blocking
// the UI thread or pacing the subsequent mouse moves.
fn cover_transition(ctx: &egui::Context) -> f64 {
    let delay = 2.0 * native::refresh_interval();
    ctx.request_repaint_after(Duration::from_secs_f64(delay));
    ctx.input(|input| input.time) + delay
}

fn still_covered(ctx: &egui::Context, until: f64) -> bool {
    let remaining = until - ctx.input(|input| input.time);
    if remaining > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(remaining));
        return true;
    }
    false
}

fn follow_drag(
    ctx: &egui::Context,
    response: &egui::Response,
    preview: native::Preview,
    position: POINT,
) -> bool {
    match preview.phase {
        Phase::Handoff | Phase::Released | Phase::Restoring { .. } if response.dragged() => {
            // Remove the old cutout under the stationary preview.
            preview.set_phase(Phase::Moving {
                after: cover_transition(ctx),
            })
        }
        Phase::Moving { after } if response.dragged() && still_covered(ctx, after) => true,
        // Count from the pass after release: rendering the restored dialog can
        // itself take more than a refresh interval before it reaches present.
        Phase::Released => preview.set_phase(Phase::Restoring {
            until: cover_transition(ctx),
        }),
        Phase::Restoring { until } if still_covered(ctx, until) => true,
        _ if response.dragged() || response.drag_stopped() => {
            if !native::move_to(preview.hwnd, position) {
                return false;
            }
            if response.drag_stopped() {
                // Keep the last image over the restored dialog and cutout.
                ctx.request_repaint();
                return preview.set_phase(Phase::Released);
            }
            preview.phase != Phase::Cloaked || preview.set_phase(Phase::Handoff)
        }
        _ => {
            // Reuse the hidden swapchain only while the pointer remains
            // over the drag handle. Otherwise eframe drops the viewport.
            if response.hovered() && preview.set_phase(Phase::Cloaked) {
                ctx.show_viewport_deferred(viewport_id(), Default::default(), |_, _| {});
            }
            false
        }
    }
}

/// True while the native preview is painting the dialog instead of the root.
pub(super) fn show(
    ctx: &egui::Context,
    response: &egui::Response,
    owner: HWND,
    background: egui::Color32,
) -> bool {
    let dragging = response.dragged();
    let preview = native::active(owner);
    if !dragging && preview.is_none() {
        return false;
    }
    if ctx.embed_viewports() || ctx.will_discard() {
        return false;
    }
    let rect = response.rect;
    let scale = ctx.pixels_per_point();
    if preview.is_some_and(|p| !p.fits(rect.size(), scale)) {
        // Drop the old region and swapchain on resize or DPI changes.
        return false;
    }
    let id = viewport_id();
    let Some(position) = native::position(owner, rect.min, scale) else {
        return false;
    };
    if preview.is_some_and(|p| !follow_drag(ctx, response, p, position)) {
        return false;
    }
    let builder = egui::ViewportBuilder::default()
        .with_title(native::TITLE)
        .with_inner_size(rect.size())
        .with_decorations(false)
        .with_has_shadow(false)
        .with_resizable(false)
        .with_active(false)
        .with_taskbar(false)
        .with_transparent(false)
        .with_drag_and_drop(false)
        .with_visible(false);
    let layer = super::geometry::window_layer();
    if let Some(preview) = preview {
        let resuming = preview.phase == Phase::Cloaked;
        let replace = dragging && !resuming;
        // Moving needs no new swapchain present. Keep the latest paint list
        // available for an actual redraw (e.g. the window was uncovered).
        let shapes = ctx.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            if replace {
                std::mem::take(list)
            } else {
                list.clone()
            }
        });
        ctx.show_viewport_deferred(id, builder, move |ui, _| {
            paint(ui, &shapes, rect, background)
        });
        if resuming {
            // The cached viewport already has an image. Refresh it without
            // waiting for another swap on the thread handling the press.
            ctx.request_repaint_of(id);
            ctx.request_repaint();
        }
        return replace;
    }

    // The desktop may still be showing the previous frame when the first
    // present returns. Keep the original and its cutout for this handoff too.
    let shapes = ctx.graphics_mut(|g| std::mem::take(g.entry(layer)));
    let builder = builder.with_position(egui::pos2(position.x as f32, position.y as f32) / scale);
    let painted = ctx.show_viewport_immediate(id, builder, |ui, class| {
        if class != egui::ViewportClass::Immediate {
            return None;
        }
        let preview = native::prepare(owner, position, rect.size(), scale, super::WINDOW_RADIUS)?;
        paint(ui, &shapes, rect, background);
        Some(preview)
    });
    ctx.graphics_mut(|g| *g.entry(layer) = shapes);
    if painted.is_some_and(|p| p.set_phase(Phase::Handoff)) {
        ctx.request_repaint();
    }
    false
}

fn paint(ui: &egui::Ui, shapes: &PaintList, rect: egui::Rect, background: egui::Color32) {
    // Keep the preview opaque even during the dialog's opening fade or with
    // a tinted theme. Windows clips the corners of this background.
    ui.painter().rect_filled(ui.max_rect(), 0.0, background);
    let mut shapes = shapes.clone();
    // Translate the clips together with the shapes, including the scroll areas.
    shapes.transform(egui::emath::TSTransform::from_translation(
        -rect.min.to_vec2(),
    ));
    let layer = egui::LayerId::new(egui::Order::Foreground, ui.id());
    ui.ctx().graphics_mut(|g| *g.entry(layer) = shapes);
}

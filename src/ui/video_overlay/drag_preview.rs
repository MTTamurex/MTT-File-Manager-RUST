//! SetWindowRgn and the main swapchain reach the desktop independently. During
//! a drag the video can therefore cover the trailing border or expose the
//! black background ahead of it. Move the entire painted dialog as one HWND.
//! The original egui window still owns layout, pointer capture and focus.

use super::{VideoOverlay, WindowOverlay};
use eframe::egui::{self, layers::PaintList};
use native::Phase;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT};

mod native;
#[cfg(test)]
mod tests;

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("window_drag_preview")
}

/// Pure moves reuse the compositor image. A window with live content can
/// refresh that image at its usual cadence independently of pointer events.
pub(crate) fn repaint_drag_preview_after(ui: &egui::Ui, delay: Duration) {
    let Some(preview) = native::moving() else {
        return;
    };
    if !ui
        .ctx()
        .read_response(preview.handle)
        .is_some_and(|r| r.layer_id == ui.layer_id() && r.dragged())
    {
        return;
    }
    if preview.phase == Phase::Handoff {
        // egui's first automatic repaint went to the immediate viewport's
        // parent. Start the deferred viewport's own repaint cycle once.
        preview.request_redraw();
    } else if !ui.ctx().has_requested_repaint_for(&viewport_id()) {
        ui.ctx().request_repaint_after_for(delay, viewport_id());
    }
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

// egui 0.35 uses the area's move handle for custom headers and touch, and a
// separate title widget for standard mouse-dragged windows. In title-only
// mode the area's drag response still fires over the body without moving it.
fn move_handle(ctx: &egui::Context, id: egui::Id) -> Option<egui::Response> {
    let response = ctx.read_response(id)?;
    let layer = response.layer_id;
    if !response.sense.senses_drag() || !ctx.memory(|m| m.allows_interaction(layer)) {
        return None;
    }
    let title = layer.id.with("__title_click");
    if id == title {
        return Some(response);
    }
    if id != layer.id.with("move")
        || ctx
            .read_response(title)
            .is_some_and(|r| r.sense.senses_drag())
    {
        return None;
    }
    Some(response)
}

/// Return the layer whose cutout is covered by the native preview. A cached
/// viewport still belongs to its original handle during release.
pub(super) fn show(
    ctx: &egui::Context,
    owner: HWND,
    window: Option<&WindowOverlay>,
    layers: &[egui::LayerId],
) -> Option<egui::LayerId> {
    let preview = native::active(owner);
    let handle = preview.map(|p| p.handle).or_else(|| ctx.dragged_id())?;
    if ctx.embed_viewports() {
        return None;
    }
    let response = move_handle(ctx, handle)?;
    let layer = response.layer_id;
    let (frame, background) = if let Some(window) = window.filter(|w| w.layer == layer) {
        (window.frame, window.background)
    } else {
        if !layers.contains(&layer) {
            return None;
        }
        // read_response can describe the previous pass, or just the title.
        // Use the frame actually painted this pass, including its corners.
        let viewport = ctx.viewport_rect();
        ctx.graphics(|graphics| {
            let frame = super::painted_frame(graphics.get(layer)?, viewport)?;
            (frame.fill.a() > 0).then(|| (VideoOverlay::new(frame), frame.fill.to_opaque()))
        })?
    };
    present(ctx, &response, owner, preview, frame, background).then_some(layer)
}

fn present(
    ctx: &egui::Context,
    response: &egui::Response,
    owner: HWND,
    mut preview: Option<native::Preview>,
    frame: VideoOverlay,
    background: egui::Color32,
) -> bool {
    let dragging = response.dragged();
    if !dragging && preview.is_none() {
        return false;
    }
    let rect = frame.rect;
    let scale = ctx.pixels_per_point();
    let frame_px = (rect.max * scale).round() - (rect.min * scale).round();
    if let Some(p) = &mut preview {
        if !p.fits(rect.size(), scale)
            && !(dragging && p.resize(frame_px, scale, frame.corner_radius))
        {
            return false;
        }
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
        .with_inner_size(preview.map_or(frame_px, |p| p.size_px) / scale)
        .with_decorations(false)
        .with_has_shadow(false)
        .with_resizable(false)
        .with_active(false)
        .with_taskbar(false)
        .with_transparent(false)
        .with_drag_and_drop(false)
        .with_visible(false);
    let layer = response.layer_id;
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
            preview.request_redraw();
            ctx.request_repaint();
        }
        // A fractionally rounded window can grow by a pixel on release.
        // Let the restored frame reach the screen before exposing that strip.
        return replace || (!dragging && preview.size_px != frame_px);
    }

    // The desktop may still be showing the previous frame when the first
    // present returns. Keep the original and its cutout for this handoff too.
    let shapes = ctx.graphics_mut(|g| std::mem::take(g.entry(layer)));
    let builder = builder.with_position(egui::pos2(position.x as f32, position.y as f32) / scale);
    let painted = ctx.show_viewport_immediate(id, builder, |ui, class| {
        if class != egui::ViewportClass::Immediate {
            return None;
        }
        let preview = native::prepare(
            owner,
            response.id,
            position,
            frame_px,
            scale,
            frame.corner_radius,
        )?;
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
    // Keep the inside stroke on the fixed viewport edge on progress redraws,
    // even if fractional rounding has shifted the far edge by a pixel.
    shapes.mutate_shape(egui::layers::ShapeIdx(0), |entry| {
        let shape = match &mut entry.shape {
            egui::Shape::Vec(parts) => parts.last_mut(),
            other => Some(other),
        };
        if let Some(egui::Shape::Rect(frame)) = shape {
            if frame.rect == rect {
                frame.rect = egui::Rect::from_min_size(rect.min, ui.max_rect().size());
            }
        }
    });
    // Translate the clips together with the shapes, including the scroll areas.
    shapes.transform(egui::emath::TSTransform::from_translation(
        -rect.min.to_vec2(),
    ));
    let layer = egui::LayerId::new(egui::Order::Foreground, ui.id());
    ui.ctx().graphics_mut(|g| *g.entry(layer) = shapes);
}

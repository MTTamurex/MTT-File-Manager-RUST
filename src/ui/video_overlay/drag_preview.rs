//! SetWindowRgn and the main swapchain reach the desktop independently. A
//! moving cutout can cover a border or expose the black background behind the
//! video. Move the painted dialog or hover card as one HWND, leaving layout,
//! pointer capture and focus in egui.

use super::{DockedVideo, FileTooltip, VideoOverlay, WindowOverlay};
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

#[derive(Clone, Copy)]
enum Source<'a> {
    Drag(&'a egui::Response),
    Tooltip { content: u64, origin: egui::Pos2 },
}

/// Return the layer whose cutout is covered by the native preview.
pub(super) fn show(
    ctx: &egui::Context,
    owner: HWND,
    window: Option<WindowOverlay>,
    layers: &[egui::LayerId],
    video: Option<DockedVideo>,
) -> Option<egui::LayerId> {
    if ctx.embed_viewports() {
        return None;
    }
    let preview = native::active(owner);
    // A cached drag viewport belongs to its original handle through release.
    // A file tooltip follows hover alone and never takes pointer capture.
    let drag_handle = match preview {
        Some(p) if matches!(p.phase, Phase::Tooltip(_)) => None,
        Some(p) => Some(p.handle),
        None => ctx.dragged_id(),
    };
    let Some(handle) = drag_handle else {
        let video = video?;
        let tip = ctx.data(|data| data.get_temp::<FileTooltip>(super::video_id()))?;
        let rect = tip.window.frame.rect;
        // Once over the video, keep this card on the same surface until it
        // closes. Recreating it on every crossing skips or doubles a frame.
        if preview.is_none_or(|p| p.handle != tip.window.layer.id)
            && !video.rect.intersect(rect).is_positive()
        {
            return None;
        }
        // Cover the last in-window image while the main frame catches up.
        // A newly measured card can have an invisible sizing pass first.
        let origin = tip
            .previous
            .filter(|r| preview.is_none() && !video.rect.intersect(*r).is_positive())
            .map_or(rect.min, |r| r.min);
        let source = Source::Tooltip {
            content: tip.content,
            origin,
        };
        return present(ctx, owner, preview, tip.window, source).then_some(tip.window.layer);
    };
    let response = move_handle(ctx, handle)?;
    let layer = response.layer_id;
    let window = if let Some(window) = window.filter(|w| w.layer == layer) {
        window
    } else {
        if !layers.contains(&layer) {
            return None;
        }
        // read_response can describe the previous pass, or just the title.
        // Use the frame actually painted this pass, including its corners.
        let viewport = ctx.viewport_rect();
        ctx.graphics(|graphics| {
            let frame = super::painted_frame(graphics.get(layer)?, viewport)?;
            (frame.fill.a() > 0).then(|| WindowOverlay {
                layer,
                frame: VideoOverlay::new(frame),
                background: frame.fill.to_opaque(),
            })
        })?
    };
    present(ctx, owner, preview, window, Source::Drag(&response)).then_some(layer)
}

fn present(
    ctx: &egui::Context,
    owner: HWND,
    mut preview: Option<native::Preview>,
    window: WindowOverlay,
    source: Source<'_>,
) -> bool {
    let WindowOverlay {
        layer,
        frame,
        background,
    } = window;
    let rect = frame.rect;
    let (handle, phase, moving, origin) = match source {
        Source::Drag(r) => (r.id, Phase::Handoff, r.dragged(), rect.min),
        Source::Tooltip { content, origin } => (layer.id, Phase::Tooltip(content), true, origin),
    };
    if !moving && preview.is_none() {
        return false;
    }
    let scale = ctx.pixels_per_point();
    let frame_px = (rect.max * scale).round() - (rect.min * scale).round();
    if let Some(p) = &mut preview {
        if !p.fits(rect.size(), scale)
            && !(moving && p.resize(frame_px, scale, frame.corner_radius))
        {
            return false;
        }
    }
    let id = viewport_id();
    let Some(position) = native::position(owner, origin, scale) else {
        return false;
    };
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
    if let Some(mut preview) = preview {
        let followed = match source {
            Source::Drag(response) => follow_drag(ctx, response, preview, position),
            Source::Tooltip { .. } => {
                preview.handle = handle;
                native::move_to(preview.hwnd, position) && preview.set_phase(phase)
            }
        };
        if !followed {
            return false;
        }
        let resuming = preview.phase == Phase::Cloaked;
        let replace = moving && !resuming;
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
        // A fresh tooltip image can include a newly loaded thumbnail, changed
        // metadata or another step of the opening fade.
        if resuming || matches!(source, Source::Tooltip { .. }) && preview.phase != phase {
            preview.request_redraw();
        }
        if resuming {
            ctx.request_repaint();
        }
        // A fractionally rounded window can grow by a pixel on release.
        // Let the restored frame reach the screen before exposing that strip.
        return replace || (!moving && preview.size_px != frame_px);
    }

    // Keep the paint list available for fallback until the first present succeeds.
    let shapes = ctx.graphics_mut(|g| std::mem::take(g.entry(layer)));
    let builder = builder.with_position(egui::pos2(position.x as f32, position.y as f32) / scale);
    let painted = ctx.show_viewport_immediate(id, builder, |ui, class| {
        if class != egui::ViewportClass::Immediate {
            return None;
        }
        let preview = native::prepare(
            owner,
            handle,
            position,
            frame_px,
            scale,
            frame.corner_radius,
        )?;
        paint(ui, &shapes, rect, background);
        Some(preview)
    });
    if painted.is_some_and(|p| p.set_phase(phase)) {
        ctx.request_repaint();
        // A dialog keeps its original cutout during handoff. A tooltip
        // never needs one, including on its first frame over video.
        if matches!(source, Source::Tooltip { .. }) {
            return true;
        }
    }
    ctx.graphics_mut(|g| *g.entry(layer) = shapes);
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

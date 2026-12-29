use eframe::egui::{self, epaint::RectShape, layers::PaintList, Shape};
use windows::Win32::Foundation::HWND;

#[cfg(target_os = "windows")]
mod drag_preview;
#[cfg(target_os = "windows")]
pub(crate) use drag_preview::repaint_drag_preview_after;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoOverlay {
    pub rect: egui::Rect,
    pub corner_radius: f32,
    pub round_to_pixels: bool,
}

impl VideoOverlay {
    fn new(frame: &RectShape) -> Self {
        Self::rounded(frame.rect, frame.corner_radius, false)
    }

    fn rounded(rect: egui::Rect, radius: egui::CornerRadius, round_to_pixels: bool) -> Self {
        Self {
            rect,
            corner_radius: radius.nw.max(radius.ne).max(radius.sw).max(radius.se) as f32,
            round_to_pixels,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WindowOverlay {
    layer: egui::LayerId,
    frame: VideoOverlay,
    background: egui::Color32,
}

impl WindowOverlay {
    /// Capture the frame after laying out the body. A centered pivot can move
    /// the area's reported bounds during resize, after the frame was painted.
    pub(crate) fn from_body(
        ui: &egui::Ui,
        frame: egui::Frame,
        background: egui::Color32,
    ) -> Option<Self> {
        let rect = frame.widget_rect(ui.min_rect());
        ui.is_rect_visible(rect).then(|| Self {
            layer: ui.layer_id(),
            // Frame paints an inside stroke snapped to the nearest pixel.
            frame: VideoOverlay::rounded(rect, frame.corner_radius, true),
            background,
        })
    }
}

/// The docked video and the layer it is laid out in: the main window, or the
/// details panel while auto-hide draws it over the content.
#[derive(Clone, Copy)]
struct DockedVideo {
    rect: egui::Rect,
    layer: egui::LayerId,
}

impl DockedVideo {
    fn covered_by(&self, frame: &RectShape) -> bool {
        frame.fill.a() > 0 && self.rect.intersect(frame.rect).is_positive()
    }
}

fn video_id() -> egui::Id {
    egui::Id::new("docked_video")
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct FileTooltip {
    window: WindowOverlay,
    content: u64,
    previous: Option<egui::Rect>,
}

/// File views may paint before the panel has registered the video rectangle.
#[cfg(target_os = "windows")]
pub(crate) fn set_file_tooltip(ui: &egui::Ui, frame: egui::Frame, card: &impl std::hash::Hash) {
    let Some(window) = WindowOverlay::from_body(ui, frame, frame.fill) else {
        return;
    };
    // The popup has its own layer. Include live content and the opening fade,
    // but leave the pointer position out so a move can reuse the same image.
    let content = egui::util::hash((
        window.layer,
        card,
        frame.fill,
        frame.stroke.color,
        ui.opacity().to_bits(),
    ));
    ui.ctx().memory_mut(|memory| {
        // Area::end records this pass's position after the body returns.
        let previous = memory
            .area_rect(window.layer.id)
            .filter(|_| memory.areas().visible_last_frame(&window.layer));
        memory.data.insert_temp(
            video_id(),
            FileTooltip {
                window,
                content,
                previous,
            },
        );
    });
}

pub fn begin_frame(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        data.remove::<DockedVideo>(video_id());
        #[cfg(target_os = "windows")]
        data.remove::<FileTooltip>(video_id());
    });
}

pub fn set_video_rect(ui: &egui::Ui, rect: egui::Rect) {
    if rect.is_positive() {
        let layer = ui.layer_id();
        ui.data_mut(|data| data.insert_temp(video_id(), DockedVideo { rect, layer }));
    }
}

pub(crate) fn hover_text(response: &egui::Response, text: &str) {
    egui::Tooltip::for_enabled(response).show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(text);
    });
}

/// Windows, dialogs, notifications and auto-hidden sidebars above the video.
/// Tooltip order is left out: it is also used for drag feedback.
fn layers_above(ctx: &egui::Context, video: egui::LayerId) -> Vec<egui::LayerId> {
    ctx.memory(|memory| {
        // Back to front, but a layer added in this pass is still at the end.
        let position = memory.layer_ids().position(|layer| layer == video);
        memory
            .layer_ids()
            .enumerate()
            .filter(|(index, layer)| {
                layer.order < egui::Order::Tooltip
                    && memory.areas().is_visible(layer)
                    && (layer.order > video.order
                        || layer.order == video.order
                            && position.is_some_and(|position| *index > position))
            })
            .map(|(_, layer)| layer)
            .collect()
    })
}

/// The first shape of a floating layer is its frame, alone or after its
/// shadow. A modal paints its backdrop first, and a backdrop is no cutout:
/// it only dims the app.
fn painted_frame(shapes: &PaintList, viewport: egui::Rect) -> Option<&RectShape> {
    let mut frames = shapes.all_entries().map(|entry| match &entry.shape {
        Shape::Rect(frame) => Some(frame),
        Shape::Vec(parts) => match parts.as_slice() {
            [Shape::Rect(_shadow), Shape::Rect(frame)] => Some(frame),
            _ => None,
        },
        _ => None,
    });
    // Layout rounds a backdrop to whole pixels.
    let is_backdrop = |frame: &RectShape| frame.rect.expand(1.0).contains_rect(viewport);
    let first = frames.next()??;
    if is_backdrop(first) {
        frames.next()?
    } else {
        Some(first)
    }
}

/// Collect after layout, when the floating frames and the docked preview are known.
/// Native video covers the egui framebuffer, even with window effects off.
pub fn current_rects(
    ctx: &egui::Context,
    window: Option<WindowOverlay>,
    owner: Option<HWND>,
) -> Vec<VideoOverlay> {
    let video = ctx.data(|data| data.get_temp::<DockedVideo>(video_id()));
    let mut layers = video.map_or_else(Vec::new, |video| layers_above(ctx, video.layer));
    #[cfg(target_os = "windows")]
    let window = {
        let moving = owner.and_then(|owner| drag_preview::show(ctx, owner, window, &layers, video));
        if let Some(moving) = moving {
            layers.retain(|layer| *layer != moving);
        }
        window.filter(|w| Some(w.layer) != moving)
    };
    let Some(video) = video else {
        // A native preview can retain its previous bounds across a skipped layout.
        // The docked surface checks these against its actual bounds before clipping.
        return window.into_iter().map(|window| window.frame).collect();
    };
    let mut overlays = Vec::new();
    crate::ui::theme::effects::visit_popup_frames(ctx, |frame, shadow| {
        let Shape::Rect(frame) = frame else {
            return;
        };
        if !video.covered_by(frame) {
            return;
        }
        // A blurred shadow cannot cross the native window boundary. Suppress
        // just this frame's shadow without changing the shared egui style.
        if let Some(shadow) = shadow {
            shadow.fill = egui::Color32::TRANSPARENT;
        }
        overlays.push(VideoOverlay::new(frame));
    });
    if let Some(window) = window {
        // A window that supplies its own geometry need not paint its frame first.
        layers.retain(|layer| *layer != window.layer);
        if video.rect.intersect(window.frame.rect).is_positive() {
            overlays.push(window.frame);
        }
    }
    let viewport = ctx.viewport_rect();
    for layer in layers {
        let Some(mut overlay) = ctx.graphics(|graphics| {
            painted_frame(graphics.get(layer)?, viewport)
                .filter(|frame| video.covered_by(frame))
                .map(VideoOverlay::new)
        }) else {
            continue;
        };
        // Match the native preview's pixel bounds when the inside stroke
        // returns to the main window, including at fractional DPI.
        overlay.round_to_pixels = ctx
            .read_response(layer.id.with("move"))
            .is_some_and(|r| r.sense.senses_drag());
        overlays.push(overlay);
    }
    // Layer ids come from a set. Keep the native region cache stable, and
    // count a popup found by both searches once.
    overlays.sort_unstable_by(|a, b| {
        a.rect
            .left()
            .total_cmp(&b.rect.left())
            .then_with(|| a.rect.top().total_cmp(&b.rect.top()))
            .then_with(|| a.rect.right().total_cmp(&b.rect.right()))
            .then_with(|| a.rect.bottom().total_cmp(&b.rect.bottom()))
            .then_with(|| a.corner_radius.total_cmp(&b.corner_radius))
    });
    overlays.dedup();
    overlays
}

#[cfg(test)]
mod tests;

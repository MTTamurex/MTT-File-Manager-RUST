use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui;
use eframe::egui::scroll_area::ScrollBarVisibility;
use rust_i18n::t;

use super::status_bar::ZOOM_STEP;

fn image_interaction_sense(can_pan: bool) -> egui::Sense {
    if can_pan {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    }
}

fn take_zoom_wheel_delta(ui: &mut egui::Ui) -> f32 {
    let wheel_delta = ui.input(|i| i.smooth_scroll_delta().y);
    if wheel_delta.abs() > f32::EPSILON {
        // ScrollArea handles wheel input after its content closure.
        ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
    }
    wheel_delta
}

impl super::DedicatedImageViewerApp {
    pub(super) fn render_center(&mut self, root_ui: &mut egui::Ui) {
        // No inner margin: the image gets every point between the bars.
        let canvas = egui::Frame::new().fill(root_ui.visuals().panel_fill);
        egui::CentralPanel::default()
            .frame(canvas)
            .show(root_ui, |ui| {
                // Prefer the current GIF animation frame; fall back to static texture.
                // Clone is cheap: egui::TextureHandle is reference-counted.
                let active_tex: Option<egui::TextureHandle> =
                    if let Some(anim) = &self.gif_animation {
                        anim.textures.get(anim.current_frame).cloned()
                    } else {
                        self.texture.clone()
                    };

                if let Some(tex) = active_tex {
                    // egui layout works in points, while texture size is in pixels.
                    // Convert first to avoid implicit upscale on high-DPI monitors.
                    let pixels_per_point = ui.ctx().pixels_per_point().max(f32::EPSILON);
                    let tex_size_raw = tex.size_vec2() / pixels_per_point;
                    let viewport_size = ui.available_size();

                    // Swap width/height for 90/270 rotation so fit-to-window
                    // uses the post-rotation display dimensions.
                    let tex_size = if self.rotation == 90 || self.rotation == 270 {
                        egui::vec2(tex_size_raw.y, tex_size_raw.x)
                    } else {
                        tex_size_raw
                    };

                    // Fit-to-window only downscales; 100% remains the native image
                    // size, which keeps the reported zoom intuitive.
                    let fit_scale = if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
                        1.0
                    } else {
                        let sx = viewport_size.x / tex_size.x;
                        let sy = viewport_size.y / tex_size.y;
                        sx.min(sy).min(1.0)
                    };

                    self.fit_scale = fit_scale;
                    let draw_size = tex_size * fit_scale * self.zoom_factor;
                    self.zoom_percent_display = fit_scale * self.zoom_factor * 100.0;

                    // Drag-to-pan only makes sense while the image overflows the
                    // viewport (i.e. scrollbars would be shown).
                    let can_pan = draw_size.x > viewport_size.x || draw_size.y > viewport_size.y;

                    // No custom scroll_bar_rect: a zero-height rect (as previously
                    // used to pin the horizontal bar to the bottom) degenerates the
                    // VERTICAL bar's position mapping in egui, panicking
                    // ("min > max" in f32::clamp) the moment the vertical bar is
                    // pressed and freezing the viewer window. The default rect
                    // (inner_rect) places both bars correctly on the panel edges.
                    let output = egui::ScrollArea::both()
                        .id_salt("image_viewer_center_scroll")
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            let canvas_size = egui::vec2(
                                draw_size.x.max(viewport_size.x),
                                draw_size.y.max(viewport_size.y),
                            );
                            // Ensure content size is allowed to exceed viewport on both axes,
                            // so horizontal and vertical scrollbars can appear when needed.
                            ui.set_min_size(canvas_size);
                            let (canvas_rect, _) =
                                ui.allocate_at_least(canvas_size, egui::Sense::hover());

                            let image_rect =
                                egui::Rect::from_center_size(canvas_rect.center(), draw_size);

                            // Click = zoom in/out; drag = pan only when there is
                            // actually scrollable image content.
                            let image_sense = if self.crop_is_active() {
                                egui::Sense::drag()
                            } else {
                                image_interaction_sense(can_pan)
                            };

                            let response = if self.rotation != 0 {
                                let resp = ui.interact(
                                    image_rect,
                                    ui.id().with("image_viewer_rotated"),
                                    image_sense,
                                );
                                Self::paint_rotated_image(
                                    ui.painter(),
                                    image_rect,
                                    tex.id(),
                                    self.rotation,
                                );
                                resp
                            } else {
                                let image = egui::Image::new(&tex)
                                    .fit_to_exact_size(draw_size)
                                    .sense(image_sense);
                                ui.put(image_rect, image)
                            };

                            self.interact_with_crop(&response, image_rect, ui);

                            // Grabbing hand while panning; open hand whenever the
                            // image overflows and can be dragged.
                            if !self.crop_is_active() && response.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            } else if !self.crop_is_active() && response.hovered() && can_pan {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }

                            if response.hovered() && !self.crop_is_active() {
                                let wheel_delta = take_zoom_wheel_delta(ui);
                                if wheel_delta.abs() > f32::EPSILON {
                                    // Granular zoom: track wheel delta continuously.
                                    let factor = 1.0 + wheel_delta * 0.0015;
                                    if factor > 0.0 {
                                        self.zoom_by(factor);
                                    }
                                }

                                let left_click = ui.input(|i| {
                                    i.pointer.button_clicked(egui::PointerButton::Primary)
                                });
                                if left_click {
                                    self.zoom_by(ZOOM_STEP);
                                }

                                let right_click = ui.input(|i| {
                                    i.pointer.button_clicked(egui::PointerButton::Secondary)
                                });
                                if right_click {
                                    self.zoom_by(1.0 / ZOOM_STEP);
                                }
                            }

                            if can_pan && response.dragged() && !self.crop_is_active() {
                                response.drag_delta()
                            } else {
                                egui::Vec2::ZERO
                            }
                        });

                    // Drag-to-pan: egui registers the ScrollArea's built-in
                    // background drag widget BEFORE the content, so the image
                    // widget above would always steal the press. Instead the image
                    // itself reports the drag delta, which is applied to the
                    // scroll area's persisted offset (loaded at the start of the
                    // next frame and clamped to the valid range by the ScrollArea).
                    let pan_delta = output.inner;
                    if pan_delta != egui::Vec2::ZERO {
                        // Must match the ScrollArea's own id exactly: its builder
                        // hashes the string into an IdSalt, and `Id::with` hashes
                        // that salt once more.
                        let scroll_id =
                            ui.make_persistent_id(egui::IdSalt::new("image_viewer_center_scroll"));
                        if let Some(mut state) = egui::scroll_area::State::load(ui.ctx(), scroll_id)
                        {
                            state.offset -= pan_delta;
                            state.store(ui.ctx(), scroll_id);
                        }
                    }
                } else if let Some(err) = &self.last_error {
                    self.zoom_percent_display = 100.0;
                    let color = theme::settings_colors(ui.ctx()).error;
                    canvas_message(ui, SettingsIcon::Warning, err, color);
                } else if self.sequence.entries.is_empty() {
                    self.zoom_percent_display = 100.0;
                    let color = theme::settings_colors(ui.ctx()).secondary;
                    canvas_message(ui, SettingsIcon::Image, &t!("imageviewer.no_image"), color);
                } else {
                    self.zoom_percent_display = 100.0;
                    ui.with_layout(
                        egui::Layout::centered_and_justified(egui::Direction::TopDown),
                        |ui| {
                            let available = ui.available_size();
                            ui.allocate_response(available, egui::Sense::hover());
                        },
                    );
                }
            });
    }
}

/// Icon and one line of text centred on the empty canvas.
fn canvas_message(ui: &mut egui::Ui, icon: SettingsIcon, text: &str, color: egui::Color32) {
    const ICON_SIZE: f32 = 32.0;
    const GAP: f32 = 10.0;
    let rect = ui.available_rect_before_wrap();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wrap_width = (rect.width() - 32.0).max(1.0);
    let galley = ui
        .painter()
        .layout(text.to_owned(), font, color, wrap_width);
    let top = rect.center().y - (ICON_SIZE + GAP + galley.size().y) / 2.0;
    settings_ui::paint_icon(
        ui.painter(),
        icon,
        egui::pos2(rect.center().x, top + ICON_SIZE / 2.0),
        ICON_SIZE,
        color,
    );
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x / 2.0,
        top + ICON_SIZE + GAP,
    );
    ui.painter().galley(text_pos, galley, color);
    ui.allocate_rect(rect, egui::Sense::hover());
}

#[cfg(test)]
#[path = "rendering_tests.rs"]
mod tests;

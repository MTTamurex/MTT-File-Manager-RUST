use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoOverlay {
    pub rect: egui::Rect,
    pub corner_radius: f32,
}

fn video_rect_id() -> egui::Id {
    egui::Id::new("docked_video_rect")
}

pub fn begin_frame(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<egui::Rect>(video_rect_id()));
}

pub fn set_video_rect(ctx: &egui::Context, rect: egui::Rect) {
    if rect.is_positive() {
        ctx.data_mut(|data| data.insert_temp(video_rect_id(), rect));
    }
}

pub(crate) fn hover_text(response: &egui::Response, text: &str) {
    egui::Tooltip::for_enabled(response).show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(text);
    });
}

/// Collect after layout, when both the popup and the docked preview are known.
/// Native video covers the egui framebuffer, even with window effects off.
pub fn current_rects(ctx: &egui::Context) -> Vec<VideoOverlay> {
    let Some(video) = ctx.data(|data| data.get_temp::<egui::Rect>(video_rect_id())) else {
        return Vec::new();
    };
    let mut overlays = Vec::new();
    crate::ui::theme::effects::visit_popup_frames(ctx, |frame, shadow| {
        let egui::Shape::Rect(frame) = frame else {
            return;
        };
        if frame.fill.a() == 0 || !video.intersect(frame.rect).is_positive() {
            return;
        }
        // A blurred shadow cannot cross the native window boundary. Suppress
        // just this frame's shadow without changing the shared egui style.
        if let Some(shadow) = shadow {
            shadow.fill = egui::Color32::TRANSPARENT;
        }
        let radius = frame.corner_radius;
        overlays.push(VideoOverlay {
            rect: frame.rect,
            corner_radius: radius.nw.max(radius.ne).max(radius.sw).max(radius.se) as f32,
        });
    });
    // Layer ids come from a set. Keep the native region cache stable.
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
mod tests {
    use super::*;

    #[test]
    fn only_popups_crossing_video_lose_their_shadow_in_the_same_pass() {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_popup_style(&ctx);
        let shadow = ctx.global_style().visuals.popup_shadow;
        for video in [None, Some(30.), Some(240.), None] {
            let mut overlays = Vec::new();
            let output = ctx.run_ui(egui::RawInput::default(), |_| {
                begin_frame(&ctx);
                for x in [30, 240] {
                    egui::Area::new(egui::Id::new(x))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(x as f32, 30.))
                        .fade_in(false)
                        .show(&ctx, |ui| {
                            crate::ui::theme::effects::popup_frame(ui).show(ui, |ui| {
                                ui.set_min_size(egui::vec2(100., 40.));
                            });
                        });
                }
                if let Some(x) = video {
                    set_video_rect(
                        &ctx,
                        egui::Rect::from_min_size(egui::pos2(x, 30.), egui::Vec2::splat(60.)),
                    );
                }
                overlays = current_rects(&ctx);
            });
            assert_eq!(ctx.global_style().visuals.popup_shadow, shadow);
            assert_eq!(overlays.first().map(|cut| cut.rect.left()), video);
            let mut visible_shadows = 0;
            for entry in output.shapes {
                if let egui::Shape::Vec(parts) = entry.shape {
                    if let [egui::Shape::Rect(s), egui::Shape::Rect(body)] = parts.as_slice() {
                        assert_eq!(s.fill.a() == 0, Some(body.rect.left()) == video);
                        visible_shadows += usize::from(s.fill.a() > 0);
                    }
                }
            }
            if video.is_some() {
                assert_eq!(visible_shadows, 1);
            }
        }
    }
}

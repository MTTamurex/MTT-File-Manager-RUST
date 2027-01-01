use super::Gallery;
use crate::ui::views::grid_view::{
    item_renderer, loading, prefetch::GroupedPrefetchCandidate, GridViewContext,
};
use crate::ui::views::group_header::{render_group_header, GROUP_HEADER_HEIGHT};
use eframe::egui::{self, Rect};

impl Gallery {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui::views::grid_view) fn render(
        &self,
        ui: &mut egui::Ui,
        ctx: &mut GridViewContext,
        origin: egui::Pos2,
        scrolling: bool,
        clicked: &mut Option<usize>,
        double_clicked: &mut Option<usize>,
        secondary_clicked: &mut Option<usize>,
        toggled: &mut Option<super::GroupKey>,
        prefetch: &mut Vec<GroupedPrefetchCandidate>,
    ) {
        let clip = ui.clip_rect().translate(-origin.to_vec2());
        // The bridge snapshots the other panel's loads only when the queue
        // was already over the threshold at the start of this frame.
        let cleanup = loading::needs_loading_cleanup(ctx.loading_at_start);
        let padding = ctx.layout.padding;
        let first = self
            .sections
            .partition_point(|s| s.top + GROUP_HEADER_HEIGHT <= clip.top());
        for (idx, section) in self.sections.iter().enumerate().skip(first) {
            if section.top >= clip.bottom() {
                break;
            }
            let group = &ctx.group_projection.sections[idx];
            let header = Rect::from_min_size(
                origin + egui::vec2(padding, section.top),
                egui::vec2((self.width - padding).max(0.0), GROUP_HEADER_HEIGHT),
            );
            if render_group_header(
                ui,
                header,
                &group.key,
                group.item_indices.len(),
                section.collapsed,
            )
            .clicked()
            {
                *toggled = Some(group.key.clone());
            }
        }

        let visible = self.visible(clip.top(), clip.bottom());
        if !visible.is_empty() {
            ctx.scroll_predictor.update(visible.start, visible.end - 1);
            if self.retained_rows.as_ref().is_some_and(|rows| {
                rows.is_empty() || rows.end <= visible.start || rows.start >= visible.end
            }) {
                ui.painter().text(
                    ui.clip_rect().center(),
                    egui::Align2::CENTER_CENTER,
                    rust_i18n::t!("panels.loading"),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                );
            }
        }
        let mut min = usize::MAX;
        let mut max = 0;
        for pos in visible.clone() {
            let index = self.index(pos);
            let rect = self.rects[pos].translate(origin.to_vec2());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let item = &ctx.items[index];
            min = min.min(index);
            max = max.max(index);
            if self.order.is_some() {
                ctx.visible_group_paths.push((index, item.path.clone()));
            }
            if !self.can_paint(pos) {
                continue;
            }
            item_renderer::render_grid_item(
                ui,
                index,
                pos,
                item,
                rect,
                ctx,
                clicked,
                double_clicked,
                secondary_clicked,
                scrolling,
                true,
            );
        }
        *ctx.visible_index_range = (min != usize::MAX).then_some((min, max));

        if ctx.low_res_thumbnails_while_scrolling && !scrolling && !ctx.is_recycle_bin_view {
            let margin = ctx.layout.item_size.y;
            let near = self.visible(clip.top() - margin, clip.bottom() + margin);
            for pos in (near.start..visible.start).chain(visible.end..near.end) {
                let rect = self.rects[pos];
                prefetch.push(GroupedPrefetchCandidate {
                    item_index: self.index(pos),
                    visual_index: pos,
                    distance: (clip.top() - rect.bottom()).max(rect.top() - clip.bottom()),
                });
            }
        }
        if cleanup {
            if self.order.is_none() {
                // Include adjacent items even when a row is wider than the
                // fixed-column cleanup margin.
                let margin = ctx.layout.item_size.y;
                let near = self.visible(clip.top() - margin, clip.bottom() + margin);
                loading::cleanup_rows(ctx, near, 1);
            } else {
                loading::cleanup_grouped(ctx, prefetch);
            }
        }
    }
}

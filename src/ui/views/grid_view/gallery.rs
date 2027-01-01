//! Gallery positions are in content coordinates, in visual order. Painting,
//! keyboard navigation and rectangle selection all read the same snapshot.
use crate::application::grouping::{GroupKey, GroupProjection};
use crate::ui::cache::FxHashSet;
use crate::ui::components::item_slot::layout::GridLayout;
use crate::ui::views::group_header::{GROUP_GAP, GROUP_HEADER_HEIGHT};
use crate::ui::views::rectangle_selection::{
    rects_intersect, GroupedProjectionIdentity, GroupedRectangleSection,
};
use eframe::egui::{self, Rect, Vec2};
use std::ops::Range;
use std::sync::Arc;

mod cache;
mod navigation;
mod render;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
struct Section {
    positions: Range<usize>,
    collapsed: bool,
    top: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Gallery {
    pub(crate) width: f32,
    pub(crate) height: f32,
    rects: Vec<Rect>,
    // During a jump we still need the full geometry for the scrollbar. Only
    // rows carried over from the previous view can be painted or hit yet.
    retained_rows: Option<Range<usize>>,
    sections: Vec<Section>,
    // The ungrouped case is already in listing order.
    order: Option<Arc<[usize]>>,
    identity: Option<GroupedProjectionIdentity>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sizing {
    width: f32,
    gap: f32,
    trim: Vec2,
    target: f32,
}

impl Sizing {
    fn new(layout: GridLayout, width: f32) -> Self {
        Self {
            width,
            gap: layout.padding,
            trim: layout.gallery_trim(),
            target: layout.gallery_target_height(),
        }
    }
}

impl Gallery {
    fn project(count: usize, groups: &GroupProjection, collapsed: &FxHashSet<GroupKey>) -> Self {
        if !groups.is_grouped() {
            return Self {
                rects: vec![Rect::NOTHING; count],
                ..Self::default()
            };
        }
        let mut gallery = Self::default();
        let mut order = Vec::new();
        let mut sources = Vec::new();
        for group in &groups.sections {
            let start = order.len();
            let collapsed = collapsed.contains(&group.key);
            if !collapsed {
                order.extend(group.item_indices.iter().copied().filter(|&i| i < count));
                sources.push(GroupedRectangleSection {
                    item_indices: group.item_indices.clone(),
                    origin: egui::Pos2::ZERO,
                });
            }
            gallery.sections.push(Section {
                positions: start..order.len(),
                collapsed,
                top: 0.0,
            });
        }
        gallery.rects.resize(order.len(), Rect::NOTHING);
        gallery.order = Some(order.into());
        gallery.identity = Some(GroupedProjectionIdentity::new(sources.into(), count));
        gallery
    }

    pub(crate) fn grouped_order(&self) -> Option<(Arc<[usize]>, GroupedProjectionIdentity)> {
        Some((self.order.clone()?, self.identity.clone()?))
    }

    fn index(&self, position: usize) -> usize {
        self.order
            .as_ref()
            .map_or(position, |order| order[position])
    }

    fn position(&self, index: usize) -> Option<usize> {
        match &self.order {
            Some(order) => self.sections.iter().find_map(|section| {
                order[section.positions.clone()]
                    .binary_search(&index)
                    .ok()
                    .map(|offset| section.positions.start + offset)
            }),
            None => (index < self.rects.len()).then_some(index),
        }
    }

    pub(crate) fn item_rect(&self, index: usize) -> Option<Rect> {
        self.position(index).map(|pos| self.rects[pos])
    }

    fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let first = self.rects.partition_point(|r| r.bottom() <= top);
        let end = self.rects.partition_point(|r| r.top() < bottom);
        first..end.max(first)
    }

    pub(crate) fn hits(&self, selection: Rect) -> FxHashSet<usize> {
        self.visible(selection.top(), selection.bottom())
            .filter(|&pos| self.can_paint(pos) && rects_intersect(selection, self.rects[pos]))
            .map(|pos| self.index(pos))
            .collect()
    }

    fn can_paint(&self, pos: usize) -> bool {
        self.retained_rows
            .as_ref()
            .is_none_or(|rows| rows.contains(&pos))
    }

    fn arrange(&mut self, sizing: Sizing, ratios: &[f32]) {
        self.reflow(sizing, ratios, 0..self.rects.len(), 0..0);
    }

    fn reflow(
        &mut self,
        sizing: Sizing,
        ratios: &[f32],
        changed: Range<usize>,
        painted: Range<usize>,
    ) {
        self.width = sizing.width;
        if self.sections.is_empty() {
            self.height =
                arrange_rows(&mut self.rects, ratios, None, sizing, 0.0, changed, painted);
            return;
        }
        let mut y = 0.0;
        for section in &mut self.sections {
            section.top = y;
            y += GROUP_HEADER_HEIGHT;
            if !section.collapsed {
                let range = section.positions.clone();
                let local = changed.start.saturating_sub(range.start)
                    ..changed.end.saturating_sub(range.start);
                let keep = painted.start.saturating_sub(range.start)
                    ..painted.end.min(range.end).saturating_sub(range.start);
                y = arrange_rows(
                    &mut self.rects[range.clone()],
                    ratios,
                    self.order.as_ref().map(|order| &order[range]),
                    sizing,
                    y,
                    local,
                    keep,
                );
            }
            y += GROUP_GAP;
        }
        self.height = y;
    }
}

/// Move a span of already measured rows when only their vertical origin changed.
fn shift_rows(rects: &mut [Rect], top: f32, gap: f32) -> f32 {
    let Some(first) = rects.first() else {
        return top;
    };
    let shift = top - first.top();
    if shift != 0.0 {
        for rect in rects.iter_mut() {
            rect.min.y += shift;
            rect.max.y += shift;
        }
    }
    rects.last().unwrap().bottom() + gap
}

/// Break a row on the side of the target height which needs less resizing.
/// Reserve a minimum caption width and badge height for extreme aspect ratios;
/// the renderer fits the entire image even in these cases.
fn arrange_rows(
    rects: &mut [Rect],
    ratios: &[f32],
    order: Option<&[usize]>,
    sizing: Sizing,
    mut y: f32,
    changed: Range<usize>,
    painted: Range<usize>,
) -> f32 {
    let Sizing {
        width,
        gap,
        trim,
        target,
    } = sizing;
    let span = (width - 2.0 * gap - trim.x).max(1.0);
    let target = target.min(span);
    let min_height = 64.0_f32.min(target);
    let min_width = 56.0_f32.min(target);
    let ratio = |i: usize| {
        let idx = order.map_or(i, |indices| indices[i]);
        ratios[idx].clamp(min_width / target, span / min_height)
    };
    y += gap;
    if changed.start >= rects.len() || changed.end == 0 {
        return shift_rows(rects, y, gap);
    }
    // A row break depends on the first item that did not fit. Reconsider
    // the preceding row as well when its neighbour's aspect becomes known.
    let mut first = rects.partition_point(|r| r.top() < rects[changed.start].top());
    if first > 0 {
        first = rects.partition_point(|r| r.top() < rects[first - 1].top());
        y = shift_rows(&mut rects[..first], y, gap);
    }
    let fit_row = |range: Range<usize>, backwards: bool| {
        let mut count = 0;
        let mut sum = 0.0;
        let mut narrowest = f32::INFINITY;
        let mut height = target;
        while count < range.len() {
            let index = if backwards {
                range.end - 1 - count
            } else {
                range.start + count
            };
            let aspect = ratio(index);
            let available = span - count as f32 * (trim.x + gap);
            let fit = available / (sum + aspect);
            narrowest = narrowest.min(aspect);
            if count > 0
                && (fit < min_height
                    || fit * narrowest < min_width
                    || (fit < target && target - fit > height - target))
            {
                break;
            }
            height = fit;
            sum += aspect;
            count += 1;
            if height <= target {
                break;
            }
        }
        // A sparse final row stays left aligned at the requested zoom.
        let limit = if count == range.len() {
            target
        } else {
            target * 1.25
        };
        (count, height.min(limit))
    };
    let place = |row: &mut [Rect], start: usize, top: f32, height: f32| {
        let mut x = gap;
        for (offset, rect) in row.iter_mut().enumerate() {
            let size = egui::vec2(height * ratio(start + offset), height) + trim;
            *rect = Rect::from_min_size(egui::pos2(x, top), size);
            x += size.x + gap;
        }
    };
    // After a jump, a new width above the screen can otherwise change every
    // visible row break. Pack the newly measured rows up to the painted edge,
    // keeping the files within each row in their normal left-to-right order.
    if !painted.is_empty() && changed.start < painted.start {
        let edge = painted.start;
        let mut end = edge;
        let mut top = 0.0;
        while end > first {
            let (count, height) = fit_row(first..end, true);
            top -= height + trim.y + gap;
            place(&mut rects[end - count..end], end - count, top, height);
            end -= count;
        }
        y = shift_rows(&mut rects[first..edge], y, gap);
        if changed.end <= edge {
            return shift_rows(&mut rects[edge..], y, gap);
        }
        first = edge;
    }
    // Reads may finish on both sides in the same frame. A row packed from
    // the bottom can have a different break if laid out again from the top.
    if !painted.is_empty() && first < painted.end {
        y = shift_rows(&mut rects[first..painted.end], y, gap);
        first = painted.end;
    }
    while first < rects.len() {
        let (count, height) = fit_row(first..rects.len(), false);
        let end = first + count;
        // At a matching old row break past the changed items, every remaining
        // width, height and line break is reusable.
        let reuse_tail =
            end >= changed.end && end < rects.len() && rects[end - 1].top() != rects[end].top();
        place(&mut rects[first..end], first, y, height);
        y += height + trim.y + gap;
        if reuse_tail {
            return shift_rows(&mut rects[end..], y, gap);
        }
        first = end;
    }
    y
}

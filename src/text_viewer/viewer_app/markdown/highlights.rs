//! Locate matches using the same CommonMark layout as the reading view.
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use eframe::egui;
use egui_commonmark::CommonMarkCache;

use super::super::search::{adjust_match_scroll, match_color, TextSearchState};
use super::MarkdownDocument;

mod glyphs;

pub(super) type Highlights = HashMap<usize, BlockHighlights>;

#[derive(Default)]
pub(super) struct BlockHighlights {
    current: Option<u32>,
    current_rect: Option<egui::Rect>,
    labels: Vec<MatchedLabel>,
    marks: Vec<Mark>,
}

struct MatchedLabel {
    start: usize,
    pos: egui::Vec2,
    galley: Arc<egui::Galley>,
}

struct Mark {
    rect: egui::Rect,
    current: bool,
}

impl MarkdownDocument {
    pub(super) fn show_highlights(
        &mut self,
        ui: &mut egui::Ui,
        cache: &mut CommonMarkCache,
        source: &str,
        origin: egui::Pos2,
        viewport: egui::Rect,
        search: &mut TextSearchState,
    ) {
        let (Some(text), Some(current), Some(layout)) =
            (&self.search_text, search.current_offset(), &self.layout)
        else {
            self.highlights.clear();
            return;
        };
        search.visible_markdown_match = None;
        let visible = self.visible_blocks(viewport);
        let active_block = text.block_at(current);
        let jump = search.scroll_to_markdown_match;
        let extra = (jump && !visible.contains(&active_block)).then_some(active_block);
        self.highlights.retain(|index, _| visible.contains(index));

        for index in visible.chain(extra) {
            let active = (index == active_block).then_some(current);
            let pos = origin + egui::vec2(0.0, self.offsets[index]);
            if self
                .highlights
                .get(&index)
                .is_none_or(|block| block.current != active)
            {
                let range = text.block_range(index);
                let mut block = self.highlights.remove(&index);
                let mut matches = search.matches_in(range.clone()).peekable();
                if block.is_none() && matches.peek().is_some() {
                    let markdown = self.block(source, index);
                    let bounds =
                        egui::Rect::from_min_size(pos, egui::vec2(layout.width, f32::INFINITY));
                    let shapes = measure_block(ui, cache, &markdown, bounds, index);
                    // A new table has no labels during its first sizing pass,
                    // even if egui has already used up this frame's passes.
                    if ui.ctx().output(|output| output.requested_discard()) {
                        ui.ctx().request_repaint();
                        return;
                    }
                    let labels = locate_labels(&shapes, pos, &text.content, range.clone(), matches);
                    block = Some(BlockHighlights {
                        labels,
                        ..Default::default()
                    });
                }
                let mut block = block.unwrap_or_default();
                block.highlight(active, search.matches_in(range));
                self.highlights.insert(index, block);
            }
            let block = &self.highlights[&index];
            if index == active_block {
                if let Some(target) = block.scroll_target(viewport.size()) {
                    let target = target.translate(egui::vec2(0.0, self.offsets[index]));
                    let dy = adjust_match_scroll(ui, viewport.height(), target);
                    if jump {
                        ui.scroll_to_rect(
                            target.translate(origin.to_vec2() + egui::vec2(0.0, dy)),
                            Some(egui::Align::Center),
                        );
                    }
                }
                search.scroll_to_markdown_match = false;
            }
            for mark in &block.marks {
                let rect = mark.rect.translate(pos.to_vec2());
                if ui.is_rect_visible(rect) {
                    if mark.current {
                        let visible = rect.intersect(ui.clip_rect());
                        search.visible_markdown_match = Some(
                            search
                                .visible_markdown_match
                                .map_or(visible, |old| old.union(visible)),
                        );
                    }
                    ui.painter()
                        .rect_filled(rect, 1.0, match_color(mark.current));
                }
            }
        }
    }
}

// egui culls labels outside the viewport. Measure a matching block on a private,
// disabled layer to include every row, even in a long list or a wide table.
// Keep only matching text layouts so F3 can reuse them while the block is in view.
fn measure_block(
    ui: &mut egui::Ui,
    cache: &mut CommonMarkCache,
    markdown: &str,
    bounds: egui::Rect,
    index: usize,
) -> egui::layers::PaintList {
    let layer = egui::LayerId::new(egui::Order::Background, ui.id().with("markdown_search"));
    let mut measure = ui.new_child(
        egui::UiBuilder::new()
            // Reuse each table's grid at its screen position so egui recognizes
            // the same widget and uses the updated column widths after zooming.
            .id_salt(index)
            .layer_id(layer)
            .disabled()
            .max_rect(bounds),
    );
    measure.set_clip_rect(egui::Rect::EVERYTHING);
    measure.style_mut().interaction.selectable_labels = false;
    crate::ui::preview_panel::markdown_preview::show_markdown(
        &mut measure,
        cache,
        markdown,
        Some(bounds.width() as usize),
    );
    ui.ctx()
        .graphics_mut(|layers| std::mem::take(layers.entry(layer)))
}

impl BlockHighlights {
    fn scroll_target(&self, viewport: egui::Vec2) -> Option<egui::Rect> {
        // A phrase may span several styles, links or wrapped rows. Show all
        // of it when possible, or its beginning if it exceeds the viewport.
        let mut target = self.current_rect?;
        target.max = target.max.min(target.min + viewport);
        // A wide table enables horizontal scrolling for the whole document.
        // Keep ordinary paragraphs aligned with the left edge.
        if target.right() <= viewport.x {
            target.min.x = 0.0;
        }
        Some(target)
    }

    fn highlight(&mut self, current: Option<u32>, matches: impl Iterator<Item = Range<usize>>) {
        self.current = current;
        self.marks.clear();
        let mut matches = matches.peekable();
        let mut match_end = 0;
        let mut current_end = 0;
        for label in &self.labels {
            let pixel = 1.0 / label.galley.pixels_per_point;
            let mut run: Option<Mark> = None;
            glyphs::visit(&label.galley, |bytes, rect| {
                let byte = label.start + bytes.start;
                let end = label.start + bytes.end;
                while let Some(hit) = matches.next_if(|hit| hit.start < end) {
                    match_end = match_end.max(hit.end);
                    if current == Some(hit.start as u32) {
                        current_end = hit.end;
                    }
                }
                if byte >= match_end {
                    if let Some(mark) = run.take() {
                        self.marks.push(mark);
                    }
                    return;
                }
                let current = byte < current_end;
                let mut rect = rect.translate(label.pos);
                if rect.width() == 0.0 {
                    rect.max.x += pixel;
                }
                // Adjacent text offsets may land on different rows, or on
                // opposite sides of a right-to-left run.
                if run.as_ref().is_some_and(|mark| {
                    mark.current != current
                        || !mark.rect.y_range().contains(rect.center().y)
                        || mark.rect.left() > rect.right() + pixel
                        || rect.left() > mark.rect.right() + pixel
                }) {
                    self.marks.extend(run.take());
                }
                let mark = run.get_or_insert(Mark { rect, current });
                mark.rect = mark.rect.union(rect);
            });
            self.marks.extend(run);
        }
        self.current_rect = current.and_then(|_| {
            self.marks
                .iter()
                .filter(|mark| mark.current)
                .map(|mark| mark.rect)
                .reduce(egui::Rect::union)
        });
    }
}

fn locate_labels(
    shapes: &egui::layers::PaintList,
    origin: egui::Pos2,
    content: &str,
    range: Range<usize>,
    mut matches: std::iter::Peekable<impl Iterator<Item = Range<usize>>>,
) -> Vec<MatchedLabel> {
    let mut result = Vec::new();
    let mut cursor = range.start;
    for entry in shapes.all_entries() {
        let egui::Shape::Text(text) = &entry.shape else {
            continue;
        };
        let label = text.galley.text();
        let job = &text.galley.job;
        // egui centers its image error icon in a one-row box. CommonMark
        // puts the copy button in a zero-width slot. Exclude those widgets
        // even when the same symbol occurs literally in the document.
        match label {
            "" | "\n" => continue,
            "⚠" if job.halign == egui::Align::Center && job.wrap.max_rows == 1 => continue,
            "🗐" | "✔" if job.wrap.max_width == 0.0 => continue,
            _ => {}
        }
        let remaining = &content[cursor..range.end];
        let Some(skip) = label_offset(remaining, label, cursor == range.start) else {
            continue;
        };
        cursor += skip;
        while matches.next_if(|hit| hit.end <= cursor).is_some() {}
        let Some(hit) = matches.peek() else {
            break;
        };
        if hit.start < cursor + label.len() {
            result.push(MatchedLabel {
                start: cursor,
                pos: text.pos - origin,
                galley: Arc::clone(&text.galley),
            });
        }
        cursor += label.len();
    }
    result
}

fn label_offset(remaining: &str, label: &str, first: bool) -> Option<usize> {
    // Table padding and list indentation are separate egui labels. Never
    // consume the leading spaces of the next code span for those widgets.
    if (first || remaining.starts_with('\n')) && label.trim().is_empty() {
        return None;
    }
    if remaining.starts_with(label) {
        return Some(0);
    }
    // Skip separators but preserve any whitespace belonging to the label
    // itself, including blank lines inside a code block.
    let gap = remaining.len() - remaining.trim_start().len();
    let indent = label.len() - label.trim_start().len();
    let skip = gap.checked_sub(indent)?;
    remaining.get(skip..)?.starts_with(label).then_some(skip)
}

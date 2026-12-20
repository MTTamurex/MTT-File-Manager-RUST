use super::{search::TextSearchState, TextViewerApp};
use eframe::egui;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

mod highlights;
mod references;
mod search_text;

impl TextViewerApp {
    pub(super) fn show_markdown_content(&mut self, ui: &mut egui::Ui) {
        let scroll_id = egui::Id::new("text_viewer_markdown").with(&self.file_path);
        let font_scale = self.font_size / super::DEFAULT_FONT_SIZE;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            let style = ui.style_mut();
            for font_id in style.text_styles.values_mut() {
                font_id.size *= font_scale;
            }
            style.url_in_tooltip = true;
            self.markdown_document.show(
                ui,
                &mut self.markdown_cache,
                &self.content,
                scroll_id,
                &mut self.search,
            );
        });
    }
}

#[derive(Default)]
pub(super) struct MarkdownDocument {
    blocks: Vec<Range<usize>>,
    references: references::BlockReferences,
    has_tables: bool,
    offsets: Vec<f32>,
    layout: Option<LayoutKey>,
    font_change_pass: Option<u64>,
    width: f32,
    viewport_height: f32,
    pub(super) cancel_wheel_momentum: bool,
    search_text: Option<search_text::SearchText>,
    highlights: highlights::Highlights,
    pub(super) scroll_edge: Option<egui::Align>,
    #[cfg(test)]
    pub(super) rendered_blocks: Range<usize>,
}

#[derive(PartialEq)]
struct LayoutKey {
    width: f32,
    pixels_per_point: f32,
    text_styles: std::collections::BTreeMap<egui::TextStyle, egui::FontId>,
}

impl MarkdownDocument {
    pub(super) fn invalidate_after_font_change(&mut self, ctx: &egui::Context) {
        // set_fonts applies the new definitions at the start of the next pass.
        self.font_change_pass = Some(ctx.cumulative_pass_nr() + 1);
    }

    pub(super) fn search_input(&mut self, source: &str) -> (&str, &[u32]) {
        self.highlights.clear();
        let text = match self.search_text {
            Some(ref text) => text,
            None => self
                .search_text
                .insert(search_text::SearchText::new(source, self)),
        };
        (&text.content, &text.lines)
    }

    pub(super) fn clear_search(&mut self) {
        self.search_text = None;
        self.highlights.clear();
    }

    pub(super) fn new(source: &str) -> Self {
        let mut parser = Parser::new_ext(source, parser_options()).into_offset_iter();
        let mut references = references::BlockReferences::default();
        let mut blocks: Vec<Range<usize>> = Vec::new();
        let mut depth = 0usize;
        let mut start = 0;
        let mut last_item_end = None;
        let mut has_footnotes = false;
        let mut has_tables = false;
        while let Some((event, range)) = parser.next() {
            if depth == 0 {
                // Keep indentation so literal code stays code on the next pass.
                start = source[..range.start].trim_end_matches([' ', '\t']).len();
                // A reference definition can start a paragraph: without it,
                // a continuation such as "2. text" turns into a list.
                let end = blocks.last().map_or(0, |block| block.end);
                if source
                    .get(end..start)
                    .and_then(|gap| gap.lines().next_back())
                    .is_some_and(|line| !line.trim().is_empty())
                {
                    start = end;
                }
            }
            match event {
                Event::Start(tag) => {
                    has_footnotes |= matches!(tag, Tag::FootnoteDefinition(_));
                    has_tables |= matches!(tag, Tag::Table(_));
                    if let Tag::Link { id, .. } | Tag::Image { id, .. } = &tag {
                        if let Some(definition) = parser.reference_definitions().get(id) {
                            references.add(blocks.len(), definition.span.clone());
                        }
                    }
                    depth += 1;
                }
                Event::End(tag) => {
                    depth = depth.saturating_sub(1);
                    // A list's span can include subsequent link definitions
                    // and even a paragraph moved out of a definition list.
                    if depth == 1 && matches!(tag, TagEnd::Item | TagEnd::DefinitionListDefinition)
                    {
                        last_item_end = Some(range.end);
                    }
                    if depth == 0 {
                        blocks.push(start..last_item_end.take().unwrap_or(range.end));
                    }
                }
                _ if depth == 0 => blocks.push(start..range.end),
                _ => {}
            }
        }
        // Footnote references need document-wide parser context. Keep these
        // documents intact rather than silently turning references into plain text.
        if has_footnotes {
            blocks.clear();
            blocks.push(0..source.len());
            references = references::BlockReferences::default();
        }
        Self {
            blocks,
            references,
            has_tables,
            ..Default::default()
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        cache: &mut egui_commonmark::CommonMarkCache,
        source: &str,
        id: egui::Id,
        search: &mut TextSearchState,
    ) -> egui::Id {
        if self
            .font_change_pass
            .is_some_and(|pass| ui.ctx().cumulative_pass_nr() >= pass)
        {
            self.layout = None;
            self.font_change_pass = None;
        }
        let viewport_height = ui.available_height();
        // ScrollArea applies wheel motion after scroll_to_rect, even when
        // the wheel and the navigation key arrived in the same frame.
        let jumping = search.scroll_to_markdown_match || self.scroll_edge.is_some();
        self.cancel_wheel_momentum |=
            jumping && ui.input(|input| input.smooth_scroll_delta() != egui::Vec2::ZERO);
        egui::ScrollArea::both()
            .id_salt(id)
            .scroll_source(egui::scroll_area::ScrollSource {
                mouse_wheel: !self.cancel_wheel_momentum,
                ..Default::default()
            })
            .auto_shrink([false, false])
            .animated(!search.open && self.scroll_edge.is_none())
            .show_viewport(ui, |ui, viewport| {
                let width = ui.available_width().max(1.0);
                let layout = LayoutKey {
                    width,
                    pixels_per_point: ui.ctx().pixels_per_point(),
                    text_styles: ui.style().text_styles.clone(),
                };
                let measure = self.layout.as_ref() != Some(&layout);
                // A height-only resize can hide the active result without
                // invalidating any block layouts. Respect manual scrolling.
                let resized = measure || self.viewport_height != viewport_height;
                self.viewport_height = viewport_height;
                if resized && search.visible_markdown_match.is_some() {
                    search.scroll_to_markdown_match = true;
                }
                let visible = if measure {
                    // A grid uses row heights from its previous pass. After a
                    // font change, let it update before caching block offsets.
                    if self.has_tables
                        && !self.offsets.is_empty()
                        && self.layout.as_ref().is_none_or(|old| {
                            old.pixels_per_point != layout.pixels_per_point
                                || old.text_styles != layout.text_styles
                        })
                    {
                        ui.ctx().request_discard("Markdown table font changed");
                    }
                    self.highlights.clear();
                    self.offsets.clear();
                    self.offsets.push(0.0);
                    self.width = width;
                    0..self.blocks.len()
                } else {
                    self.visible_blocks(viewport)
                };
                #[cfg(test)]
                {
                    self.rendered_blocks = visible.clone();
                }
                let origin = ui.cursor().min;
                if !measure {
                    ui.add_space(self.offsets[visible.start]);
                }
                for index in visible {
                    ui.push_id(index, |ui| {
                        // A wide table can expand the parent. Subsequent blocks
                        // must wrap the same way when that table scrolls away.
                        ui.set_max_width(width);
                        crate::ui::preview_panel::markdown_preview::show_markdown(
                            ui,
                            cache,
                            &self.block(source, index),
                            Some(width as usize),
                        );
                    });
                    if measure {
                        self.offsets.push(ui.cursor().min.y - origin.y);
                        self.width = self.width.max(ui.min_rect().width());
                    }
                }
                let height = self.offsets.last().copied().unwrap_or(0.0);
                ui.set_min_size(egui::vec2(self.width, height));
                // A new table grid discards its first (sizing) pass, so heights
                // measured during it are not final: measure again next pass.
                if ui.ctx().output(|output| output.requested_discard()) {
                    self.layout = None;
                    self.offsets.clear();
                    if !ui.ctx().will_discard() {
                        ui.ctx().request_repaint();
                    }
                    return;
                }
                self.layout = Some(layout);
                let edge = self.scroll_edge.take();
                search.scroll_to_markdown_match &= edge.is_none();
                let recentering = resized && search.scroll_to_markdown_match;
                self.show_highlights(ui, cache, source, origin, viewport, search);
                if let Some(edge) = edge {
                    // The highlighted row was drawn before Ctrl+Home/End
                    // took effect. A resize must not scroll back to it.
                    search.visible_markdown_match = None;
                    let column = egui::Rect::from_min_size(origin, egui::vec2(0.0, height));
                    ui.scroll_to_rect(column, Some(edge));
                } else if recentering && search.visible_markdown_match.is_none() {
                    // The next frame may already have a different layout.
                    search.scroll_to_markdown_match = true;
                }
            })
            .id
    }

    fn visible_blocks(&self, viewport: egui::Rect) -> Range<usize> {
        let start = self
            .offsets
            .partition_point(|offset| *offset < viewport.min.y)
            .saturating_sub(1)
            .min(self.blocks.len());
        let end = self
            .offsets
            .partition_point(|offset| *offset <= viewport.max.y)
            .min(self.blocks.len());
        start..end.max(start)
    }
}

fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_complete_nested_blocks_and_reference_definitions() {
        let source = "# Title\n\n- first\n  - nested **text**\n- second\n\n```text\n# not a heading\n\nline\n```\n\n[reference][target]\n\n[target]: https://example.org \"Title\"\n";
        let document = MarkdownDocument::new(source);
        assert_eq!(document.blocks.len(), 4);
        assert!(source[document.blocks[1].clone()].contains("- second"));
        assert!(source[document.blocks[2].clone()].contains("# not a heading"));
        assert!(document
            .block(source, 3)
            .contains("[target]: https://example.org"));
    }

    #[test]
    fn footnotes_retain_document_wide_context() {
        let source = "# Title\n\nA note[^id].\n\n[^id]: Definition\n";
        let document = MarkdownDocument::new(source);
        assert_eq!(document.blocks, vec![0..source.len()]);
    }

    #[test]
    fn table_cells_keep_their_text_on_one_line() {
        let source = "| Configuration | Memory growth |\n|---|---|\n| Default settings | about 115 KB |\n| Feature disabled, or the application excluded from detection | none |\n";
        let mut document = MarkdownDocument::new(source);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let context = egui::Context::default();
        let id = egui::Id::new("synthetic_table");
        for _ in 0..3 {
            let _ = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    document.show(ui, &mut cache, source, id, &mut Default::default());
                },
            );
        }
        assert!(document.layout.is_some());
        assert!(document.offsets[1] < 150.0, "{:?}", document.offsets);
        assert!(document.width > 300.0, "{}", document.width);
    }

    #[test]
    fn scrolls_to_distant_blocks_without_rendering_the_entire_document() {
        let license = "Example license terms for a synthetic dependency component.\n".repeat(80);
        let source =
            format!("## Heading\n\nParagraph with **bold** text.\n\n```\n{license}```\n\n")
                .repeat(132);
        let mut document = MarkdownDocument::new(&source);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let context = egui::Context::default();
        let source_id = egui::Id::new("synthetic_markdown");
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut scroll_id = source_id;
        let _ = context.run_ui(input(), |ui| {
            scroll_id = document.show(ui, &mut cache, &source, source_id, &mut Default::default());
        });
        let total = document.blocks.len();
        assert_eq!(document.rendered_blocks, 0..total);
        let _ = context.run_ui(input(), |ui| {
            document.show(ui, &mut cache, &source, source_id, &mut Default::default());
        });
        assert!(document.rendered_blocks.len() < total / 10);
        let mut state = egui::scroll_area::State::load(&context, scroll_id).unwrap();
        state.offset.y = document.offsets[total / 2];
        state.store(&context, scroll_id);
        let _ = context.run_ui(input(), |ui| {
            document.show(ui, &mut cache, &source, source_id, &mut Default::default());
        });
        assert!(document.rendered_blocks.start >= total / 2 - 2);
        assert!(document.rendered_blocks.len() < total / 10);
        let _ = context.run_ui(input(), |ui| {
            ui.set_width(500.0);
            document.show(ui, &mut cache, &source, source_id, &mut Default::default());
        });
        assert_eq!(document.rendered_blocks, 0..total);
        let _ = context.run_ui(input(), |ui| {
            ui.style_mut()
                .text_styles
                .get_mut(&egui::TextStyle::Body)
                .unwrap()
                .size = 22.0;
            document.show(ui, &mut cache, &source, source_id, &mut Default::default());
        });
        assert_eq!(document.rendered_blocks, 0..total);
    }
}

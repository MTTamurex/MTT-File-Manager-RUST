use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ops::Range;

use eframe::egui;

use super::TextViewerApp;
use index::{find_occurrences, OccurrenceIndex};

mod index;
#[cfg(test)]
mod markdown_tests;
mod panel;
pub(super) use panel::adjust_match_scroll;

#[derive(Default)]
pub(super) struct TextSearchState {
    pub open: bool,
    query: String,
    submitted_query: String,
    occurrences: OccurrenceIndex,
    current: usize,
    focus_request: bool,
    pub(super) scroll_to_markdown_match: bool,
    pub(super) visible_markdown_match: Option<egui::Rect>,
}

struct LineMatchSearch<'a> {
    line: &'a str,
    line_start: u32,
    occurrences: &'a OccurrenceIndex,
    match_range: Range<usize>,
    current: usize,
}

impl TextSearchState {
    fn clear_results(&mut self) {
        self.submitted_query.clear();
        self.occurrences = OccurrenceIndex::default();
        self.current = 0;
        self.scroll_to_markdown_match = false;
        self.visible_markdown_match = None;
    }

    fn submit(&mut self, content: &str, line_offsets: &[u32]) -> Option<u32> {
        self.clear_results();
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            return None;
        }
        self.occurrences = find_occurrences(content, line_offsets, &query);
        self.submitted_query = query;
        self.current_offset()
    }

    pub(super) fn current_offset(&self) -> Option<u32> {
        self.occurrences
            .iter_from(self.current)
            .next()
            .map(|hit| hit.start)
    }

    pub(super) fn matches_in(
        &self,
        block: Range<usize>,
    ) -> impl Iterator<Item = Range<usize>> + '_ {
        self.occurrences
            .in_range(block.start as u32..block.end as u32)
            .map(|hit| hit.start as usize..hit.end as usize)
    }

    fn next_offset(&mut self) -> Option<u32> {
        if self.occurrences.len() == 0 {
            return None;
        }
        self.current = (self.current + 1) % self.occurrences.len();
        self.current_offset()
    }

    fn previous_offset(&mut self) -> Option<u32> {
        if self.occurrences.len() == 0 {
            return None;
        }
        self.current = if self.current == 0 {
            self.occurrences.len() - 1
        } else {
            self.current - 1
        };
        self.current_offset()
    }
}

impl TextViewerApp {
    pub(super) fn search_is_open(&self) -> bool {
        self.search.open
    }

    pub(super) fn toggle_search(&mut self) {
        if self.search.open {
            self.close_search();
        } else {
            self.search.open = true;
            self.search.focus_request = true;
            self.goto_open = false;
            if self.is_markdown {
                self.scroll_to_line = None;
            }
        }
    }

    pub(super) fn close_search(&mut self) {
        self.search.open = false;
        self.search.focus_request = false;
        self.search.query.clear();
        self.search.clear_results();
        self.markdown_document.clear_search();
        self.scroll_to_line = None;
    }

    fn navigate_to_offset(&mut self, offset: u32) {
        if self.is_markdown {
            self.search.scroll_to_markdown_match = true;
            return;
        }
        if self.line_offsets.is_empty() {
            return;
        }
        let line_index = self
            .line_offsets
            .partition_point(|line_start| *line_start <= offset)
            .saturating_sub(1);
        self.scroll_to_line = Some(line_index);
    }

    fn execute_search(&mut self) {
        let (text, lines) = if self.is_markdown && !self.search.query.trim().is_empty() {
            self.markdown_document.search_input(&self.content)
        } else {
            (self.content.as_str(), self.line_offsets.as_slice())
        };
        let first = self.search.submit(text, lines);
        if let Some(offset) = first {
            self.navigate_to_offset(offset);
        } else {
            self.scroll_to_line = None;
        }
    }

    fn next_search_match(&mut self) {
        if let Some(offset) = self.search.next_offset() {
            self.navigate_to_offset(offset);
        }
    }

    fn previous_search_match(&mut self) {
        if let Some(offset) = self.search.previous_offset() {
            self.navigate_to_offset(offset);
        }
    }

    pub(super) fn handle_search_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};

        // A modifier can be released before the next frame. Use the state at
        // each key press and leave unrelated events for the focused editor.
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat,
                    ..
                } = event
                else {
                    return true;
                };
                match (*key, *modifiers) {
                    (Key::F, mods) if mods.matches_exact(Modifiers::CTRL) => {
                        if !repeat {
                            self.toggle_search();
                        }
                    }
                    _ if !self.search.open => return true,
                    (Key::Escape, Modifiers::NONE) => self.close_search(),
                    // Submitting with Enter releases the single-line editor's
                    // focus. Navigation must still work while the panel is open.
                    (Key::Enter | Key::F3, Modifiers::SHIFT) => {
                        self.previous_search_match();
                    }
                    (Key::F3, Modifiers::NONE) => self.next_search_match(),
                    _ => return true,
                }
                false
            });
        });
    }

    pub(super) fn show_searchable_line(&self, ui: &mut egui::Ui, line_index: usize, line: &str) {
        let line_start = self.line_offsets[line_index];
        let first = self.search.occurrences.lower_bound(line_start);
        let last = self
            .search
            .occurrences
            .lower_bound(line_start + line.len() as u32);
        let syntax_job = self.syntax_job_for_line(line_index);
        let label = if first == last {
            if let Some(mut job) = syntax_job {
                crate::ui::preview_panel::text_syntax::set_layout_job_font_size(
                    &mut job,
                    self.font_size,
                );
                egui::Label::new(job).selectable(true)
            } else {
                egui::Label::new(egui::RichText::new(line).monospace().size(self.font_size))
                    .selectable(true)
            }
        } else {
            let mut job = highlighted_line_job(
                LineMatchSearch {
                    line,
                    line_start,
                    occurrences: &self.search.occurrences,
                    match_range: first..last,
                    current: self.search.current,
                },
                self.font_size,
                ui.visuals().text_color(),
            );
            if let Some(syntax_job) = syntax_job {
                crate::ui::preview_panel::text_syntax::apply_syntax_colors(&mut job, &syntax_job);
            }
            egui::Label::new(job).selectable(true)
        };
        if self.word_wrap {
            ui.add(label.wrap());
        } else {
            ui.add(label);
        }
    }
}

fn highlighted_line_job(
    search: LineMatchSearch<'_>,
    font_size: f32,
    text_color: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut pending_ends = BinaryHeap::<Reverse<(usize, bool)>>::new();
    let mut cursor = 0;
    let mut active_matches = 0usize;
    let mut active_current = 0usize;

    let hits = search.occurrences.iter_from(search.match_range.start);
    for (match_index, hit) in search.match_range.zip(hits) {
        let range =
            (hit.start - search.line_start) as usize..(hit.end - search.line_start) as usize;

        while let Some(Reverse((end, current))) = pending_ends.peek().copied() {
            if end > range.start {
                break;
            }
            pending_ends.pop();
            append_line_segment(
                &mut job,
                search.line,
                cursor..end,
                font_size,
                text_color,
                segment_highlight(active_matches, active_current),
            );
            cursor = cursor.max(end);
            active_matches -= 1;
            if current {
                active_current -= 1;
            }
        }

        append_line_segment(
            &mut job,
            search.line,
            cursor..range.start,
            font_size,
            text_color,
            segment_highlight(active_matches, active_current),
        );
        cursor = cursor.max(range.start);
        let current = match_index == search.current;
        active_matches += 1;
        if current {
            active_current += 1;
        }
        pending_ends.push(Reverse((range.end, current)));
    }

    while let Some(Reverse((end, current))) = pending_ends.pop() {
        append_line_segment(
            &mut job,
            search.line,
            cursor..end,
            font_size,
            text_color,
            segment_highlight(active_matches, active_current),
        );
        cursor = cursor.max(end);
        active_matches -= 1;
        if current {
            active_current -= 1;
        }
    }
    append_line_segment(
        &mut job,
        search.line,
        cursor..search.line.len(),
        font_size,
        text_color,
        segment_highlight(active_matches, active_current),
    );
    job
}

#[derive(Clone, Copy)]
enum SegmentHighlight {
    None,
    Match,
    Current,
}

pub(super) fn match_color(current: bool) -> egui::Color32 {
    if current {
        egui::Color32::from_rgba_unmultiplied(255, 190, 40, 72)
    } else {
        egui::Color32::from_rgba_unmultiplied(70, 170, 255, 48)
    }
}

fn segment_highlight(matches: usize, current: usize) -> SegmentHighlight {
    if current > 0 {
        SegmentHighlight::Current
    } else if matches > 0 {
        SegmentHighlight::Match
    } else {
        SegmentHighlight::None
    }
}

fn append_line_segment(
    job: &mut egui::text::LayoutJob,
    line: &str,
    range: Range<usize>,
    font_size: f32,
    text_color: egui::Color32,
    highlight: SegmentHighlight,
) {
    if range.start >= range.end {
        return;
    }
    let mut format = egui::TextFormat::simple(egui::FontId::monospace(font_size), text_color);
    format.background = match highlight {
        SegmentHighlight::None => egui::Color32::TRANSPARENT,
        SegmentHighlight::Match => match_color(false),
        SegmentHighlight::Current => match_color(true),
    };
    let previous_sections = job.sections.len();
    let previous_text_len = job.text.len();
    job.append(&line[range], 0.0, format);
    if previous_sections > 0 && job.sections.len() == previous_sections + 1 {
        let previous = &job.sections[previous_sections - 1];
        let current = &job.sections[previous_sections];
        if previous.byte_range.end == egui::text::ByteIndex(previous_text_len)
            && previous.format.background == current.format.background
        {
            let end = current.byte_range.end;
            job.sections.pop();
            job.sections[previous_sections - 1].byte_range.end = end;
        }
    }
}

#[cfg(test)]
mod tests;

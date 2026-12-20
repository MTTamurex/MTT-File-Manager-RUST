//! Text coordinates for Ctrl+F. Inline styles can split a word into several
//! labels, while distinct paragraphs, list items and cells must stay separate.
use std::ops::{ControlFlow, Range};

use egui_commonmark::{AlertBundle, AlertPrefix};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::super::build_line_offsets;
use super::{parser_options, MarkdownDocument};

// pulldown-cmark 0.13 limits reference expansion to max(input bytes, 100_000).
const MIN_REFERENCE_LIMIT: usize = 100_000;

pub(super) struct SearchText {
    pub content: String,
    pub lines: Vec<u32>,
    block_starts: Vec<u32>,
}

impl SearchText {
    pub fn new(source: &str, document: &MarkdownDocument) -> Self {
        let mut content = String::new();
        let mut block_starts = Vec::with_capacity(document.blocks.len() + 1);
        let alerts = AlertBundle::gfm();
        let mut parser = Parser::new_ext(source, parser_options());
        let mut remaining = source.len().max(MIN_REFERENCE_LIMIT);
        let single_block = document.blocks.len() == 1;
        for (index, block) in document.blocks.iter().enumerate() {
            separate(&mut content);
            let start = content.len();
            block_starts.push(start as u32);
            let expanded = append_block(&mut content, &mut parser, &alerts, single_block);
            remaining = remaining.saturating_sub(expanded);
            // The renderer has a separate allowance for each block. When
            // either parser could run out, use the renderer's exact input.
            let block_limit = expanded >= block.len().max(MIN_REFERENCE_LIMIT);
            // After the document runs out, later blocks can only resolve
            // definitions present in their own source.
            let document_limit =
                remaining == 0 && (expanded > 0 || source[block.clone()].contains("]:"));
            if block.len() < source.len() && (block_limit || document_limit) {
                content.truncate(start);
                let input = document.block(source, index);
                let mut local = Parser::new_ext(&input, parser_options());
                append_block(&mut content, &mut local, &alerts, true);
            }
        }
        block_starts.push(content.len() as u32);
        Self {
            lines: build_line_offsets(&content),
            content,
            block_starts,
        }
    }

    pub fn block_at(&self, offset: u32) -> usize {
        self.block_starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }

    pub fn block_range(&self, index: usize) -> Range<usize> {
        self.block_starts[index] as usize..self.block_starts[index + 1] as usize
    }
}

fn reference_bytes(tag: &Tag<'_>) -> usize {
    match tag {
        Tag::Link {
            id,
            dest_url,
            title,
            ..
        }
        | Tag::Image {
            id,
            dest_url,
            title,
            ..
        } if !id.is_empty() => dest_url.len() + title.len(),
        _ => 0,
    }
}

// Share the document parser across blocks. A document with footnotes is
// rendered in one piece and needs all of its top-level elements together.
fn append_block(
    content: &mut String,
    events: &mut Parser<'_>,
    alerts: &AlertBundle,
    to_end: bool,
) -> usize {
    let mut depth = 0usize;
    let mut expanded = 0;
    let mut image_depth = 0usize;
    let mut lists = Vec::new();
    let mut quote_depth = 0usize;
    let mut alert = None::<(usize, AlertPrefix)>;
    let mut link = None;

    for event in events {
        match &event {
            Event::Start(tag) => {
                depth += 1;
                expanded += reference_bytes(tag);
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
        if let Some((start, mut prefix)) = alert.take() {
            match prefix.push(&event, alerts) {
                ControlFlow::Continue(()) => alert = Some((start, prefix)),
                ControlFlow::Break(None) => {}
                ControlFlow::Break(Some(title)) => {
                    content.truncate(start);
                    content.push_str(&title.identifier_rendered);
                    separate(content);
                    link = None;
                    continue;
                }
            }
        }
        match event {
            Event::Start(Tag::Image { .. }) => {
                separate(content);
                image_depth += 1;
            }
            Event::End(TagEnd::Image) => image_depth -= 1,
            _ if image_depth != 0 => {} // Alt text is only shown on hover.
            // CommonMark collects styled link fragments into one label.
            // Breaks inside a link are emitted before that label.
            Event::Start(Tag::Link { .. }) => link = Some(String::new()),
            Event::End(TagEnd::Link) => {
                if let Some(label) = link.take() {
                    content.push_str(&label);
                }
            }
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                link.as_mut().unwrap_or(content).push_str(&text);
            }
            Event::FootnoteReference(text) => content.push_str(&text),
            Event::Start(Tag::List(number)) => lists.push(number),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                separate(content);
            }
            Event::Start(Tag::Item) => {
                separate(content);
                if let Some(Some(number)) = lists.last_mut() {
                    content.push_str(&format!("{number}.\n"));
                    *number += 1;
                }
            }
            Event::Start(Tag::FootnoteDefinition(note)) => {
                separate(content);
                content.push_str(&format!("{note}.\n"));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                separate(content);
                if quote_depth == 0 {
                    alert = Some((content.len(), AlertPrefix::default()));
                }
                quote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                quote_depth -= 1;
                separate(content);
            }
            Event::SoftBreak => content.push(' '),
            Event::HardBreak
            | Event::Start(
                Tag::Heading { .. } | Tag::DefinitionListDefinition | Tag::CodeBlock(_),
            )
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::DefinitionListTitle
                | TagEnd::DefinitionListDefinition,
            )
            | Event::Rule => separate(content),
            _ => {}
        }
        if depth == 0 && !to_end {
            break;
        }
    }
    expanded
}

fn separate(content: &mut String) {
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
}

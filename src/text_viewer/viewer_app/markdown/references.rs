//! Each virtualized block is parsed separately. Supply just the link and
//! image definitions that the full-document parser resolved in that block.
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use super::MarkdownDocument;

#[derive(Default)]
pub(super) struct BlockReferences {
    // (block, start) -> end. Deduplicate by position without copying the
    // definition or allocating a separate collection per paragraph.
    spans: BTreeMap<(usize, usize), usize>,
}

impl BlockReferences {
    pub(super) fn add(&mut self, block: usize, span: Range<usize>) {
        self.spans.insert((block, span.start), span.end);
    }
}

impl MarkdownDocument {
    pub(super) fn block<'a>(&self, source: &'a str, index: usize) -> Cow<'a, str> {
        let range = &self.blocks[index];
        let block = &source[range.clone()];
        // Prepend definitions: an unclosed code fence or HTML block would
        // otherwise display them as part of the document.
        let mut markdown = String::new();
        for (&(_, start), &end) in self.references.spans.range((index, 0)..(index + 1, 0)) {
            if !range.contains(&start) {
                append_definition(&mut markdown, source, start..end);
                markdown.push_str("\n\n");
            }
        }
        if markdown.is_empty() {
            return Cow::Borrowed(block);
        }
        markdown.push_str(block);
        Cow::Owned(markdown)
    }
}

fn append_definition(markdown: &mut String, source: &str, span: Range<usize>) {
    let definition = &source[span.clone()];
    if !definition.contains(['\r', '\n']) {
        markdown.push_str(definition);
        return;
    }

    // The span starts at '[' but continuation lines still include the
    // enclosing quote markers. Remove only those, preserving URL escapes,
    // title delimiters and literal '>' characters inside the definition.
    let depth = source[..span.start]
        .rsplit(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .matches('>')
        .count();
    for mut line in definition.split_inclusive(['\r', '\n']) {
        for _ in 0..depth {
            let Some(rest) = line.trim_start_matches([' ', '\t']).strip_prefix('>') else {
                break;
            };
            line = rest;
        }
        markdown.push_str(line);
    }
}

#[cfg(test)]
mod tests {
    use super::super::parser_options;
    use super::*;
    use pulldown_cmark::Parser;

    #[test]
    fn each_block_uses_only_its_resolved_definitions_once() {
        let source = concat!(
            "[first][id] and [second][ID]\n\n",
            "[other][] ![icon][image]\n\n",
            "`[id]` and [inline](https://example.org)\n\n",
            "[id]: https://example.org/one\n",
            "[other]: https://example.org/two\n",
            "[image]: image.png\n",
        );
        let document = MarkdownDocument::new(source);
        let first = document.block(source, 0);
        assert_eq!(first.matches("[id]:").count(), 1);
        assert!(!first.contains("[other]:"));
        let second = document.block(source, 1);
        assert!(second.contains("[other]:"));
        assert!(second.contains("[image]:"));
        assert!(!second.contains("[id]:"));
        assert!(matches!(document.block(source, 2), Cow::Borrowed(_)));
    }

    #[test]
    fn quoted_definitions_preserve_escaped_destinations_and_titles() {
        let source = concat!(
            "See [link][id].\r\n\r\n",
            "> > [id]:\r\n> > <https://example.org/a\\>b?a=1&amp;b=2>\r\n",
            "> > \"a title\"\r\n",
        );
        let document = MarkdownDocument::new(source);
        let block = document.block(source, 0);
        let parser = Parser::new_ext(&block, parser_options());
        let definition = parser.reference_definitions().get("id").unwrap();
        assert_eq!(definition.dest.as_ref(), "https://example.org/a>b?a=1&b=2");
        assert_eq!(definition.title.as_deref(), Some("a title"));
    }
}

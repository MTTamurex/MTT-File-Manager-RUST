use super::{draw, highlights, label, submit, viewer};
use eframe::egui;

#[test]
fn definitions_indent_the_entire_word_across_styles() {
    for source in [
        "Term\n: start**Target**",
        "- Term\n  : start[Target](https://example.org)",
        "> Term\n> : start`Target`",
        "[^description]: Term\n    : start**Target**",
    ] {
        let mut app = viewer(source);
        let ctx = egui::Context::default();
        let before = draw(&ctx, &mut app);
        assert_eq!(submit(&mut app, "startTarget"), 1, "{source}");
        let output = draw(&ctx, &mut app);
        let term = label(&output, "Term");
        let start = label(&output, "start");
        let end = label(&output, "Target");
        assert!(
            start.top() >= term.bottom() && start.left() > term.left(),
            "{source}"
        );
        assert!((start.right() - end.left()).abs() <= 1.0, "{source}");
        assert_eq!(start, label(&before, "start"));
        assert_eq!(end, label(&before, "Target"));
        for part in [start, end] {
            assert!(highlights(&output, true)
                .iter()
                .any(|mark| mark.contains(part.center())));
        }
    }
}

#[test]
fn definition_indentation_does_not_consume_spaces_in_code() {
    let mut app = viewer("Term\n: start `    Target`\n: **Target**");
    assert_eq!(submit(&mut app, "Target"), 2);
    let ctx = egui::Context::default();
    let first = draw(&ctx, &mut app);
    let code = label(&first, "    Target");
    assert!(highlights(&first, true)[0].intersects(code));
    app.next_search_match();
    let next = draw(&ctx, &mut app);
    let second = label(&next, "Target");
    assert!(second.top() >= code.bottom());
    assert!(highlights(&next, true)[0].contains(second.center()));
}

#[test]
fn item_paragraphs_keep_their_own_lines_and_highlights() {
    for source in [
        "- First\n\n  **Second**",
        "1. Term\n   : First\n\n   **Second**",
        "Term\n: First\n\n  **Second**",
        "1. > First\n   >\n   > **Second**",
        "[^note]: First\n\n    **Second**",
        "1. # First\n   **Second**",
    ] {
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, "FirstSecond"), 0, "{source}");
        assert_eq!(submit(&mut app, "Second"), 1);
        let out = draw(&egui::Context::default(), &mut app);
        let first = label(&out, "First");
        let second = label(&out, "Second");
        assert!(first.bottom() <= second.top(), "{source}");
        if source.starts_with("1. >") || source.starts_with("1. #") {
            assert!(first.y_range().contains(label(&out, "1.").center().y));
        }
        assert!(highlights(&out, true)[0].contains(second.center()));
    }
}

#[test]
fn text_after_a_nested_list_returns_to_the_parent_indent() {
    for source in [
        "- Parent\n  - Child\n\n  **Target**",
        "12345. Parent\n       - Child\n\n       **Target**",
        "- Parent\n  - Child\n\n  **Target**\n  - More\n\n  End",
    ] {
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, "Target"), 1);
        let out = draw(&egui::Context::default(), &mut app);
        let target = label(&out, "Target");
        assert!(label(&out, "Child").bottom() <= target.top(), "{source}");
        assert!(
            (label(&out, "Parent").left() - target.left()).abs() <= 1.0,
            "{source}"
        );
        assert!(highlights(&out, true)[0].contains(target.center()));
    }
}

#[test]
fn paragraph_after_a_definition_list_is_rendered_and_searched_once() {
    for paragraph in ["**Target**", "[Target](https://example.org)"] {
        let mut app = viewer(&format!("Term\n: Definition\n\n{paragraph}\n\nEnd"));
        let ctx = egui::Context::default();
        let before = draw(&ctx, &mut app);
        assert_eq!(submit(&mut app, "Target"), 1);
        let after = draw(&ctx, &mut app);
        for output in [&before, &after] {
            let count = output.shapes.iter().filter(|entry| {
                matches!(&entry.shape, egui::Shape::Text(t) if t.galley.text() == "Target")
            }).count();
            assert_eq!(count, 1, "{paragraph}");
        }
        let target = label(&after, "Target");
        assert_eq!(target, label(&before, "Target"));
        assert!(highlights(&after, true)[0].contains(target.center()));
    }
}

#[test]
fn paragraph_continuations_after_link_definitions_keep_their_formatting() {
    for (line, query, label_text) in [
        ("-", "-", "-"),
        ("2. **Target**", "2. Target", "Target"),
        ("    [link][ref] **Target**", "link Target", "Target"),
    ] {
        let mut app = viewer(&format!(
            "- Intro\n\n[ref]: https://example.org\n{line}\n\nEnd"
        ));
        assert_eq!(submit(&mut app, "[ref]"), 0);
        assert_eq!(submit(&mut app, query), 1, "{line}");
        let output = draw(&egui::Context::default(), &mut app);
        let visible = label(&output, label_text);
        assert!(highlights(&output, true)
            .iter()
            .any(|mark| mark.contains(visible.center())));
    }
}

#[test]
fn repeated_references_use_the_same_expansion_limit_as_each_rendered_block() {
    // The expanded URLs exceed pulldown-cmark's per-parser allowance across
    // both paragraphs, but fit in each separately rendered paragraph.
    let url = format!("https://example.org/{}", "p".repeat(980));
    let links = "[label][ref] ".repeat(70);
    let mut app = viewer(&format!("[ref]: {url}\n\n{links}\n\n{links}**Target**"));
    assert_eq!(submit(&mut app, "[ref]"), 0);
    assert_eq!(submit(&mut app, "label"), 140);
    assert_eq!(submit(&mut app, "label Target"), 1);
    let out = draw(&egui::Context::default(), &mut app);
    let target = label(&out, "Target");
    assert!(highlights(&out, true)
        .iter()
        .any(|mark| mark.contains(target.center())));
}

#[test]
fn a_block_can_exhaust_its_reference_allowance_before_the_document() {
    // The blank line increases the document's allowance. The third link
    // stays literal when rendering just the paragraph with its definition.
    let source = format!(
        "{}\n[ref]: https://example.org \"{}\"\n\n{}**Target**",
        " ".repeat(130_000),
        "p".repeat(60_000),
        "[label][ref] ".repeat(3),
    );
    let mut app = viewer(&source);
    assert_eq!(submit(&mut app, "[ref]"), 1);
    assert_eq!(submit(&mut app, "label Target"), 0);
    assert_eq!(submit(&mut app, "[ref] Target"), 1);
    let out = draw(&egui::Context::default(), &mut app);
    for part in ["ref", "Target"] {
        let rect = label(&out, part);
        assert!(highlights(&out, true)
            .iter()
            .any(|mark| mark.contains(rect.center())));
    }
}

#[test]
fn list_numbers_and_footnote_names_stay_inside_the_reading_area() {
    for (source, query, marker) in [
        ("123456789. Item", "123", "123456789."),
        ("> 123456789. Item", "123", "123456789."),
        (
            "See[^description].\n\n[^description]: Note",
            "desc",
            "description.",
        ),
    ] {
        let ctx = egui::Context::default();
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, query), source.matches(query).count());
        app.previous_search_match();
        for size in [14.0, 28.0] {
            app.font_size = size;
            let output = draw(&ctx, &mut app);
            let marker_rect = label(&output, marker);
            assert!(
                ctx.content_rect().expand(1.0).contains_rect(marker_rect),
                "{marker}"
            );
            assert!(highlights(&output, true)
                .iter()
                .any(|mark| mark.intersects(marker_rect)));
        }
    }
}

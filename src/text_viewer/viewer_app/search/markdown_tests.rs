use super::{match_color, TextViewerApp};
use eframe::egui;

mod blocks;
mod quotes;
mod shaping;
mod tables;

fn viewer(source: &str) -> TextViewerApp {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sample.md");
    std::fs::write(&path, source).unwrap();
    let mut app = TextViewerApp::new(path, false).unwrap();
    app.toggle_search();
    app
}

fn submit(app: &mut TextViewerApp, query: &str) -> usize {
    app.search.query = query.to_owned();
    app.execute_search();
    assert!(app.shows_formatted_markdown());
    app.search.occurrences.len()
}

fn draw_frame(ctx: &egui::Context, app: &mut TextViewerApp) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(520.0, 240.0),
            )),
            ..Default::default()
        },
        |ui| app.show_content(ui),
    )
}

fn draw(ctx: &egui::Context, app: &mut TextViewerApp) -> egui::FullOutput {
    // A scroll request changes the viewport on the next frame.
    draw_frame(ctx, app);
    draw_frame(ctx, app)
}

fn press(ctx: &egui::Context, app: &mut TextViewerApp, key: egui::Key, modifiers: egui::Modifiers) {
    let _ = ctx.run_ui(
        egui::RawInput {
            // The modifier may have been released by the end of the frame.
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ui| {
            app.handle_search_shortcuts(ui.ctx());
            app.handle_keyboard(ui.ctx());
        },
    );
}

fn highlights(output: &egui::FullOutput, current: bool) -> Vec<egui::Rect> {
    output
        .shapes
        .iter()
        .filter_map(|entry| match &entry.shape {
            egui::Shape::Rect(rect) if rect.fill == match_color(current) => Some(rect.rect),
            _ => None,
        })
        .collect()
}

fn label(output: &egui::FullOutput, needle: &str) -> egui::Rect {
    output
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            egui::Shape::Text(text) if text.galley.text() == needle => Some(
                text.galley.rows[0]
                    .rect_without_leading_space()
                    .translate(text.pos.to_vec2()),
            ),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing visible label: {needle}"))
}

#[test]
fn searches_rendered_words_across_styles_and_skips_hidden_markup() {
    let mut app = viewer(concat!(
        "# Guia **rápido** e [seguro][id]\n\n",
        "Caf&eacute; com\n`leite`.\n\n",
        "![hidden](sample.png)\n\n",
        "[id]: https://example.org/hidden \"hidden\"\n",
    ));
    let ctx = egui::Context::default();
    assert!(app.shows_formatted_markdown());
    let before = draw(&ctx, &mut app);
    assert_eq!(submit(&mut app, "GUIA RÁPIDO E SEGURO"), 1);
    let output = draw(&ctx, &mut app);
    for word in ["Guia ", "rápido", "seguro"] {
        let rect = label(&output, word);
        assert_eq!(rect, label(&before, word));
        assert!(highlights(&output, true)
            .iter()
            .any(|mark| mark.contains(rect.center())));
    }
    assert_eq!(submit(&mut app, "café com leite"), 1);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(label(&output, "leite").center())));
    for hidden in ["hidden", "example.org", "**", "#", "[id]", "&eacute;"] {
        assert_eq!(submit(&mut app, hidden), 0, "{hidden}");
    }
    assert!(highlights(&draw(&ctx, &mut app), true).is_empty());
}

#[test]
fn jumps_to_exact_matches_in_distant_blocks_and_keeps_position_on_close() {
    let source = format!(
        "# **First** match\n\n{}- match A\n{}- match B\n",
        "Another paragraph.\n\n".repeat(180),
        "- Another item\n".repeat(100),
    );
    let mut app = viewer(&source);
    let ctx = egui::Context::default();
    draw(&ctx, &mut app);
    assert_eq!(submit(&mut app, "match"), 3);
    draw(&ctx, &mut app);
    for word in ["match A", "match B"] {
        app.next_search_match();
        let output = draw(&ctx, &mut app);
        assert!(app.markdown_document.rendered_blocks.len() < 20);
        assert!(highlights(&output, true)
            .iter()
            .any(|mark| mark.intersects(label(&output, word))));
    }
    press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::NONE);
    assert!(app.shows_formatted_markdown());
    label(&draw(&ctx, &mut app), "First");
    press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::SHIFT);
    let last = draw(&ctx, &mut app);
    let position = label(&last, "match B");
    press(&ctx, &mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.search_is_open());
    let closed = draw(&ctx, &mut app);
    assert_eq!(label(&closed, "match B"), position);
    assert!(highlights(&closed, true).is_empty());
}

#[test]
fn moves_the_active_highlight_between_overlapping_words_and_reflows_with_zoom() {
    let mut app = viewer("Antes: **banana**.");
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "ANA"), 2);
    let first = draw(&ctx, &mut app);
    let start = highlights(&first, true)[0];
    assert!(start.right() <= highlights(&first, false)[0].left() + 1.0);
    app.next_search_match();
    let next = draw(&ctx, &mut app);
    let end = highlights(&next, true)[0];
    assert!(end.left() > start.left());
    assert!(highlights(&next, false)[0].right() <= end.left() + 1.0);
    app.font_size *= 1.5;
    let zoomed = draw(&ctx, &mut app);
    let mark = highlights(&zoomed, true)[0];
    assert!(mark.width() > end.width());
    assert!(label(&zoomed, "banana").contains(mark.center()));
}

#[test]
fn keyboard_scroll_stays_in_the_preview_and_f3_returns_to_the_hit() {
    let mut app = viewer(&format!(
        "# Start\n\n{}**Target**\n\n{}# End\n",
        "Paragraph.\n\n".repeat(60),
        "Paragraph.\n\n".repeat(60),
    ));
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "Target"), 1);
    draw(&ctx, &mut app);
    for (key, word) in [(egui::Key::End, "End"), (egui::Key::Home, "Start")] {
        press(&ctx, &mut app, key, egui::Modifiers::CTRL);
        assert!(app.shows_formatted_markdown());
        label(&draw(&ctx, &mut app), word);
    }
    press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::NONE);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].intersects(label(&output, "Target")));
}

#[test]
fn zoom_keeps_a_distant_visible_match_in_view() {
    let mut app = viewer(&format!(
        "{}**Target**\n\n{}",
        "Paragraph.\n\n".repeat(150),
        "After.\n\n".repeat(100)
    ));
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "Target"), 1);
    let first = draw(&ctx, &mut app);
    assert_eq!(highlights(&first, true).len(), 1);
    for size in [20.0, 26.0, 32.0] {
        app.font_size = size;
        draw_frame(&ctx, &mut app);
    }
    let zoomed = draw(&ctx, &mut app);
    assert_eq!(highlights(&zoomed, true).len(), 1);
    assert!(highlights(&zoomed, true)[0].intersects(label(&zoomed, "Target")));
    assert!(!app.search.scroll_to_markdown_match);
}

#[test]
fn a_multiline_link_does_not_hide_matches_later_in_the_same_paragraph() {
    let mut app = viewer("A [multi\nline](https://example.org) link and **Target**.");
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "multiline"), 1);
    let output = draw(&ctx, &mut app);
    let link = label(&output, "multiline");
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(link.center())));
    assert_eq!(submit(&mut app, "Target"), 1);
    let output = draw(&ctx, &mut app);
    let target = label(&output, "Target");
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(target.center())));
}

#[test]
fn indented_code_keeps_its_literal_markers_when_rendered_and_searched() {
    let mut app = viewer("**Target**\n\n    **Target**\n");
    assert_eq!(submit(&mut app, "**Target**"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    let code = label(&output, "**Target**");
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(code.center())));
}

#[test]
fn nested_list_indentation_does_not_consume_code_or_later_items() {
    let mut app = viewer("- Parent\n  - `    Target`\n- **Target**");
    assert_eq!(submit(&mut app, "Target"), 2);
    let ctx = egui::Context::default();
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].intersects(label(&output, "    Target")));
    app.next_search_match();
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "Target").center()));
}

#[test]
fn shortcuts_use_keydown_modifiers_and_holding_ctrl_f_does_not_toggle_twice() {
    let mut app = viewer("Target\n\nTarget\n\nTarget");
    app.close_search();
    let ctx = egui::Context::default();
    press(&ctx, &mut app, egui::Key::F, egui::Modifiers::CTRL);
    assert!(app.search_is_open());
    press(&ctx, &mut app, egui::Key::F, egui::Modifiers::CTRL);
    assert!(app.search_is_open());
    assert_eq!(submit(&mut app, "Target"), 3);
    press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::SHIFT);
    assert_eq!(app.search.current, 2);
}

#[test]
fn extra_modifiers_do_not_navigate_or_close_search() {
    use egui::{Key, Modifiers};

    let mut app = viewer("First **hit**\n\nSecond hit\n\nThird hit");
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "hit"), 3);
    app.next_search_match();
    for (key, mods) in [
        (Key::F3, Modifiers::ALT),
        (Key::F3, Modifiers::ALT | Modifiers::SHIFT),
        (Key::Enter, Modifiers::CTRL | Modifiers::SHIFT),
        (Key::Enter, Modifiers::ALT | Modifiers::SHIFT),
        (Key::Escape, Modifiers::ALT),
        (Key::F, Modifiers::CTRL | Modifiers::ALT),
    ] {
        press(&ctx, &mut app, key, mods);
        assert!(app.search_is_open());
        assert_eq!(app.search.current, 1, "{key:?} {mods:?}");
        assert_eq!(app.search.query, "hit");
    }
}

#[test]
fn widgets_do_not_consume_the_first_character_of_a_label() {
    for (source, text) in [
        ("![sample](image.png)⚠ Target", "⚠ Target"),
        ("![one](a.png) ![two](b.png)⚠ Target", "⚠ Target"),
        ("![multi\nline](image.png) Target", " Target"),
        ("```\nword\n```\n\n🗐 Target[^n]\n\n[^n]: Note", "🗐 Target"),
        ("**A**A Target", "A Target"),
    ] {
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, "Target"), 1);
        let output = draw(&egui::Context::default(), &mut app);
        assert!(
            highlights(&output, true)[0].intersects(label(&output, text)),
            "{source}"
        );
    }
}

#[test]
fn nested_images_keep_alt_text_out_of_the_surrounding_link() {
    let mut app = viewer(concat!(
        "[See ![before ![hidden](image.png) **after**](cover.png)more](https://example.org)",
        " and **Target**",
    ));
    for hidden in ["before", "hidden", "after", "example.org"] {
        assert_eq!(submit(&mut app, hidden), 0);
    }
    assert_eq!(submit(&mut app, "See more and Target"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    for word in ["See more", "Target"] {
        let rect = label(&output, word);
        assert!(highlights(&output, true)
            .iter()
            .any(|mark| mark.contains(rect.center())));
    }
}

#[test]
fn code_with_a_leading_blank_line_keeps_its_position_in_a_footnoted_document() {
    let mut app = viewer("Header[^1]\n\n```\n\nTarget\n```\n\n[^1]: Test");
    assert_eq!(submit(&mut app, "Target"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    let target = output.shapes.iter().find_map(|entry| match &entry.shape {
        egui::Shape::Text(text) if text.galley.text() == "\nTarget" => {
            Some(text.galley.rows[1].rect().translate(text.pos.to_vec2()))
        }
        _ => None,
    });
    assert!(highlights(&output, true)[0].contains(target.unwrap().center()));
}

#[test]
fn an_unclosed_fence_does_not_display_hidden_reference_definitions() {
    let mut app = viewer("[ref]: https://example.org\n\n```text\n[Target]\n");
    assert_eq!(submit(&mut app, "example.org"), 0);
    assert_eq!(submit(&mut app, "Target"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "[Target]").center()));
}

#[test]
fn quoted_link_definitions_stay_hidden_when_searching_across_styles() {
    for definition in [
        "> [id]:\n> https://example.org",
        "> [id]: https://example.org\n> \"hidden title\"",
        "> > [id]: <https://example.org> \"hidden\n> > title\"",
    ] {
        let mut app = viewer(&format!("{definition}\n\n[Open][id] **guide**"));
        assert_eq!(submit(&mut app, "example.org"), 0);
        assert_eq!(submit(&mut app, "hidden"), 0);
        assert_eq!(submit(&mut app, "open guide"), 1);
        let output = draw(&egui::Context::default(), &mut app);
        assert!(!output.shapes.iter().any(|entry| {
            matches!(&entry.shape, egui::Shape::Text(t)
                if t.galley.text().contains("example.org") || t.galley.text().contains("title"))
        }));
        let marks = highlights(&output, true);
        for word in ["Open", "guide"] {
            assert!(marks
                .iter()
                .any(|r| r.contains(label(&output, word).center())));
        }
    }
}

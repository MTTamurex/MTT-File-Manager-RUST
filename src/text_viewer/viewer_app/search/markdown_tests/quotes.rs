use super::{draw, highlights, label, submit, viewer};
use eframe::egui;

#[test]
fn keeps_footnotes_and_alerts_aligned_with_visible_text() {
    let mut app = viewer("\n\n> [!NOTE]\n> Read this.\n\nSee[^a].\n\n[^a]: Final **note**.\n");
    assert_eq!(submit(&mut app, "[!NOTE]"), 0);
    assert_eq!(submit(&mut app, "note"), 2);
    let ctx = egui::Context::default();
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(label(&output, "Note").center())));
    assert!(highlights(&output, false)
        .iter()
        .any(|mark| mark.contains(label(&output, "note").center())));
}

#[test]
fn distinguishes_literal_alert_examples_from_formatted_titles() {
    let mut app = viewer("> `[!NOTE]` and **first**\n\n> **[!NOTE]** and **second**");
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "[!NOTE]"), 1);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "[!NOTE]").center()));
    assert_eq!(submit(&mut app, "second"), 1);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "second").center()));
}

#[test]
fn alert_prefixes_and_nested_quotes_preserve_later_footnoted_matches() {
    for (quote, literal_tags) in [
        ("> [!NOTE]<br>\n> Details", 0),
        ("> [!NOTE]`hidden`\n> Details", 0),
        ("> [[!NOTE]](https://example.org)\n> Details", 0),
        ("> [!NOTE]\n> > [!NOTE]\n> > Details", 1),
        ("> [!TıP]\n> Details", 0),
    ] {
        let mut app = viewer(&format!("{quote}\n\n**Target**[^n]\n\n[^n]: End"));
        assert_eq!(submit(&mut app, "[!NOTE]"), literal_tags);
        assert_eq!(submit(&mut app, "hidden"), 0);
        assert_eq!(submit(&mut app, "Target"), 1);
        let output = draw(&egui::Context::default(), &mut app);
        assert!(highlights(&output, true)[0].contains(label(&output, "Target").center()));
    }
}

#[test]
fn an_image_description_cannot_become_a_visible_alert() {
    let mut app = viewer("> ![[!NOTE]](image.png)\n> **Target**");
    assert_eq!(submit(&mut app, "note"), 0);
    assert_eq!(submit(&mut app, "Target"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    assert!(!output.shapes.iter().any(|entry| {
        matches!(&entry.shape, egui::Shape::Text(t) if t.galley.text() == "Note")
    }));
    assert!(highlights(&output, true)[0].contains(label(&output, "Target").center()));
}

#[test]
fn alert_text_in_a_quoted_list_preserves_the_list_and_following_matches() {
    for quote in [
        "> 1. [!TIP]\n> 2. **Target**",
        "> - **[!TIP]**\n> - **Target**",
        "> 1. [!TIP]\n>    Details\n> 2. **Target**",
    ] {
        let mut app = viewer(&format!("{quote}\n\n> [!TIP]\n> Other[^n]\n\n[^n]: End"));
        let ctx = egui::Context::default();
        let before = draw(&ctx, &mut app);
        assert_eq!(submit(&mut app, "[!TIP]"), 1);
        assert_eq!(submit(&mut app, "Target"), 1);
        let output = draw(&ctx, &mut app);
        let target = label(&output, "Target");
        assert_eq!(target, label(&before, "Target"));
        assert!(highlights(&output, true)[0].contains(target.center()));
        label(&output, "Tip");
    }
}

#[test]
fn sibling_quotes_keep_later_matches_aligned() {
    for quote in [
        "> Outer\n> > First\n>\n> > [!CAUTION]\n> > Second",
        "- > [!TIP]\n  > - First\n  > - Second\n  >\n  > > [!CAUTION]\n  > > Details",
    ] {
        let mut app = viewer(&format!("{quote}\n\n**Target**[^n]\n\n[^n]: End"));
        assert_eq!(submit(&mut app, "[!CAUTION]"), 1);
        assert_eq!(submit(&mut app, "Target"), 1);
        let output = draw(&egui::Context::default(), &mut app);
        assert!(highlights(&output, true)[0].contains(label(&output, "Target").center()));
    }
}

#[test]
fn a_quoted_table_does_not_swallow_following_paragraphs_or_footnotes() {
    let mut app = viewer(concat!(
        "See[^n].\n\n",
        "> | Name | Value |\n> | --- | --- |\n> | Item | **Target** |\n\n",
        "**Target below**\n\n[^n]: **Target note**",
    ));
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "[^n]"), 0);
    assert_eq!(submit(&mut app, "Target"), 3);
    for word in ["Target", "Target below", "Target note"] {
        let output = draw(&ctx, &mut app);
        assert!(highlights(&output, true)
            .iter()
            .any(|mark| mark.intersects(label(&output, word))));
        app.next_search_match();
    }
}

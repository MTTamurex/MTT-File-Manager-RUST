use super::{draw, highlights, label, submit, viewer};
use eframe::egui;

#[test]
fn highlights_table_cells_and_code_without_matching_across_cells() {
    let mut app = viewer(concat!(
        "| Name | Value |\n| --- | --- |\n| First | **needle** |\n\n",
        "```text\n# needle\n```\n",
    ));
    assert_eq!(submit(&mut app, "Firstneedle"), 0);
    assert_eq!(submit(&mut app, "needle"), 2);
    let ctx = egui::Context::default();
    let output = draw(&ctx, &mut app);
    let cell = label(&output, "needle");
    let code = label(&output, "# needle");
    let active = highlights(&output, true);
    assert!(
        active.iter().any(|mark| mark.contains(cell.center())),
        "cell: {cell:?}, active: {active:?}"
    );
    assert!(highlights(&output, false)
        .iter()
        .any(|mark| mark.contains(code.center())));
    app.next_search_match();
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)
        .iter()
        .any(|mark| mark.contains(code.center())));
    assert_eq!(submit(&mut app, "# needle"), 1);
    assert_eq!(submit(&mut app, "```"), 0);
}

#[test]
fn table_columns_and_highlights_use_the_same_width_after_zoom() {
    let mut app = viewer(concat!(
        "| Wide column of text | Other |\n|---|---|\n| Test | **Target** |\n\n",
        "**Target below**",
    ));
    let ctx = egui::Context::default();
    draw(&ctx, &mut app);
    assert_eq!(submit(&mut app, "Target"), 2);
    draw(&ctx, &mut app);
    for size in [28.0, 8.0] {
        app.font_size = size;
        let output = draw(&ctx, &mut app);
        let target = label(&output, "Target");
        assert!(highlights(&output, true)[0].contains(target.center()));
        let below = label(&output, "Target below");
        assert!((highlights(&output, false)[0].center().y - below.center().y).abs() < 1.0);
    }
}

#[test]
fn paragraph_after_a_wide_table_wraps_at_the_viewport() {
    let mut app = viewer(&format!(
        "| {} | Other |\n|---|---|\n| Test | Value |\n\n{}**Target**",
        "Wide column ".repeat(25),
        "before ".repeat(20)
    ));
    let ctx = egui::Context::default();
    draw(&ctx, &mut app);
    assert_eq!(submit(&mut app, "Value"), 1);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "Value").center()));
    assert_eq!(submit(&mut app, "Target"), 1);
    let output = draw(&ctx, &mut app);
    let target = label(&output, "Target");
    assert!(highlights(&output, true)[0].contains(target.center()));
}

#[test]
fn padding_does_not_hide_matches_after_leading_spaces_in_a_cell() {
    let mut app = viewer("| A | B |\n|---|---|\n| 1 | `  Target` |\n| 2 | **Target** |");
    assert_eq!(submit(&mut app, "Target"), 2);
    let output = draw(&egui::Context::default(), &mut app);
    assert!(highlights(&output, true)[0].intersects(label(&output, "  Target")));
    assert!(highlights(&output, false)[0].contains(label(&output, "Target").center()));
}

#[test]
fn horizontal_scroll_reveals_the_whole_phrase_across_styles() {
    let suffix = "long text ".repeat(6);
    let mut app = viewer(&format!(
        "| {} | Other |\n|---|---|\n| Test | **ID**: [{suffix}ok](https://example.org) |",
        "Wide ".repeat(60)
    ));
    let ctx = egui::Context::default();
    draw(&ctx, &mut app);
    assert_eq!(submit(&mut app, &format!("ID: {suffix}ok")), 1);
    let output = draw(&ctx, &mut app);
    let start = label(&output, "ID");
    let end = label(&output, &format!("{suffix}ok"));
    assert!(ctx.content_rect().contains_rect(start.union(end)));
    let marks = highlights(&output, true);
    for part in [start, end] {
        assert!(marks.iter().any(|mark| mark.contains(part.center())));
    }
}

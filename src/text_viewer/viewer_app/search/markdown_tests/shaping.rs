use super::{draw, highlights, label, press, submit, viewer};
use eframe::egui;

fn painted_glyphs(output: &egui::FullOutput) -> Vec<(char, egui::Rect)> {
    let mut glyphs = Vec::new();
    for entry in &output.shapes {
        let egui::Shape::Text(text) = &entry.shape else {
            continue;
        };
        for row in &text.galley.rows {
            let pos = text.pos.to_vec2() + row.pos.to_vec2();
            for glyph in row.glyphs.iter().filter(|g| g.advance_width > 0.0) {
                glyphs.push((glyph.chr, glyph.logical_rect().translate(pos)));
            }
        }
    }
    glyphs
}

#[test]
fn searching_a_ligature_or_combining_mark_highlights_the_painted_glyph() {
    for (text, query) in [
        ("fi", "i"),
        ("e\u{301}", "\u{301}"),
        ("a\u{308}", "\u{308}"),
    ] {
        let mut app = viewer(&format!("**{text}**"));
        assert_eq!(submit(&mut app, query), 1);
        let output = draw(&egui::Context::default(), &mut app);
        let marks = highlights(&output, true);
        assert_eq!(marks.len(), 1);
        let (_, painted) = painted_glyphs(&output).pop().unwrap();
        assert!(marks[0].contains(painted.center()), "{text}: {marks:?}");
    }
}

#[test]
fn reversed_runs_do_not_shift_later_matches_or_cross_code_lines() {
    let wrapped = format!("{} Target", "שלום".repeat(20));
    for source in [
        "ifi שלום Target",
        "أهلاً Target",
        "```\nשָׁלוֹם\nTarget\n```",
        &wrapped,
    ] {
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, "Target"), 1);
        let output = draw(&egui::Context::default(), &mut app);
        let target = painted_glyphs(&output)
            .into_iter()
            .filter_map(|(ch, rect)| "Target".contains(ch).then_some(rect))
            .reduce(egui::Rect::union)
            .unwrap();
        let marks = highlights(&output, true);
        assert_eq!(marks.len(), 1);
        assert!(marks[0].expand(1.0).contains_rect(target));
        assert!(target.expand(1.0).contains_rect(marks[0]));
    }
}

#[test]
fn joiners_in_reversed_text_keep_matches_on_their_own_letters() {
    for system_fonts in [false, true] {
        let ctx = egui::Context::default();
        if system_fonts {
            let mut fonts = egui::FontDefinitions::default();
            crate::ui::fonts::install_system_fonts(&mut fonts);
            ctx.set_fonts(fonts);
        }
        for (source, query) in [
            ("می\u{200c}روم Target", "Target"),
            ("א\u{200d}בג Target", "Target"),
            ("س\u{200d}ُلَم Target", "Target"),
            ("الله Target", "Target"),
            ("אב\u{200d}ג Target", "ב"),
            ("יה\u{200d}יה Target", "ה"),
        ] {
            let mut app = viewer(source);
            assert_eq!(submit(&mut app, query), source.matches(query).count());
            let output = draw(&ctx, &mut app);
            let mut marks = highlights(&output, true);
            assert!(!marks.is_empty(), "{source:?}");
            marks.extend(highlights(&output, false));
            for (ch, rect) in painted_glyphs(&output) {
                assert_eq!(
                    marks.iter().any(|r| r.contains(rect.center())),
                    query.contains(ch),
                    "{source:?}: {ch}"
                );
            }
        }
    }
}

#[test]
fn reversed_text_does_not_move_a_preceding_emoji_or_ligature_match() {
    let ctx = egui::Context::default();
    for (text, query) in [("👩🏾‍🚒", "🏾"), ("🏳️‍🌈", "🌈"), ("fii", "i")] {
        let mark = |suffix: &str| {
            let mut app = viewer(&format!("A {text} end{suffix}"));
            assert!(submit(&mut app, query) > 0);
            highlights(&draw(&ctx, &mut app), true)[0]
        };
        assert_eq!(mark(""), mark(" שלום"), "{text}");
    }
}

#[test]
fn mixed_direction_phrase_leaves_unmatched_letters_unpainted() {
    let mut app = viewer("שלום Z");
    assert_eq!(submit(&mut app, "ום Z"), 1);
    let output = draw(&egui::Context::default(), &mut app);
    let marks = highlights(&output, true);
    assert!(!marks.is_empty());
    for (ch, rect) in painted_glyphs(&output) {
        assert_eq!(
            marks.iter().any(|r| r.contains(rect.center())),
            "ום Z".contains(ch)
        );
    }
}

#[test]
fn system_font_accents_stay_with_their_letters() {
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    crate::ui::fonts::install_system_fonts(&mut fonts);
    ctx.set_fonts(fonts);
    for (source, query) in [
        ("מַ", "מ"),
        ("مَ", "م"),
        ("مَرْحَبًا Target", "Target"),
        ("בְּרֵאשִׁית Target", "Target"),
    ] {
        let mut app = viewer(source);
        assert_eq!(submit(&mut app, query), 1);
        let output = draw(&ctx, &mut app);
        let marks = highlights(&output, true);
        assert!(!marks.is_empty());
        for (ch, rect) in painted_glyphs(&output) {
            assert_eq!(
                marks.iter().any(|r| r.contains(rect.center())),
                query.contains(ch),
                "{source}: {ch}"
            );
        }
    }
}

#[test]
fn list_highlights_follow_f3_zoom_and_query_changes() {
    let mut app = viewer("- **First** file\n- **Next** file\n- **Last** file");
    let ctx = egui::Context::default();
    assert_eq!(submit(&mut app, "i"), 4);
    let initial = draw(&ctx, &mut app);
    assert!(highlights(&initial, true)[0].intersects(label(&initial, "First")));
    for word in ["First", "Next", "Last"] {
        press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::NONE);
        let output = draw(&ctx, &mut app);
        let mark = highlights(&output, true)[0];
        assert!(mark.width() > 0.0);
        assert!((mark.center().y - label(&output, word).center().y).abs() < 1.0);
    }
    app.font_size = 24.0;
    press(&ctx, &mut app, egui::Key::F3, egui::Modifiers::SHIFT);
    let output = draw(&ctx, &mut app);
    assert!(
        (highlights(&output, true)[0].center().y - label(&output, "Next").center().y).abs() < 1.0
    );
    assert_eq!(submit(&mut app, "Last"), 1);
    let output = draw(&ctx, &mut app);
    assert!(highlights(&output, true)[0].contains(label(&output, "Last").center()));
    assert!(highlights(&output, false).is_empty());
}

#[test]
fn highlights_realign_when_queued_fonts_take_effect() {
    let ctx = egui::Context::default();
    let mut app = viewer("iiiiiiiiiiiiiiiiiiiiiiiiiiii **Target**");
    assert_eq!(submit(&mut app, "Target"), 1);
    let before = draw(&ctx, &mut app);
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Proportional,
        fonts.families[&egui::FontFamily::Monospace].clone(),
    );
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        // The viewer installs the system fonts before drawing this pass.
        ctx.set_fonts(fonts.clone());
        app.markdown_document.invalidate_after_font_change(&ctx);
        app.show_content(ui);
    });
    let after = draw(&ctx, &mut app);
    let target = label(&after, "Target");
    assert!(target.left() > label(&before, "Target").right());
    assert!(highlights(&after, true)[0].contains(target.center()));
}

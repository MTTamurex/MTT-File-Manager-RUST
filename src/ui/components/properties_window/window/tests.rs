use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::infrastructure::windows::file_properties::PropertiesTarget;

#[test]
fn the_selected_tab_meets_the_page_without_overpainting_the_join() {
    let ctx = egui::Context::default();
    theme::apply_theme_visuals(&ctx, ThemeMode::GitHubDark);
    let mut model = WindowModel::new(PropertiesTarget::File("file.txt".into()));
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(480., 560.),
        )),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        layout(ui, &mut model, egui::ViewportId::ROOT, &mut Vec::new());
    });
    let fill = theme::current_palette(&ctx).unwrap().surface;
    let mut pieces = output.shapes.iter().filter_map(|entry| match &entry.shape {
        egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.width() > 40. => Some(rect),
        _ => None,
    });
    let tab = pieces.next().unwrap();
    let page = pieces.next().unwrap();
    assert_eq!(tab.rect.bottom(), page.rect.top());
    assert!(page.stroke.is_empty());
    assert!(pieces.next().is_none());
}

#[test]
fn the_highlight_follows_the_visible_page_on_the_click_frame() {
    let ctx = egui::Context::default();
    let mut model = WindowModel::new(PropertiesTarget::File("file.txt".into()));
    let fill = egui::Color32::from_gray(120).gamma_multiply(0.6);
    let frame = |model: &mut WindowModel, events| {
        let mut selected = None;
        let output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| selected = tab_strip(ui, model, &mut Vec::new(), fill),
        );
        (output, selected)
    };
    for tab in [Tab::Security, Tab::General] {
        let (output, _) = frame(&mut model, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                egui::Shape::Text(label) if label.galley.text() == tab_label(tab) => {
                    Some(label.pos + label.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut model,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        let (clicked, selected) = frame(&mut model, vec![button(false)]);
        assert_eq!(model.tab, tab);
        assert!(selected.is_some_and(|rect| rect.contains(pos)));
        let mut fills = clicked
            .shapes
            .iter()
            .filter_map(|entry| match &entry.shape {
                egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
                _ => None,
            });
        assert_eq!(fills.next(), selected);
        assert!(fills.next().is_none());
    }
}

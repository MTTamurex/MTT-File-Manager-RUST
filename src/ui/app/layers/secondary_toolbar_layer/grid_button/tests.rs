use super::*;

struct Button {
    ctx: egui::Context,
    icons: SvgIconManager,
    view: ViewMode,
    layout: ThumbnailLayout,
    locked: bool,
    computer: bool,
}

impl Button {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Self {
            ctx,
            icons: SvgIconManager::default(),
            view: ViewMode::List,
            layout: ThumbnailLayout::Normal,
            locked: false,
            computer: false,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<Action>) {
        let mut action = None;
        let output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 320.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = super::super::ITEM_GAP;
                    if self.locked {
                        ui.disable();
                    }
                    action = show(ui, &mut self.icons, self.view, self.layout, self.computer);
                });
            },
        );
        (output, action)
    }

    fn bounds(&mut self, label: &str) -> egui::Rect {
        let (output, _) = self.frame(vec![]);
        let tree = output.platform_output.accesskit_update.unwrap();
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing control: {label}"))
            .1
            .bounds()
            .unwrap();
        egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        )
    }

    fn click(&mut self, label: &str) -> Option<Action> {
        let pos = self.bounds(label).center();
        let events = |pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        assert_eq!(self.frame(events(true)).1, None);
        self.frame(events(false)).1
    }
}

#[test]
fn the_grid_shortcut_and_arrow_have_separate_click_targets() {
    for scale in [1.0, 1.25, 2.0] {
        let mut button = Button::new();
        button.ctx.set_pixels_per_point(scale);
        let grid = t!("secondary_toolbar.grid");
        let arrow = t!("settings.grid_layout");
        let icon_rect = button.bounds(&grid);
        let arrow_rect = button.bounds(&arrow);
        assert!(icon_rect.right() <= arrow_rect.left());
        assert_eq!(icon_rect.union(arrow_rect).width(), 28.0 + ARROW_WIDTH);
        assert_eq!(button.click(&grid), Some(Action::Activate));
        assert!(!egui::Popup::is_any_open(&button.ctx));
        let views = [
            ViewMode::Grid,
            ViewMode::List,
            ViewMode::ColumnList,
            ViewMode::Miller,
        ];
        let choices = grid_layout_choices();
        for (index, view) in views.into_iter().enumerate() {
            let (current, current_label) = &choices[index];
            let (next, next_label) = &choices[(index + 1) % choices.len()];
            button.view = view;
            button.layout = *current;
            assert_eq!(button.click(&arrow), None);
            assert!(egui::Popup::is_any_open(&button.ctx));
            let (output, _) = button.frame(vec![]);
            let tree = output.platform_output.accesskit_update.unwrap();
            let selected: Vec<_> = tree
                .nodes
                .iter()
                .filter(|(_, node)| node.toggled() == Some(egui::accesskit::Toggled::True))
                .filter_map(|(_, node)| node.label())
                .filter(|&text| text != grid.as_ref())
                .collect();
            assert_eq!(selected, [current_label.as_ref()]);
            assert_eq!(button.click(next_label), Some(Action::Choose(*next)));
            assert!(!egui::Popup::is_any_open(&button.ctx));
        }
    }
}

#[test]
fn a_lock_closes_the_picker_and_drive_cards_keep_the_main_shortcut() {
    let mut button = Button::new();
    let arrow = t!("settings.grid_layout");
    let grid = t!("secondary_toolbar.grid");
    assert_eq!(button.click(&arrow), None);
    assert!(egui::Popup::is_any_open(&button.ctx));
    button.locked = true;
    button.frame(vec![]);
    assert!(!egui::Popup::is_any_open(&button.ctx));
    assert_eq!(button.click(&grid), None);
    assert_eq!(button.click(&arrow), None);
    assert!(!egui::Popup::is_any_open(&button.ctx));
    button.locked = false;
    button.computer = true;
    assert_eq!(button.click(&grid), Some(Action::Activate));
    assert_eq!(button.click(&arrow), None);
    assert!(!egui::Popup::is_any_open(&button.ctx));
}

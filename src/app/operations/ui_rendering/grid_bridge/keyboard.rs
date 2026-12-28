use crate::app::operations::navigation::process_grid_keyboard_input;
use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
use crate::app::ImageViewerApp;
use crate::application::grouping::{grid_visual_slots, resolve_visual_slot, GroupKey};
use crate::ui::cache::FxHashSet;
use crate::ui::components::item_slot::layout::GridLayout;
use crate::ui::views::grid_view::Gallery;
use eframe::egui::{Key, Ui};

#[derive(Default)]
pub(super) struct Navigation {
    pub destination: Option<usize>,
    pub enter_pressed: bool,
    pub selected_is_visible: bool,
}

pub(super) fn resolve(
    app: &ImageViewerApp,
    ui: &Ui,
    layout: GridLayout,
    collapsed: &FxHashSet<GroupKey>,
    gallery: Option<&Gallery>,
) -> Navigation {
    if ui.ctx().egui_wants_keyboard_input() {
        return Navigation::default();
    }
    let properties = app.shortcuts.get(ShortcutAction::Properties);
    if let Some(gallery) = gallery {
        return Navigation {
            destination: gallery.navigate(ui, app.selected_item),
            enter_pressed: ui.input(|input| {
                input.key_pressed(Key::Enter)
                    && ShortcutBinding::from_modifiers(Key::Enter, input.modifiers) != properties
            }),
            selected_is_visible: app
                .selected_item
                .is_some_and(|i| gallery.item_rect(i).is_some()),
        };
    }
    let cols = layout.columns(ui.available_width());
    let slots = grid_visual_slots(
        &app.group_projection,
        Some(collapsed),
        app.items.len(),
        cols,
    );
    let current = app
        .selected_item
        .and_then(|selected| slots.iter().position(|index| *index == Some(selected)));
    let result = process_grid_keyboard_input(
        ui,
        current,
        slots.len(),
        cols,
        layout.item_size.y + layout.padding,
        ui.available_height(),
        Some(properties),
    );
    Navigation {
        destination: result.new_index.and_then(|next| {
            resolve_visual_slot(
                &slots,
                next,
                current,
                cols,
                ui.input(|i| i.key_pressed(Key::ArrowRight)),
            )
        }),
        enter_pressed: result.enter_pressed,
        selected_is_visible: current.is_some(),
    }
}

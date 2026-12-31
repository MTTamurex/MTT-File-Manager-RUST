use super::{address_bar, AddressBar, ToolbarAction, INPUT_HEIGHT};
use crate::ui::components::inline_rename::add_text_context_menu;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::svg_icons::{icon_image, SvgIconManager};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

fn input_id() -> egui::Id {
    egui::Id::new("local_search_input")
}

/// Resume at the end of the query, even if the field previously had a selection.
/// TextEdit will handle the original events and report the edit in this pass.
pub(in crate::ui) fn focus_local_search(ctx: &egui::Context) {
    let id = input_id();
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state.cursor.set_char_range(None);
        state.store(ctx, id);
    }
    ctx.memory_mut(|memory| memory.request_focus(id));
}

pub(super) fn render(
    ui: &mut egui::Ui,
    svg_manager: &mut SvgIconManager,
    query: &mut String,
    include_subfolders: bool,
    address: &AddressBar<'_>,
    address_id: egui::Id,
    search_size: Option<egui::Vec2>,
) -> Option<ToolbarAction> {
    const BUTTON: f32 = 22.0;
    let size = search_size.unwrap_or_else(|| {
        egui::vec2(
            (ui.available_width() * 0.34).clamp(100.0, 250.0),
            INPUT_HEIGHT,
        )
    });
    let (field, container) = ui.allocate_exact_size(size, egui::Sense::click());
    ui.painter().rect(
        field,
        ui.style().interact(&container).corner_radius,
        theme::input_bg_color(ui.ctx()),
        ui.visuals().widgets.inactive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let mut contents = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field.shrink2(egui::vec2(6.0, 1.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    contents.spacing_mut().item_spacing.x = 2.0;
    if size.x >= 100.0 || query.is_empty() {
        icon_image(&mut contents, svg_manager, "search", 14.0);
    }

    // Keep the folder toggle fixed at the right edge when the clear button appears.
    let toggle = egui::Rect::from_center_size(
        egui::pos2(field.right() - 3.0 - BUTTON / 2.0, field.center().y),
        egui::Vec2::splat(BUTTON),
    );
    let clear = (!query.is_empty()).then(|| toggle.translate(egui::vec2(-BUTTON - 2.0, 0.0)));
    let text = egui::Rect::from_min_max(
        contents.available_rect_before_wrap().min,
        egui::pos2(clear.unwrap_or(toggle).left() - 2.0, field.bottom() - 1.0),
    );
    let address_first = address.editing && address_finishes_first(ui, address_id, field);
    // Typing can focus the field and Enter can release it in this same pass.
    // egui's lost_focus can also refer to an older edit before Ctrl+L.
    let id = input_id();
    let had_focus = ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
    let response = ui.place(
        text,
        egui::TextEdit::singleline(query)
            .id(id)
            .interactive(!address_first)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
            .hint_text(
                egui::RichText::new(t!("toolbar.search_placeholder"))
                    .color(theme::secondary_text_color(ui.ctx())),
            )
            .text_color(theme::text_color(ui.ctx()))
            .vertical_align(egui::Align::Center),
    );
    let mut result = action(
        ui,
        &response,
        query,
        had_focus,
        *address.focus_request || address_first,
    );
    if let Some(rect) = clear {
        if address_bar::render_centered_clear_button(
            ui,
            rect,
            "clear_search",
            &t!("toolbar.clear_search"),
        )
        .clicked()
            && !address_first
        {
            query.clear();
            result = Some(ToolbarAction::Search(String::new()));
        }
    }
    let subfolders = ui.place(toggle, |ui: &mut egui::Ui| {
        settings_ui::icon_toggle_button_sized(
            ui,
            SettingsIcon::Folder,
            include_subfolders,
            &t!("toolbar.include_subfolders"),
            BUTTON,
        )
    });
    if !address_first && (container.clicked() || subfolders.clicked()) {
        response.request_focus();
        if subfolders.clicked() {
            result = Some(ToolbarAction::ToggleSearchSubfolders);
        }
    }
    result
}

/// Search renders before the address editor. A later mouse press must not
/// transfer an earlier Enter or Escape to the search box.
fn address_finishes_first(ui: &egui::Ui, address_id: egui::Id, search_rect: egui::Rect) -> bool {
    if !ui.memory(|m| {
        m.has_focus(address_id) || (m.had_focus_last_frame(address_id) && m.focused().is_none())
    }) {
        return false;
    }
    ui.input(|input| {
        let mut finished = false;
        for event in &input.events {
            match event {
                egui::Event::Key {
                    key: egui::Key::Enter | egui::Key::Escape,
                    modifiers,
                    pressed: true,
                    ..
                } if modifiers.matches_logically(egui::Modifiers::NONE) => finished = true,
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } => return finished && search_rect.contains(*pos),
                _ => {}
            }
        }
        false
    })
}

fn action(
    ui: &mut egui::Ui,
    response: &egui::Response,
    query: &mut String,
    had_focus: bool,
    address_owns_keys: bool,
) -> Option<ToolbarAction> {
    let menu = add_text_context_menu(ui, response, query, false);
    // Enter may arrive in the same frame as the click that focuses search.
    let owns_keys = !address_owns_keys
        && !menu.menu_active
        && (had_focus
            || response.has_focus()
            || response.clicked()
            || response.is_pointer_button_down_on());
    let submit =
        owns_keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let clear = owns_keys
        && !query.is_empty()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if clear {
        query.clear();
    }
    if clear || response.changed() || menu.text_changed {
        Some(ToolbarAction::Search(query.clone()))
    } else {
        submit.then_some(ToolbarAction::SubmitSearch)
    }
}

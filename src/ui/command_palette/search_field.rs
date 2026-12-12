use super::{input_id, keyboard::Keys, layout};
use crate::app::command_palette::CommandPaletteState;
use crate::ui::{
    components::settings_ui::{self, SettingsIcon},
    theme,
};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(
    ui: &mut egui::Ui,
    field: egui::Rect,
    state: &mut CommandPaletteState,
    keys: &Keys,
) -> (egui::Response, bool) {
    let colors = theme::settings_colors(ui.ctx());
    let field = field.shrink2(egui::vec2(layout::PADDING, 0.0));
    let container = ui.interact(field, ui.id().with("search_frame"), egui::Sense::hover());
    let frame = ui.painter().add(egui::Shape::Noop);
    let show_clear = !state.query.is_empty();
    let edit = egui::Rect::from_min_max(
        field.left_top() + egui::vec2(34.0, 1.0),
        field.right_bottom() - egui::vec2(if show_clear { 36.0 } else { 10.0 }, 1.0),
    );
    let id = input_id();
    if state.request_focus {
        // The query is new on each opening; its caret, IME and undo state must be new too.
        egui::text_edit::TextEditState::default().store(ui.ctx(), id);
    }
    let placeholder = t!("command_palette.placeholder");
    let mut input = ui.put(
        edit,
        egui::TextEdit::singleline(&mut state.query)
            .id(id)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .hint_text(egui::RichText::new(placeholder.as_ref()).color(colors.secondary))
            .text_color(colors.text)
            .vertical_align(egui::Align::Center),
    );
    let mut cleared = false;
    if show_clear {
        let pos = egui::pos2(field.right() - 32.0, field.center().y - 14.0);
        let mut controls = layout::region(
            ui,
            egui::Rect::from_min_size(pos, egui::Vec2::splat(28.0)),
            "search_controls",
            egui::Layout::left_to_right(egui::Align::Center),
        );
        let clear = settings_ui::icon_button(
            &mut controls,
            SettingsIcon::Close,
            &t!("search.clear_query"),
        );
        if keys.activates(&clear) {
            state.query.clear();
            input.mark_changed();
            input.request_focus();
            cleared = true;
        }
    }
    if state.request_focus || keys.up || keys.down {
        input.request_focus();
        state.request_focus = false;
    }
    let focus = input.has_focus();
    let border = if focus {
        colors.accent
    } else if container.contains_pointer() {
        colors.secondary
    } else {
        colors.card_border
    };
    ui.painter().set(
        frame,
        egui::epaint::RectShape::new(
            field,
            6.0,
            theme::input_bg_color(ui.ctx()),
            egui::Stroke::new(if focus { 1.5 } else { 1.0 }, border),
            egui::StrokeKind::Inside,
        ),
    );
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Search,
        egui::pos2(field.left() + 17.0, field.center().y),
        16.0,
        if focus {
            colors.accent
        } else {
            colors.secondary
        },
    );
    // Clicking the inset outside the edit still focuses the field.
    let icon_hit = egui::Rect::from_min_max(field.min, egui::pos2(edit.left(), field.bottom()));
    if ui
        .interact(
            icon_hit,
            ui.id().with("search_icon_hit"),
            egui::Sense::click() - egui::Sense::focusable_noninteractive(),
        )
        .clicked_by(egui::PointerButton::Primary)
    {
        input.request_focus();
    }
    (input, cleared)
}

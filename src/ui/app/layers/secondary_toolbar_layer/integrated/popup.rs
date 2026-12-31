//! Submenus replace the rows in the same anchored popup. This also works when
//! there isn't room on either side of the parent for another menu.
use super::super::criteria_menu::{self, Action};
use super::super::menu_popup_style;
use crate::domain::list_columns::ColumnId;
use crate::ui::{held_keys, svg_icons::SvgIconManager, theme};
use eframe::egui::{self, Button, Id, Key, Popup, Response, Ui};
use rust_i18n::t;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Page {
    Actions,
    Sort,
    View,
    More,
    Folders,
    Group,
    Grid,
}

impl Page {
    pub const MAIN: [Self; 3] = [Self::Actions, Self::Sort, Self::View];

    pub fn label(self) -> Cow<'static, str> {
        match self {
            Self::Actions => t!("secondary_toolbar.actions"),
            Self::Sort => t!("secondary_toolbar.sort"),
            Self::View => t!("context_menu.view"),
            Self::More => t!("secondary_toolbar.more_commands"),
            Self::Folders => t!("secondary_toolbar.folder_position"),
            Self::Group => t!("secondary_toolbar.group_by"),
            Self::Grid => t!("settings.grid_layout"),
        }
    }

    pub fn id(self) -> Id {
        Id::new(("caption_commands", self))
    }

    pub fn button_id(self) -> Id {
        self.id().with("button")
    }

    fn parent(self, root: Self) -> Option<Self> {
        if self == root {
            return None;
        }
        Some(match self {
            Self::Group | Self::Folders => Self::Sort,
            Self::Grid => Self::View,
            _ => Self::More,
        })
    }
}

/// The main input handler runs before the toolbar and polls native keys too.
pub(in crate::ui::app) fn owns_input(ctx: &egui::Context) -> bool {
    let mut roots = Page::MAIN.into_iter().chain([Page::More]);
    if Popup::is_any_open(ctx) {
        return roots.any(|page| Popup::is_id_open(ctx, page.id()));
    }
    ctx.input(|i| {
        i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)
    }) && ctx.memory(|m| roots.any(|page| m.has_focus(page.button_id())))
}

pub(super) struct Menu<'a> {
    pub ui: &'a mut Ui,
    pub page: Page,
    next: Option<Page>,
    focus: Vec<(Id, egui::Rect)>,
}

impl Menu<'_> {
    pub fn separator(&mut self) {
        self.ui.separator();
    }

    fn track(&mut self, row: &Response) {
        if row.enabled() {
            self.focus.push((row.id, row.rect));
        }
    }

    pub fn item(&mut self, button: Button<'_>, enabled: bool) -> bool {
        // Preserve the whole operation name, especially permanent deletion.
        let row = self.ui.add_enabled(enabled, button.wrap());
        self.picked(row)
    }

    fn picked(&mut self, row: Response) -> bool {
        self.track(&row);
        if row.clicked() {
            self.ui.close();
            return true;
        }
        false
    }

    pub fn choice(&mut self, label: &str, selected: bool, enabled: bool) -> bool {
        self.selectable(Button::new(label), selected, enabled)
    }

    pub fn selectable(&mut self, button: Button<'_>, selected: bool, enabled: bool) -> bool {
        let row = self.ui.add_enabled(enabled, checked(button, selected));
        self.picked(row)
    }

    pub fn criteria<T: Copy + PartialEq>(
        &mut self,
        current: T,
        choices: impl IntoIterator<Item = (T, String)>,
        column: impl Fn(T) -> Option<ColumnId>,
    ) -> Option<Action<T>> {
        let mut picked = None;
        for (mode, label) in choices {
            if let Some(id) = column(mode) {
                let (choice, remove) = self
                    .ui
                    .push_id(id, |ui| {
                        criteria_menu::extra_row(ui, &label, |ui, size| {
                            ui.add_sized(size, checked(Button::new(&label), current == mode))
                        })
                    })
                    .inner;
                if self.picked(choice.on_hover_text(&label)) {
                    picked = Some(Action::Select(mode));
                } else if self.picked(remove) {
                    picked = Some(Action::Remove(id));
                }
            } else if self.choice(&label, current == mode, true) {
                picked = Some(Action::Select(mode));
            }
        }
        picked
    }

    pub fn branch(&mut self, page: Page, button: Button<'_>, current: &str, enabled: bool) {
        let button = if current.is_empty() {
            button.shortcut_text("›")
        } else {
            let hint = crate::ui::preview_panel::utils::truncate_text_to_fit(
                current,
                self.ui.available_width() * 0.33,
                &egui::TextStyle::Button.resolve(self.ui.style()),
                self.ui,
            );
            button.shortcut_text(format!("{hint}   ›"))
        };
        let mut row = self.ui.add_enabled(enabled, button.truncate());
        if !current.is_empty() && row.hovered() {
            row = row.on_hover_text(format!("{}: {current}", page.label()));
        }
        self.track(&row);
        if row.clicked()
            || (row.enabled()
                && row.has_focus()
                && self.ui.input(|i| i.key_pressed(Key::ArrowRight)))
        {
            self.next = Some(page);
        }
    }

    fn back(&mut self, parent: Page) {
        let row = self.ui.button(format!("‹   {}", self.page.label()));
        self.track(&row);
        if row.clicked()
            || self
                .ui
                .input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::Backspace))
        {
            self.next = Some(parent);
        }
        self.separator();
    }

    fn navigate(&self, initial_focus: bool) {
        let len = self.focus.len();
        if len == 0 || self.next.is_some() {
            return;
        }
        let current = self
            .ui
            .memory(|m| m.focused())
            .and_then(|id| self.focus.iter().position(|(row, _)| *row == id));
        let index = self.ui.input(|i| {
            let tab = i.key_pressed(Key::Tab);
            if i.key_pressed(Key::ArrowUp) || (tab && i.modifiers.shift) {
                Some(current.map_or(len - 1, |n| (n + len - 1) % len))
            } else if i.key_pressed(Key::ArrowDown) || tab {
                Some(current.map_or(0, |n| (n + 1) % len))
            } else if i.key_pressed(Key::End) {
                Some(len - 1)
            } else if i.key_pressed(Key::Home) || initial_focus {
                Some(0)
            } else {
                None
            }
        });
        if let Some(index) = index {
            let (id, rect) = self.focus[index];
            self.ui.memory_mut(|m| m.request_focus(id));
            self.ui.scroll_to_rect(rect, None);
        }
    }
}

fn checked(button: Button<'_>, selected: bool) -> impl egui::Widget + '_ {
    move |ui: &mut Ui| {
        let button = button.selected(selected).truncate();
        if !selected {
            return ui.add(button);
        }
        // Some system fonts lack a check mark. Reserve its own column even
        // when the label is truncated or the menu needs a scrollbar.
        let id = Id::new("check");
        let mark = egui::Atom::custom(id, egui::Vec2::splat(14.0));
        let row = button.right_text(mark).atom_ui(ui);
        if let Some(rect) = row.rect(id) {
            let center = rect.center();
            ui.painter().line(
                vec![
                    center + egui::vec2(-5.0, 0.0),
                    center + egui::vec2(-1.5, 3.5),
                    center + egui::vec2(5.0, -4.0),
                ],
                egui::Stroke::new(1.7, theme::text_color(ui.ctx())),
            );
        }
        row.response
    }
}

pub(super) fn icon_button(
    ui: &Ui,
    icons: &mut SvgIconManager,
    icon: &str,
    label: &str,
) -> Button<'static> {
    let color = if matches!(icon, "delete" | "broom") {
        ui.visuals().error_fg_color
    } else {
        theme::text_color(ui.ctx())
    };
    if let Some(image) = icons.get_icon(ui.ctx(), icon, 32, color.to_array()) {
        Button::image_and_text((image.id(), egui::Vec2::splat(16.0)), label.to_owned()).gap(8.0)
    } else {
        Button::new(label.to_owned())
    }
}

pub(super) fn show(button: &Response, root: Page, contents: impl FnOnce(&mut Menu<'_>)) {
    let ctx = &button.ctx;
    let id = root.id();
    if !button.enabled() {
        Popup::close_id(ctx, id);
        return;
    }
    let was_open = Popup::is_id_open(ctx, id);
    if !was_open && !button.clicked() {
        if button.has_focus() && ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            Popup::open_id(ctx, id);
        } else {
            return;
        }
    }
    // Keep only the path through the menu, never a copy of the pane's state.
    let (page, entering) = if was_open {
        ctx.data(|d| d.get_temp::<(Page, bool)>(id))
            .unwrap_or((root, false))
    } else {
        (root, !button.clicked_by(egui::PointerButton::Primary))
    };
    let screen = ctx.content_rect();
    let width = match root {
        Page::View => 196.0,
        _ => 246.0,
    };
    let height = (screen.bottom() - button.rect.bottom() - 26.0).clamp(28.0, 400.0);
    let shown = Popup::menu(button)
        .id(id)
        .gap(4.0)
        .align_alternatives(&[egui::RectAlign::BOTTOM_END])
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_popup_style(ui.style_mut());
            // Font preferences scale the glyphs without changing FontId::size.
            let text_height = ui.text_style_height(&egui::TextStyle::Button);
            let width = width * (text_height / 18.0).max(1.0);
            ui.set_width(width.min(screen.width() - 32.0));
            // The area remembers its last size, including a shorter submenu.
            ui.set_max_height(height);
            ui.spacing_mut().button_padding = egui::vec2(6.0, 3.0);
            ui.spacing_mut().interact_size.y = (text_height + 6.0).max(26.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(page)
                .min_scrolled_height(0.0)
                .max_height(height)
                .auto_shrink([false, true]);
            if !was_open || entering {
                scroll = scroll.vertical_scroll_offset(0.0);
            }
            scroll.show(ui, |ui| {
                let mut menu = Menu {
                    ui,
                    page,
                    next: None,
                    focus: Vec::new(),
                };
                if let Some(parent) = page.parent(root) {
                    menu.back(parent);
                }
                contents(&mut menu);
                menu.navigate(entering);
                if let Some(next) = menu.next {
                    held_keys::reserve_activation_keys(ctx);
                    ctx.data_mut(|d| d.insert_temp(id, (next, true)));
                    ctx.request_repaint();
                } else if entering || !was_open {
                    // The first sizing pass disables every row. Defer keyboard
                    // focus until the first visible pass has an enabled target.
                    let pending = entering && menu.ui.is_sizing_pass();
                    ctx.data_mut(|d| d.insert_temp(id, (page, pending)));
                }
            });
        });
    if shown.is_some() || was_open {
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        if !was_open {
            held_keys::reserve_activation_keys(ctx);
        } else if !Popup::is_id_open(ctx, id) {
            held_keys::reserve_on_dismissal(ctx);
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                button.request_focus();
            }
        }
        // File views read raw events even on the frame that dismisses a menu.
        let over_menu = shown
            .as_ref()
            .is_some_and(|r| r.response.contains_pointer());
        ctx.input_mut(|input| {
            if over_menu {
                input.smooth_scroll_delta = egui::Vec2::ZERO;
            }
            input.events.retain(|e| {
                !(over_menu && matches!(e, egui::Event::MouseWheel { .. }))
                    && !matches!(
                        e,
                        egui::Event::Key { pressed: true, .. }
                            | egui::Event::Text(_)
                            | egui::Event::Ime(_)
                            | egui::Event::Copy
                            | egui::Event::Cut
                            | egui::Event::Paste(_)
                    )
            })
        });
    }
}

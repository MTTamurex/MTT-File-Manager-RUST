use crate::app::{dual_panel::ActivePanel, ImageViewerApp};
use crate::domain::{special_paths, tab_appearance::TabAppearance};
use crate::tabs::TabTarget;
use crate::ui::dialog_input::{composition_uses_input, consume_enter};
use eframe::egui;
use rust_i18n::t;

pub(super) struct Finder {
    query: String,
    composing: bool,
    selected: usize,
    rows: Vec<Row>,
}

struct Row {
    target: TabTarget,
    label: String,
    searchable: String,
    color: Option<[u8; 3]>,
}

fn normalized(s: &str) -> String {
    s.to_lowercase().replace('/', "\\")
}

impl Row {
    fn new(
        target: TabTarget,
        number: usize,
        automatic: &str,
        path: &str,
        appearance: &TabAppearance,
    ) -> Self {
        let mut context = t!("tray.tab_number", number = number).into_owned();
        if let Some((side, _)) = target.panel {
            let panel = match side {
                ActivePanel::Left => t!("tray.left_panel"),
                ActivePanel::Right => t!("tray.right_panel"),
            };
            context.push_str(&format!(" · {panel}"));
        }
        let location = if special_paths::is_virtual_path(path) {
            special_paths::search_base_from_view_path(path).unwrap_or(automatic)
        } else {
            path
        };
        let title = appearance.title(automatic);
        let mut label = format!("{context}  ·  {title}");
        if title != location {
            label.push_str(&format!("  —  {location}"));
        }
        Self {
            target,
            searchable: normalized(&format!("{title}\n{automatic}\n{location}")),
            label,
            color: appearance.color,
        }
    }
}

impl Finder {
    pub(super) fn new(app: &ImageViewerApp) -> Self {
        let mut rows = Vec::new();
        for (index, workspace) in app.tab_manager.tabs.iter().enumerate() {
            let mut add = |panel, path: &str, appearance: &TabAppearance| {
                rows.push(Row::new(
                    TabTarget {
                        workspace: workspace.id,
                        panel,
                    },
                    index + 1,
                    &super::automatic_title(app, path),
                    path,
                    appearance,
                ));
            };
            add(None, &workspace.path, &workspace.appearance);
            if let Some(tabs) = workspace
                .dual_panel_tabs
                .as_ref()
                .filter(|_| workspace.dual_panel_enabled)
            {
                for side in [ActivePanel::Left, ActivePanel::Right] {
                    for tab in &tabs.panel(side).tabs {
                        add(Some((side, tab.id)), &tab.snapshot.path, &tab.appearance);
                    }
                }
            }
        }
        Self {
            query: String::new(),
            composing: false,
            selected: 0,
            rows,
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        focus: bool,
        cancel: &mut bool,
    ) -> Option<TabTarget> {
        ui.heading(t!("tabs.find"));
        ui.add_space(6.0);
        let id = ui.id().with("tab_filter");
        if focus {
            egui::text_edit::TextEditState::default().store(ui.ctx(), id);
        }
        let (up, down, enter) = if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                let composing = composition_uses_input(&i.events, &mut self.composing);
                let enter = consume_enter(i);
                let mut pressed = |key| i.consume_key(egui::Modifiers::NONE, key);
                (
                    pressed(egui::Key::ArrowUp) && !composing,
                    pressed(egui::Key::ArrowDown) && !composing,
                    enter && !composing,
                )
            })
        } else {
            self.composing = false;
            (false, false, false)
        };
        if up || down {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        let input = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id(id)
                .hint_text(t!("tabs.find_hint"))
                .desired_width(ui.available_width()),
        );
        if focus || up || down {
            input.request_focus();
        }
        let query = normalized(self.query.trim());
        let matches: Vec<_> = self
            .rows
            .iter()
            .filter(|row| row.searchable.contains(&query))
            .collect();
        if input.changed() || matches.is_empty() {
            self.selected = 0;
        } else if up {
            self.selected = (self.selected + matches.len() - 1) % matches.len();
        } else if down {
            self.selected = (self.selected + 1) % matches.len();
        }
        let mut chosen = None;
        ui.add_space(6.0);
        let height = (ui.ctx().viewport_rect().height() * 0.48).min(360.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if matches.is_empty() {
                    ui.label(t!("tabs.no_matches"));
                }
                for (index, row) in matches.iter().enumerate() {
                    let selected = self.selected == index;
                    let mut text = egui::RichText::new(&row.label);
                    if selected {
                        text = text.strong();
                    }
                    let response = ui.add(
                        egui::Button::selectable(selected, text)
                            .min_size(egui::vec2(ui.available_width(), 32.0))
                            .truncate(),
                    );
                    if let Some([r, g, b]) = row.color {
                        let rect = response.rect.shrink2(egui::vec2(1.0, 4.0));
                        ui.painter().rect_filled(
                            rect.with_max_x(rect.left() + 3.0),
                            1.0,
                            egui::Color32::from_rgb(r, g, b),
                        );
                    }
                    if selected && (up || down || input.changed() || focus) {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() || (selected && enter) {
                        chosen = Some(row.target);
                    }
                    response.on_hover_text(&row.label);
                }
            });
        ui.add_space(8.0);
        *cancel = ui.button(t!("tabs.save_group_cancel")).clicked();
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_keep_the_filter_focused_and_enter_uses_the_visible_target() {
        let ctx = egui::Context::default();
        let target = |workspace| TabTarget {
            workspace,
            panel: None,
        };
        let mut finder = Finder {
            query: String::new(),
            composing: false,
            selected: 0,
            rows: ["Folder A", "Folder B", "Other"]
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    Row::new(target(index), index + 1, name, name, &Default::default())
                })
                .collect(),
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut frame = |focus, events| {
            let mut selected = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    selected = finder.show(ui, focus, &mut false);
                },
            );
            selected
        };
        frame(true, vec![]);
        let enter = || key(egui::Key::Enter, true);
        let release = || key(egui::Key::Enter, false);
        assert_eq!(
            frame(
                false,
                vec![
                    enter(),
                    egui::Event::Ime(egui::ImeEvent::Commit("folder".into()))
                ]
            ),
            None
        );
        assert_eq!(frame(false, vec![enter()]), None);
        frame(false, vec![release(), key(egui::Key::ArrowUp, true)]);
        assert_eq!(frame(false, vec![enter()]), Some(target(1)));
        frame(false, vec![release(), egui::Event::Text(" A".into())]);
        assert_eq!(frame(false, vec![enter()]), Some(target(0)));
        frame(false, vec![release(), egui::Event::Text("xyz".into())]);
        assert_eq!(frame(false, vec![enter()]), None);
    }

    #[test]
    fn custom_label_does_not_hide_folder_or_localized_title_from_search() {
        let row = Row::new(
            TabTarget {
                workspace: 3,
                panel: Some((ActivePanel::Right, 4)),
            },
            2,
            "Documentos",
            r"D:\Folder\Documents",
            &TabAppearance {
                name: "Revisão".into(),
                color: None,
            },
        );
        for term in ["REVISÃO", "documentos", "D:/folder/doc"] {
            assert!(row.searchable.contains(&normalized(term)));
        }
    }
}

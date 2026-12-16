use eframe::egui;
use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::time::Instant;

const VISIBLE_FILES: usize = 3;
const EXPANSION_ID: &str = "additional_active_files";

pub(super) fn snapshot(
    ui: &egui::Ui,
    metrics: &mut super::TransferMetrics,
    paths: Vec<PathBuf>,
    now: Instant,
) -> Vec<PathBuf> {
    // Don't remove a pressed expander or move the footer before mouse-up.
    if ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
        && ui.rect_contains_pointer(ui.response().rect)
    {
        return metrics.names.current();
    }
    metrics.names.snapshot(paths, now)
}

pub(super) fn render_paths(ui: &mut egui::Ui, paths: &[PathBuf]) {
    let width = ui.available_width();
    let row_height = ui.text_style_height(&egui::TextStyle::Body);
    ui.add_space(6.0);
    ui.add_sized(
        [width, row_height],
        egui::Label::new(egui::RichText::new(t!("copy_engine.active_files")).weak())
            .truncate()
            .halign(egui::Align::Min),
    );
    let (preview, extra) = paths.split_at(paths.len().min(VISIBLE_FILES));
    for path in preview {
        file_row(ui, path);
    }
    if extra.is_empty() {
        return;
    }
    let id = ui.make_persistent_id(EXPANSION_ID);
    let mut expanded = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    let header_height = (ui.text_style_height(&egui::TextStyle::Button)
        + 2.0 * ui.spacing().button_padding.y)
        .max(ui.spacing().interact_size.y)
        .max(28.);
    let label = if expanded {
        t!("operation_ui.less")
    } else {
        t!("copy_engine.more_active_files", count = extra.len())
    };
    let toggle_files = ui
        .allocate_ui_with_layout(
            egui::vec2(width, header_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| super::presentation::expander(ui, id, expanded, &label),
        )
        .inner;
    if toggle_files {
        expanded = !expanded;
        ui.data_mut(|data| data.insert_temp(id, expanded));
        ui.ctx().request_repaint();
    }
    if expanded {
        egui::ScrollArea::vertical()
            .id_salt("active_files_scroll")
            .max_height(120.0)
            .min_scrolled_height(row_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for path in extra {
                    file_row(ui, path);
                }
            });
    }
}

fn file_row(ui: &mut egui::Ui, path: &Path) {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    ui.add_sized(
        [
            ui.available_width(),
            ui.text_style_height(&egui::TextStyle::Body),
        ],
        super::presentation::filename_label(name).halign(egui::Align::Min),
    )
    .on_hover_ui(|ui| {
        ui.label(super::display_paths::text(&path.display().to_string()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::settings_ui::context_with_icon_font;

    fn text(shape: &egui::epaint::Shape, result: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(text) => result.push(text.galley.job.text.clone()),
            egui::epaint::Shape::Vec(shapes) => {
                for shape in shapes {
                    text(shape, result);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn large_active_snapshots_keep_the_list_compact() {
        let ctx = context_with_icon_font();
        let paths: Vec<_> = (0..100)
            .map(|index| PathBuf::from(format!("folder/file-{index}.txt")))
            .collect();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(420.0);
            render_paths(ui, &paths);
        });
        // A second frame also covers egui's initial sizing pass.
        output.shapes.extend(
            ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(420.0);
                render_paths(ui, &paths);
            })
            .shapes,
        );
        let mut labels = Vec::new();
        for shape in output.shapes {
            text(&shape.shape, &mut labels);
        }
        for index in 0..3 {
            assert!(labels
                .iter()
                .any(|label| label == &format!("file-{index}.txt")));
        }
        assert!(!labels.iter().any(|label| label == "file-3.txt"));
        assert!(labels.iter().any(|label| label.contains("97")));
    }

    #[test]
    fn expanded_list_fits_extra_rows_and_remembers_expansion_across_short_snapshots() {
        for scale in [1.0, 2.0] {
            let ctx = context_with_icon_font();
            crate::ui::interface_scale::apply(&ctx, scale);
            let paths: Vec<_> = (0..30)
                .map(|i| PathBuf::from(format!("source/file-{i}.bin")))
                .collect();
            let draw = |count, expand| {
                let mut height = 0.0;
                let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_width(420.0);
                    if expand {
                        let id = ui.make_persistent_id(EXPANSION_ID);
                        ui.data_mut(|data| data.insert_temp(id, true));
                    }
                    let before = ui.cursor().top();
                    render_paths(ui, &paths[..count]);
                    height = ui.cursor().top() - before;
                });
                height
            };
            let single = draw(1, false);
            let row = draw(2, false) - single;
            assert!(row > 0.);
            let collapsed = draw(4, false);
            let large = draw(30, true);
            assert!((draw(20, false) - large).abs() <= 1.);
            assert!((draw(5, false) - collapsed - 2. * row).abs() <= 1.);
            assert!((draw(1, false) - single).abs() <= 1.);
            assert!((draw(4, false) - collapsed - row).abs() <= 1.);
        }
    }

    #[test]
    fn expansion_button_still_reacts_when_files_disappear_between_press_and_release() {
        fn center(shape: &egui::epaint::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(text)
                    if text.galley.job.text == t!("operation_ui.less") =>
                {
                    Some(text.galley.rect.translate(text.pos.to_vec2()).center())
                }
                egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(center),
                _ => None,
            }
        }
        for scale in [1.0, 2.0] {
            let ctx = context_with_icon_font();
            crate::ui::interface_scale::apply(&ctx, scale);
            let paths: Vec<_> = (0..4)
                .map(|i| PathBuf::from(format!("source/file-{i}.bin")))
                .collect();
            let mut metrics = super::super::TransferMetrics::default();
            let mut now = Instant::now();
            let mut draw = |paths: &[PathBuf], events, initialize| {
                now += std::time::Duration::from_millis(350);
                let mut open = false;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 600.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(420.0);
                        let id = ui.make_persistent_id(EXPANSION_ID);
                        if initialize {
                            ui.data_mut(|data| data.insert_temp(id, true));
                        }
                        let paths = snapshot(ui, &mut metrics, paths.to_vec(), now);
                        render_paths(ui, &paths);
                        open = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
                    },
                );
                (output, open)
            };
            draw(&paths, vec![], true);
            for _ in 0..4 {
                draw(&paths, vec![], false);
            }
            let (output, _) = draw(&paths, vec![], false);
            let position = output
                .shapes
                .iter()
                .find_map(|shape| center(&shape.shape))
                .unwrap();
            let event = |pressed| {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            assert!(draw(&paths, event(true), false).1);
            assert!(
                !draw(&[], event(false), false).1,
                "Expansion button lost its click at scale {scale}"
            );
        }
    }
}

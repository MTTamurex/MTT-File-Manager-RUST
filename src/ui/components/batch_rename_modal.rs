//! Batch Rename Modal — advanced multi-file renaming with live preview,
//! drag-to-reorder, and conflict detection.

mod layout;
mod preview;
mod reorder;

use crate::app::batch_rename::{BatchRenameState, NumberPosition, NumberSeparator, PreviewRow};
use crate::app::state::ImageViewerApp;
use crate::ui::theme;
use eframe::egui::{self, Color32, Margin, RichText, Sense, Stroke, Vec2};
use rust_i18n::t;

// ── Constants ─────────────────────────────────────────────────────────────────

const HANDLE_WIDTH: f32 = 24.0;
const NUM_WIDTH: f32 = 28.0;
const BACKDROP_ALPHA: u8 = 72;

// ── Entry point ───────────────────────────────────────────────────────────────

/// Renders the batch rename modal.  Must be called every frame while
/// `app.batch_rename_state` is `Some`.
pub fn render_batch_rename_modal(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(state) = &app.batch_rename_state else {
        return;
    };

    let title = t!("batch_rename.title", count = state.sources.len()).to_string();
    let mut open = true;

    let screen_rect = ctx.viewport_rect();

    // ── Backdrop (blocks interaction outside the modal) ──────────────────────
    let mut close_from_backdrop = false;
    egui::Area::new(egui::Id::from("batch_rename_backdrop"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());
            let backdrop_rect = ui.max_rect();
            let backdrop_resp = ui.interact(
                backdrop_rect,
                ui.id().with("batch_rename_backdrop_interact"),
                egui::Sense::click(),
            );
            ui.painter().rect_filled(
                backdrop_rect,
                0.0,
                Color32::from_black_alpha(BACKDROP_ALPHA),
            );
            if backdrop_resp.clicked() {
                close_from_backdrop = true;
            }
        });

    if close_from_backdrop {
        app.batch_rename_state = None;
        return;
    }

    // ESC cancels
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.batch_rename_state = None;
        return;
    }

    let dark_mode = ctx.global_style().visuals.dark_mode;
    let bg_color = if dark_mode {
        theme::palette::surface(ctx, Color32::from_rgb(50, 50, 50))
    } else {
        Color32::from_rgb(250, 250, 250)
    };

    let frame = egui::Frame::new()
        .inner_margin(Margin {
            left: 24,
            right: 24,
            top: 20,
            bottom: 16,
        })
        .corner_radius(10.0)
        .fill(bg_color)
        .stroke(Stroke::new(
            1.0,
            if dark_mode {
                theme::palette::border(ctx, Color32::from_gray(70))
            } else {
                Color32::from_gray(220)
            },
        ))
        .shadow(egui::epaint::Shadow {
            spread: 4,
            blur: 12,
            color: Color32::from_black_alpha(25),
            offset: [0, 3],
        });

    let mut do_apply = false;
    let mut do_cancel = false;

    let width_cap = layout::max_width(ctx);
    let opening_width = (!state.window_size_initialized).then(|| {
        let rows = state
            .initial_preview(|source, name| app.network_location_rename_filename(source, name));
        layout::initial_width(ctx, &rows, frame.total_margin().sum().x, width_cap)
    });
    let window = layout::constrain_height(
        egui::Window::new("").id(egui::Id::new("batch_rename_modal")),
        ctx,
        opening_width.is_some(),
    );
    layout::constrain_width(window, width_cap, opening_width)
        .open(&mut open)
        .title_bar(false)
        .collapsible(false)
        .resizable(true)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .frame(frame)
        .show(ctx, |ui| {
            // We take ownership of the state for the frame, then put it back.
            let mut state = app.batch_rename_state.take().unwrap();
            state.window_size_initialized = true;
            ui.spacing_mut().scroll.floating = false;

            let confirming = state.confirming_preview.is_some();
            let (preview, checks) = state
                .live_preview(|source, name| app.network_location_rename_filename(source, name));
            if checks.refreshing {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            } else if checks.timed_out {
                ctx.request_repaint_after(std::time::Duration::from_secs(5));
            }
            let conflict_count = preview.iter().filter(|row| row.conflict).count();
            let valid_count = preview.len() - conflict_count;
            let warning_rows = usize::from(conflict_count > 0) + usize::from(checks.timed_out);
            let changed = layout::scroll_body(ui, opening_width.is_some(), warning_rows, |ui| {
                // Header
                ui.label(
                    RichText::new(&title)
                        .size(18.0)
                        .strong()
                        .color(theme::text_color(ui.ctx())),
                );

                ui.add_space(14.0);

                let controls_changed = ui
                    .add_enabled_ui(!confirming, |ui| render_controls(ui, &mut state))
                    .inner;

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                ui.label(
                    RichText::new(t!("batch_rename.rename_order"))
                        .strong()
                        .color(theme::text_color(ui.ctx())),
                );
                ui.add_space(2.0);
                let section_gap = ui.text_style_height(&egui::TextStyle::Body);
                let (order_height, preview_height) =
                    layout::list_heights(ui, section_gap, preview.len());
                let reordered = ui
                    .add_enabled_ui(!confirming, |ui| {
                        render_reorderable_list(ui, &mut state, &preview, order_height)
                    })
                    .inner;

                ui.add_space(section_gap);
                let mode_changed = ui
                    .horizontal(|ui| {
                        ui.label(
                            RichText::new(t!("batch_rename.preview"))
                                .strong()
                                .color(theme::text_color(ui.ctx())),
                        );
                        ui.add_enabled(
                            !confirming,
                            egui::Checkbox::new(
                                &mut state.edit_individually,
                                t!("batch_rename.edit_individually"),
                            ),
                        )
                        .changed()
                    })
                    .inner;
                ui.add_space(section_gap);
                let edited = ui
                    .add_enabled_ui(!confirming, |ui| {
                        preview::render(ui, &mut state, &preview, preview_height)
                    })
                    .inner;
                controls_changed || mode_changed || edited || reordered
            });

            if changed {
                ctx.request_repaint();
            }
            let waiting = checks.waiting_for_new_target || changed;
            layout::footer_warnings(ui, conflict_count, checks.timed_out);

            // ── Button row (right-aligned) ───────────────────────────────────
            if !waiting && confirming {
                // If any row's eligibility changed, leave the fresh preview
                // open for review instead of renaming a different set of files.
                do_apply = state.confirming_preview.take().as_deref() == Some(preview.as_slice());
                if !do_apply {
                    ctx.request_repaint();
                }
            }
            let apply_enabled = !waiting && !confirming && valid_count > 0;
            let apply_label = if waiting || confirming {
                t!("batch_rename.checking_destinations").to_string()
            } else {
                t!("batch_rename.btn_rename", count = valid_count).to_string()
            };

            let (apply, cancel) = render_buttons(ui, apply_enabled, &apply_label);
            if apply.clicked() {
                do_apply = state.request_apply(&preview);
                if !do_apply {
                    ctx.request_repaint();
                }
            }
            do_cancel = cancel.clicked();

            // Put state back before deciding apply/cancel
            app.batch_rename_state = Some(state);

            if do_cancel {
                app.batch_rename_state = None;
            } else if do_apply {
                app.apply_batch_rename(preview);
            }
        });

    // If the user closed the window via the X button (title_bar is false, so this
    // only fires if something else sets open = false).
    if !open {
        app.batch_rename_state = None;
    }
}

fn render_buttons(
    ui: &mut egui::Ui,
    apply_enabled: bool,
    apply_label: &str,
) -> (egui::Response, egui::Response) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let apply = ui
            .add_enabled_ui(apply_enabled, |ui| {
                ui.add_sized(
                    Vec2::new(140.0, layout::BUTTON_HEIGHT),
                    egui::Button::new(
                        RichText::new(apply_label)
                            .size(14.0)
                            .strong()
                            .color(theme::accent_text_color(ui.ctx())),
                    )
                    .truncate()
                    .fill(theme::accent_color(ui.ctx())),
                )
            })
            .inner;
        ui.add_space(12.0);
        let cancel = ui.add_sized(
            Vec2::new(90.0, layout::BUTTON_HEIGHT),
            egui::Button::new(
                RichText::new(t!("batch_rename.btn_cancel"))
                    .size(14.0)
                    .color(theme::secondary_text_color(ui.ctx())),
            )
            .truncate()
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, theme::secondary_text_color(ui.ctx()))),
        );
        (apply, cancel)
    })
    .inner
}

// ── Controls row ─────────────────────────────────────────────────────────────

fn render_controls(ui: &mut egui::Ui, state: &mut BatchRenameState) -> bool {
    let mut changed = false;
    let base_name = t!("batch_rename.base_name");
    let position = t!("batch_rename.position");
    let numbering = t!("batch_rename.numbering");
    let color = theme::text_color(ui.ctx());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_width = ui.fonts_mut(|fonts| {
        [&base_name, &position, &numbering]
            .into_iter()
            .map(|text| {
                fonts
                    .layout_no_wrap(text.to_string(), font.clone(), color)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
            .ceil()
    });

    ui.horizontal(|ui| {
        ui.add_sized(
            [label_width, 0.0],
            layout::filename_label(RichText::new(base_name).color(color)),
        );
        changed |= ui
            .add(
                egui::TextEdit::singleline(&mut state.name_template)
                    .desired_width(f32::INFINITY)
                    .hint_text(t!("batch_rename.base_name_hint")),
            )
            .changed();
    });

    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [label_width, 0.0],
            layout::filename_label(RichText::new(position).color(color)),
        );
        egui::ComboBox::from_id_salt("batch_pos")
            .selected_text(state.position.display_name())
            .width(180.0)
            .truncate()
            .show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(
                        &mut state.position,
                        NumberPosition::Suffix,
                        NumberPosition::Suffix.display_name(),
                    )
                    .changed();
                changed |= ui
                    .selectable_value(
                        &mut state.position,
                        NumberPosition::Prefix,
                        NumberPosition::Prefix.display_name(),
                    )
                    .changed();
            });

        ui.label(RichText::new(t!("batch_rename.separator")).color(theme::text_color(ui.ctx())));
        egui::ComboBox::from_id_salt("batch_sep")
            .selected_text(state.separator.display_name())
            .width(200.0)
            .truncate()
            .show_ui(ui, |ui| {
                for sep in [
                    NumberSeparator::Parentheses,
                    NumberSeparator::Underscore,
                    NumberSeparator::Dash,
                    NumberSeparator::Space,
                    NumberSeparator::None,
                ] {
                    let label = sep.display_name();
                    changed |= ui
                        .selectable_value(&mut state.separator, sep, label)
                        .changed();
                }
            });
    });

    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [label_width, 0.0],
            layout::filename_label(RichText::new(numbering).color(color)),
        );
        ui.label(RichText::new(t!("batch_rename.start")).color(theme::text_color(ui.ctx())));
        changed |= ui
            .add(egui::DragValue::new(&mut state.start).range(0..=99999))
            .changed();

        ui.add_space(8.0);
        ui.label(RichText::new(t!("batch_rename.step")).color(theme::text_color(ui.ctx())));
        changed |= ui
            .add(egui::DragValue::new(&mut state.step).range(1..=9999))
            .changed();

        ui.add_space(8.0);
        ui.label(RichText::new(t!("batch_rename.padding")).color(theme::text_color(ui.ctx())));
        changed |= ui
            .add(
                egui::DragValue::new(&mut state.padding)
                    .range(0..=6)
                    .suffix(t!("batch_rename.padding_suffix")),
            )
            .changed();
    });
    changed
}

// ── Reorderable source list ───────────────────────────────────────────────────

fn render_reorderable_list(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    preview: &[PreviewRow],
    height: f32,
) -> bool {
    // Collect filenames before borrowing state mutably
    let filenames: Vec<String> = state
        .sources
        .iter()
        .map(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();

    let is_dragging = state.dragging_idx.is_some();
    let pointer_pos = ui.input(|input| input.pointer.interact_pos());

    let mut drag_started_at: Option<usize> = None;
    let mut drag_released = false;
    let mut hover_target: Option<usize> = None;

    egui::ScrollArea::vertical()
        .id_salt("batch_list_scroll")
        .content_margin(Margin::ZERO)
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false; 2])
        .show_viewport(ui, |ui, viewport| {
            let visible = viewport
                .translate(ui.max_rect().min.to_vec2())
                .intersect(ui.clip_rect());
            ui.set_clip_rect(visible);
            ui.set_min_width(ui.available_width());

            for (i, item) in filenames.iter().enumerate() {
                let is_drag_src = state.dragging_idx == Some(i);
                let has_conflict = preview.get(i).is_some_and(|r| r.conflict);

                let result = ui.push_id(i, |ui| {
                    let row = ui.horizontal(|ui| {
                        ui.set_min_height(layout::FILE_ROW_HEIGHT);

                        // Drag handle — allocate a raw rect with Sense::drag() only so
                        // the cursor stays as a grab/pointer icon and no text is selected.
                        let handle_size = egui::vec2(HANDLE_WIDTH, layout::FILE_ROW_HEIGHT);
                        let (handle_rect, handle) =
                            ui.allocate_exact_size(handle_size, Sense::drag());

                        // Show grab cursor on hover/drag
                        if handle.hovered() || handle.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }

                        // Paint the braille grid glyph centred in the handle rect
                        let glyph_color = if handle.hovered() || handle.dragged() {
                            ui.visuals().widgets.active.fg_stroke.color
                        } else {
                            ui.visuals().weak_text_color()
                        };
                        ui.painter().text(
                            handle_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "⠿",
                            egui::FontId::proportional(14.0),
                            glyph_color,
                        );

                        // Row number
                        ui.add_sized(
                            [NUM_WIDTH, layout::FILE_ROW_HEIGHT],
                            egui::Label::new(
                                RichText::new(format!("{}.", i + 1))
                                    .weak()
                                    .color(theme::secondary_text_color(ui.ctx())),
                            ),
                        );

                        // Filename (conflict highlighted)
                        let name_text = if has_conflict {
                            RichText::new(item).color(Color32::from_rgb(220, 80, 80))
                        } else {
                            RichText::new(item).color(theme::text_color(ui.ctx()))
                        };
                        ui.add(layout::filename_label(name_text));

                        handle
                    });

                    let handle_resp = row.inner;
                    let row_rect = row.response.rect;
                    (handle_resp, row_rect)
                });

                let (handle_resp, row_rect) = result.inner;
                let row_hovered = is_dragging
                    && pointer_pos
                        .is_some_and(|pointer| reorder::row_is_target(pointer, row_rect, visible));
                if row_hovered {
                    hover_target = Some(i);
                }

                // Paint highlights behind the row text via the painter
                if is_drag_src {
                    ui.painter().rect_filled(
                        row_rect,
                        2.0,
                        Color32::from_rgba_unmultiplied(150, 150, 150, 40),
                    );
                }
                if row_hovered && !is_drag_src {
                    // Draw a bold insertion line at the top of the target row
                    let visible_row = row_rect.intersect(visible);
                    ui.painter().line_segment(
                        [visible_row.left_top(), visible_row.right_top()],
                        Stroke::new(2.0, ui.visuals().selection.bg_fill),
                    );
                }

                if handle_resp.drag_started() {
                    drag_started_at = Some(i);
                }
                if handle_resp.drag_stopped() {
                    drag_released = true;
                }
            }

            // ── Auto-scroll: nudge the viewport when dragging near edges ─────
            if is_dragging && !drag_released {
                let delta =
                    pointer_pos.map_or(0.0, |pointer| reorder::scroll_delta(pointer, visible));
                if delta != 0.0 {
                    ui.scroll_with_delta_animation(
                        egui::vec2(0.0, -delta),
                        egui::style::ScrollAnimation::none(),
                    );
                    ui.ctx().request_repaint();
                }
            }
        });

    if let Some(idx) = drag_started_at {
        state.dragging_idx = Some(idx);
    }

    drag_released && reorder::finish_drop(&mut state.sources, &mut state.dragging_idx, hover_target)
}

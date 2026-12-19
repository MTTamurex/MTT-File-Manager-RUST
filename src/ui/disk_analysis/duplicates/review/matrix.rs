use super::layout::{property, row, Row};
use super::*;
use crate::app::disk_analysis_duplicates::{CopyStatus, DuplicateMember, PreviewStatus};
use crate::infrastructure::windows::formatting::format_date;

#[derive(PartialEq)]
pub(super) enum Action {
    Open(String),
    CopyPath(String),
    Delete(u32),
}

pub(super) fn render(
    ui: &mut egui::Ui,
    review: &mut DuplicateReview,
    deletion_open: bool,
    report: &Arc<DuplicateReport>,
    model: &DiskAnalysisModel,
    opening: bool,
) -> Option<Action> {
    let group = report.groups.get(review.active_group?)?;
    let colors = style::colors(ui.ctx());
    let mut action = None;
    Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.card_border))
        .corner_radius(style::CONTROL_RADIUS)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            row(
                ui,
                &t!("disk_analysis.dup_review_copy"),
                Row::Selectors,
                |ui, slot| {
                    selector(ui, review, slot, group, model, opening && slot == 0);
                },
            );
            // Selecting the opposite member swaps slots. Resolve both columns
            // after the selectors so values and actions use the same pair.
            let Some(pair) = selected_pair(review, group) else {
                return;
            };
            let names = pair.map(|m| &model.nodes[m.idx as usize].name);
            let paths = pair.map(|m| model.path_of(m.idx));
            let linked = linked_paths(ui, report, group, pair);
            property(
                ui,
                &t!("disk_analysis.col_name"),
                names[0] != names[1],
                |ui, slot| {
                    ui.horizontal_top(|ui| {
                        let (tile, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::hover());
                        if ui.is_rect_visible(tile) {
                            ui.painter()
                                .rect_filled(tile, style::CONTROL_RADIUS, colors.icon_tile);
                            file_icon(
                                ui.painter(),
                                tile.center(),
                                17.0,
                                &model.nodes[pair[slot].idx as usize],
                            );
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(names[slot])
                                    .size(TABLE_FONT_SIZE + 1.0)
                                    .strong()
                                    .color(colors.text),
                            )
                            .wrap(),
                        );
                    });
                },
            );
            property(
                ui,
                &t!("disk_analysis.col_path"),
                paths[0] != paths[1],
                |ui, slot| {
                    ui.add(
                        egui::Label::new(RichText::new(&paths[slot]).color(colors.text))
                            .wrap()
                            .selectable(true),
                    );
                    if linked[slot] {
                        notice(
                            ui,
                            SettingsIcon::Warning,
                            colors.warning,
                            RichText::new(t!("disk_analysis.dup_review_hardlinks"))
                                .size(style::BODY_SIZE)
                                .color(colors.warning),
                        );
                    }
                },
            );
            metadata(ui, review, pair);
            previews(ui, review);

            let current = pair.map(|member| review.current(member.idx));
            let can_delete = current == [true, true]
                && pair[0].physical_identity() != pair[1].physical_identity()
                && !deletion_open;
            // A press belongs to the displayed pair, including the survivor
            // of a possible deletion. Changing either copy cancels that press.
            ui.push_id(pair.map(|m| m.idx), |ui| {
                row(
                    ui,
                    &t!("disk_analysis.dup_review_actions"),
                    Row::Actions,
                    |ui, slot| {
                        if let Some(clicked) =
                            actions(ui, pair[slot].idx, &paths[slot], current[slot], can_delete)
                        {
                            action = Some(clicked);
                        }
                    },
                );
            });
        });
    action
}

fn selected_pair<'a>(
    review: &DuplicateReview,
    group: &'a DuplicateGroup,
) -> Option<[&'a DuplicateMember; 2]> {
    let member = |slot: usize| {
        let idx = review.entries[slot].as_ref()?.idx;
        // Reports keep members sorted by node index, including after removal.
        let pos = group.members.binary_search_by_key(&idx, |m| m.idx).ok()?;
        group.members.get(pos)
    };
    Some([member(0)?, member(1)?])
}

// Checking whether a third path links to either copy can require a full
// group traversal. Cache only the two warning flags for the current pair.
fn linked_paths(
    ui: &egui::Ui,
    report: &Arc<DuplicateReport>,
    group: &DuplicateGroup,
    pair: [&DuplicateMember; 2],
) -> [bool; 2] {
    if !group.has_hardlinks {
        return [false; 2];
    }
    if pair[0].physical_identity() == pair[1].physical_identity() {
        return [true; 2];
    }
    #[derive(Clone)]
    struct Links {
        report: std::sync::Weak<DuplicateReport>,
        indices: [u32; 2],
        flags: [bool; 2],
    }
    let id = ui.make_persistent_id("duplicate_link_warnings");
    let indices = pair.map(|m| m.idx);
    let report = Arc::downgrade(report);
    if let Some(cached) = ui.data(|data| data.get_temp::<Links>(id)) {
        if cached.report.ptr_eq(&report) && cached.indices == indices {
            return cached.flags;
        }
    }
    let flags = pair.map(|member| {
        group.members.iter().any(|other| {
            other.idx != member.idx && other.physical_identity() == member.physical_identity()
        })
    });
    ui.data_mut(|data| {
        data.insert_temp(
            id,
            Links {
                report,
                indices,
                flags,
            },
        )
    });
    flags
}

fn metadata(ui: &mut egui::Ui, review: &DuplicateReview, pair: [&DuplicateMember; 2]) {
    let info = review
        .entries
        .each_ref()
        .map(|e| e.as_ref().and_then(|e| e.info.as_ref()));
    let statuses = info.map(|i| i.map(|i| i.status));
    property(
        ui,
        &t!("disk_analysis.dup_review_status"),
        differ(statuses),
        |ui, slot| {
            status(ui, statuses[slot]);
        },
    );
    let sizes = info.map(|i| i.and_then(|i| i.size));
    let allocations = pair.map(|m| Some(m.allocated_size));
    let created = info.map(|i| i.and_then(|i| i.created));
    let modified = info.map(|i| i.and_then(|i| i.modified));
    for (label, values, is_date) in [
        (t!("disk_analysis.logical_size_short"), sizes, false),
        (t!("disk_analysis.allocated_size"), allocations, false),
        (t!("disk_analysis.dup_review_created"), created, true),
        (t!("disk_analysis.dup_review_modified"), modified, true),
    ] {
        let different = differ(values);
        let format = if is_date { format_date } else { format_size };
        let mut display = values.map(|value| value.map(format));
        let rounded_equal = different && display[0] == display[1];
        property(ui, &label, different, |ui, slot| {
            if let Some((value, mut text)) = values[slot].zip(display[slot].take()) {
                // A minute or a rounded number of GB can hide a real difference.
                if rounded_equal {
                    text = if is_date {
                        format!("{text}:{:02}", value % 60)
                    } else {
                        format!("{text} ({value} {})", t!("disk_analysis.unit_bytes"))
                    };
                }
                ui.label(RichText::new(text).strong());
            } else if info[slot].is_some() {
                ui.label(
                    RichText::new(t!("disk_analysis.dup_review_unknown_date"))
                        .color(style::colors(ui.ctx()).secondary),
                );
            } else {
                ui.weak("—");
            }
        });
    }
}

fn differ<T: PartialEq>(values: [Option<T>; 2]) -> bool {
    matches!(values, [Some(a), Some(b)] if a != b)
}

fn status(ui: &mut egui::Ui, status: Option<CopyStatus>) {
    let colors = style::colors(ui.ctx());
    let Some(status) = status else {
        ui.horizontal_top(|ui| {
            ui.add(egui::Spinner::new().size(style::ICON_SIZE));
            ui.add(egui::Label::new(t!("disk_analysis.dup_review_loading").to_string()).wrap());
        });
        return;
    };
    let message = match status {
        CopyStatus::Current => t!("disk_analysis.dup_review_current"),
        CopyStatus::Changed => t!("disk_analysis.dup_review_changed"),
        CopyStatus::Missing => t!("disk_analysis.dup_review_missing"),
        CopyStatus::Unavailable => t!("disk_analysis.dup_review_offline"),
        CopyStatus::Inaccessible => t!("disk_analysis.dup_review_inaccessible"),
    };
    let (icon, color) = if status == CopyStatus::Current {
        (SettingsIcon::CheckCircle, colors.success)
    } else {
        (SettingsIcon::Warning, colors.warning)
    };
    notice(
        ui,
        icon,
        color,
        RichText::new(message).size(style::BODY_SIZE).color(color),
    );
}

fn previews(ui: &mut egui::Ui, review: &mut DuplicateReview) {
    let visible = review.entries.iter().flatten().any(|e| {
        e.info.as_ref().is_some_and(|info| {
            matches!(
                info.preview_status,
                PreviewStatus::Ready | PreviewStatus::TooLarge
            ) || (info.status == CopyStatus::Current
                && info.preview_status == PreviewStatus::Unavailable)
        })
    });
    if !visible {
        return;
    }
    property(
        ui,
        &t!("disk_analysis.dup_review_preview"),
        false,
        |ui, slot| {
            let Some(entry) = &mut review.entries[slot] else {
                return;
            };
            let Some(info) = &mut entry.info else { return };
            if let Some(image) = info.image.take() {
                let image = egui::ColorImage::from_rgba_unmultiplied(image.size, &image.rgba);
                entry.texture = Some(ui.ctx().load_texture(
                    format!("duplicate-copy-{}", entry.idx),
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
            if let Some(texture) = &entry.texture {
                let size = texture.size_vec2();
                let factor = (ui.available_width().max(1.0) / size.x).min(1.0);
                ui.add(egui::Image::new(texture).fit_to_exact_size(size * factor));
            } else {
                match info.preview_status {
                    PreviewStatus::TooLarge => {
                        ui.label(t!("disk_analysis.dup_review_preview_large").to_string());
                    }
                    PreviewStatus::Unavailable if info.status == CopyStatus::Current => {
                        ui.label(t!("disk_analysis.dup_review_preview_unavailable").to_string());
                    }
                    _ => {}
                }
            }
        },
    );
}

fn actions(
    ui: &mut egui::Ui,
    idx: u32,
    path: &str,
    current: bool,
    can_delete: bool,
) -> Option<Action> {
    let mut action = None;
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 7.0;
    let open_width = ui
        .horizontal_wrapped(|ui| {
            let open = ActionButton::new(&t!("disk_analysis.open_in_main_app"))
                .icon(SettingsIcon::ExternalLink)
                .enabled(current)
                .compact()
                .max_width(width)
                .show(ui);
            if activated(&open) {
                action = Some(Action::Open(path.to_owned()));
            }
            let copy = ActionButton::new(&t!("disk_analysis.copy_path"))
                .icon(SettingsIcon::Copy)
                .compact()
                .max_width(width)
                .show(ui);
            if activated(&copy) {
                action = Some(Action::CopyPath(path.to_owned()));
            }
            open.rect.width()
        })
        .inner;
    let delete = ActionButton::new(&t!("disk_analysis.dup_delete_file"))
        .icon(SettingsIcon::Delete)
        .destructive()
        .enabled(can_delete)
        .compact()
        .show_at_width(ui, open_width);
    if activated(&delete) {
        action = Some(Action::Delete(idx));
    }
    action
}

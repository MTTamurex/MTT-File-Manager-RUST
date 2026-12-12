use super::{settings_ui, SettingsIcon};
use crate::app::batch_rename::{PreviewRow, PreviewStatus};
use crate::domain::organizer_conflict::OrganizerConflictNameError;
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Color32, Rect, RichText, Sense};
use rust_i18n::t;

#[derive(Default)]
pub(super) struct Summary {
    ready: Count,
    conflicts: Count,
    invalid: Count,
    unchanged: Count,
    timed_out: Count,
    not_started: Count,
    source_unavailable: Count,
}

#[derive(Default)]
struct Count {
    total: usize,
    first_row: usize,
}

impl Summary {
    pub(super) fn ready(&self) -> usize {
        self.ready.total
    }

    pub(super) fn from_rows(rows: &[PreviewRow]) -> Self {
        let mut counts = Self::default();
        for (index, row) in rows.iter().enumerate() {
            let count = match row.status {
                PreviewStatus::Ready => &mut counts.ready,
                PreviewStatus::Duplicate | PreviewStatus::Unavailable => &mut counts.conflicts,
                PreviewStatus::Invalid(_) | PreviewStatus::PathTooLong => &mut counts.invalid,
                PreviewStatus::NoChanges => &mut counts.unchanged,
                PreviewStatus::TimedOut => &mut counts.timed_out,
                PreviewStatus::CheckNotStarted => &mut counts.not_started,
                PreviewStatus::SourceUnavailable => &mut counts.source_unavailable,
                PreviewStatus::Checking => continue,
            };
            if count.total == 0 {
                count.first_row = index;
            }
            count.total += 1;
        }
        counts
    }

    pub(super) fn render(&self, ui: &mut egui::Ui, waiting: bool) -> Option<usize> {
        let colors = theme::settings_colors(ui.ctx());
        ui.horizontal(|ui| {
            if waiting {
                entry(
                    ui,
                    SettingsIcon::Activity,
                    colors.secondary,
                    &t!("batch_rename.checking_destinations"),
                    None,
                );
                return None;
            }
            let entries = [
                (
                    &self.ready,
                    SettingsIcon::CheckCircle,
                    colors.success,
                    t!("batch_rename.ready"),
                    t!("batch_rename.ready_count", count = self.ready.total),
                ),
                (
                    &self.conflicts,
                    SettingsIcon::Warning,
                    colors.warning,
                    t!("batch_rename.conflict"),
                    t!(
                        "batch_rename.conflict_warning",
                        count = self.conflicts.total
                    ),
                ),
                (
                    &self.source_unavailable,
                    SettingsIcon::Warning,
                    colors.warning,
                    t!("batch_rename.source_unavailable"),
                    t!(
                        "batch_rename.source_unavailable_count",
                        count = self.source_unavailable.total
                    ),
                ),
                (
                    &self.invalid,
                    SettingsIcon::Close,
                    colors.error,
                    t!("batch_rename.invalid"),
                    t!("batch_rename.invalid_count", count = self.invalid.total),
                ),
                (
                    &self.unchanged,
                    SettingsIcon::Pause,
                    colors.secondary,
                    t!("batch_rename.unchanged"),
                    t!("batch_rename.unchanged_count", count = self.unchanged.total),
                ),
                (
                    &self.timed_out,
                    SettingsIcon::Info,
                    colors.warning,
                    t!("batch_rename.unchecked"),
                    t!("batch_rename.destination_check_timeout"),
                ),
                (
                    &self.not_started,
                    SettingsIcon::Warning,
                    colors.warning,
                    t!("batch_rename.check_not_started"),
                    t!(
                        "batch_rename.check_not_started_count",
                        count = self.not_started.total
                    ),
                ),
            ];
            let shown = entries.iter().filter(|(count, ..)| count.total > 0).count();
            // A lone state applies to every file; the button already counts them.
            let entries: Vec<_> = entries
                .into_iter()
                .filter(|(count, ..)| count.total > 0)
                .map(|(count, icon, color, title, detail)| {
                    let title = if shown == 1 {
                        title.to_string()
                    } else {
                        format!("{title} · {}", count.total)
                    };
                    (count, icon, color, title, detail)
                })
                .collect();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let overhead = 18.0 + 2.0 * ui.spacing().item_spacing.x;
            let (full_width, compact_width) = ui.fonts_mut(|fonts| {
                let mut widths = (0.0, 0.0);
                for (count, _, _, title, _) in &entries {
                    widths.0 += overhead
                        + fonts
                            .layout_no_wrap(title.clone(), font.clone(), colors.text)
                            .size()
                            .x;
                    widths.1 += overhead
                        + fonts
                            .layout_no_wrap(count.total.to_string(), font.clone(), colors.text)
                            .size()
                            .x;
                }
                widths
            });
            layout_summary(ui, full_width, compact_width, |ui, show_labels| {
                let mut jump = None;
                for (count, icon, color, title, detail) in entries {
                    let text = if show_labels {
                        title.clone()
                    } else {
                        count.total.to_string()
                    };
                    let tooltip = format!("{title}\n{detail}\n{}", t!("batch_rename.show_first"));
                    if entry(ui, icon, color, &text, Some(&tooltip)) {
                        jump = Some(count.first_row);
                    }
                }
                jump
            })
        })
        .inner
    }
}

fn layout_summary(
    ui: &mut egui::Ui,
    full_width: f32,
    compact_width: f32,
    render: impl FnOnce(&mut egui::Ui, bool) -> Option<usize>,
) -> Option<usize> {
    let available = ui.available_width();
    if compact_width <= available {
        return render(ui, full_width <= available);
    }
    // Keep every state reachable, even when the footer cannot fit just the
    // icons and counts. The popup opens above the fixed action row as needed.
    egui::ComboBox::from_id_salt("batch_validation_summary")
        .selected_text(t!("batch_rename.status"))
        .truncate()
        .width((available - ui.spacing().button_padding.x * 2.0).clamp(0.0, 100.0))
        .show_ui(ui, |ui| {
            let jump = render(ui, true);
            if jump.is_some() {
                ui.close();
            }
            jump
        })
        .inner
        .flatten()
}

fn entry(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    color: Color32,
    text: &str,
    detail: Option<&str>,
) -> bool {
    let response = ui
        .horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), Sense::hover());
            settings_ui::paint_icon(ui.painter(), icon, rect.center(), 16.0, color);
            ui.add(
                egui::Label::new(RichText::new(text).color(theme::text_color(ui.ctx())))
                    .selectable(false)
                    .show_tooltip_when_elided(detail.is_none())
                    .truncate(),
            );
        })
        .response;
    if let Some(detail) = detail {
        let action = ui
            .interact(
                response.rect,
                response.id.with("show_first"),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(detail);
        action.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), detail)
        });
        if action.has_focus() {
            ui.painter().rect_stroke(
                action.rect,
                3.0,
                egui::Stroke::new(1.0, theme::accent_color(ui.ctx())),
                egui::StrokeKind::Inside,
            );
        }
        return action.clicked();
    }
    false
}

pub(super) fn indicator(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    status: PreviewStatus,
    colors: &SettingsColors,
) {
    let (icon, color, description) = match status {
        PreviewStatus::Ready => (
            SettingsIcon::CheckCircle,
            colors.success,
            t!("batch_rename.ready"),
        ),
        PreviewStatus::Duplicate => (
            SettingsIcon::Warning,
            colors.warning,
            t!("batch_rename.duplicate"),
        ),
        PreviewStatus::Unavailable => (
            SettingsIcon::Warning,
            colors.warning,
            t!("batch_rename.occupied"),
        ),
        PreviewStatus::SourceUnavailable => (
            SettingsIcon::Warning,
            colors.warning,
            t!("batch_rename.source_unavailable"),
        ),
        PreviewStatus::Invalid(reason) => {
            (SettingsIcon::Close, colors.error, invalid_reason(reason))
        }
        PreviewStatus::PathTooLong => (
            SettingsIcon::Close,
            colors.error,
            t!("batch_rename.invalid_path_length"),
        ),
        PreviewStatus::NoChanges => (
            SettingsIcon::Pause,
            colors.secondary,
            t!("batch_rename.unchanged"),
        ),
        PreviewStatus::Checking => (
            SettingsIcon::Activity,
            colors.secondary,
            t!("batch_rename.checking_destinations"),
        ),
        PreviewStatus::TimedOut => (
            SettingsIcon::Info,
            colors.warning,
            t!("batch_rename.unchecked"),
        ),
        PreviewStatus::CheckNotStarted => (
            SettingsIcon::Warning,
            colors.warning,
            t!("batch_rename.check_not_started"),
        ),
    };
    let response = ui
        .interact(rect, id, Sense::hover())
        .on_hover_text(description.as_ref());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            ui.is_enabled(),
            description.as_ref(),
        )
    });
    settings_ui::paint_icon(
        ui.painter(),
        icon,
        egui::pos2(rect.left() + 8.0, rect.center().y),
        16.0,
        color,
    );
}

fn invalid_reason(reason: OrganizerConflictNameError) -> std::borrow::Cow<'static, str> {
    match reason {
        OrganizerConflictNameError::Empty => t!("batch_rename.invalid_empty"),
        OrganizerConflictNameError::InvalidCharacter | OrganizerConflictNameError::DotName => {
            t!("batch_rename.invalid_character")
        }
        OrganizerConflictNameError::TrailingSpaceOrDot => t!("batch_rename.invalid_ending"),
        OrganizerConflictNameError::ReservedName => t!("batch_rename.invalid_reserved"),
        OrganizerConflictNameError::TooLong => t!("batch_rename.invalid_length"),
    }
}

//! The report is immutable. Only expanded groups contribute variable height;
//! a scroll can jump past closed headers and whole tables without laying them out.
use super::*;
use crate::app::disk_analysis_duplicates::DuplicateGroup;
use crate::ui::disclosure;
use egui::{pos2, vec2, FontId, Rect, Sense, Stroke, StrokeKind};
use std::sync::Weak;

const GAP: f32 = 6.0;

fn group_key(group: &DuplicateGroup) -> (u64, u32) {
    (
        group.logical_size,
        group.members.first().map_or(0, |m| m.idx),
    )
}

fn body_height(group: &DuplicateGroup) -> f32 {
    HEADER_ROW_H + group.members.len() as f32 * ROW_HEIGHT
}

#[derive(Clone)]
struct OpenGroup {
    index: usize,
    key: (u64, u32),
    /// Combined table height through this group, independent of header width.
    height: f32,
}

#[derive(Clone, Default)]
struct Expansion {
    model: Weak<DiskAnalysisModel>,
    report: Weak<DuplicateReport>,
    open: Vec<OpenGroup>,
}

impl Expansion {
    fn bind(&mut self, model: &Arc<DiskAnalysisModel>, report: &Arc<DuplicateReport>) {
        let current = Arc::downgrade(report);
        if self.report.ptr_eq(&current) {
            return;
        }
        self.report = current;
        // Node indices only identify files within the same analysis snapshot.
        let snapshot = Arc::downgrade(model);
        if !self.model.ptr_eq(&snapshot) {
            self.model = snapshot;
            self.open.clear();
            return;
        }
        if !self.open.is_empty() {
            // A new report can remove or reorder groups. Retain the original
            // logical-size/first-member identity rather than an old row number.
            let mut keys: std::collections::HashSet<_> =
                self.open.drain(..).map(|g| g.key).collect();
            for (index, group) in report.groups.iter().enumerate() {
                if keys.remove(&group_key(group)) {
                    self.toggle(index, group);
                    if keys.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    fn height_before(&self, pos: usize) -> f32 {
        self.open[..pos].last().map_or(0.0, |g| g.height)
    }

    fn toggle(&mut self, index: usize, group: &DuplicateGroup) {
        let pos = self.open.partition_point(|g| g.index < index);
        let extra = body_height(group);
        if self.open.get(pos).is_some_and(|g| g.index == index) {
            self.open.remove(pos);
            for g in &mut self.open[pos..] {
                g.height -= extra;
            }
        } else {
            let height = self.height_before(pos) + extra;
            self.open.insert(
                pos,
                OpenGroup {
                    index,
                    key: group_key(group),
                    height,
                },
            );
            for g in &mut self.open[pos + 1..] {
                g.height += extra;
            }
        }
    }

    fn first_visible(&self, offset: f32, stride: f32) -> (usize, usize) {
        let pos = self
            .open
            .partition_point(|g| (g.index + 1) as f32 * stride + g.height <= offset);
        let index = ((offset - self.height_before(pos)) / stride) as usize;
        (
            self.open.get(pos).map_or(index, |g| index.min(g.index)),
            pos,
        )
    }
}

pub(super) fn render(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
    report: &Arc<DuplicateReport>,
) -> Option<usize> {
    let id = ui.make_persistent_id("duplicate_expanded_groups");
    let mut expanded = ui
        .data_mut(|d| d.remove_temp::<Expansion>(id))
        .unwrap_or_default();
    expanded.bind(model, report);
    let label = t!("disk_analysis.dup_compare");
    let intro = t!("disk_analysis.dup_review_intro");
    let compare_width = compare_button(&label).width(ui);
    let narrow = ui.available_width() - compare_width < 510.0;
    let header_h = style::COMPACT_HEIGHT + if narrow { 22.0 } else { 12.0 };
    let stride = header_h + GAP;
    let height =
        report.groups.len() as f32 * stride + expanded.height_before(expanded.open.len()) - GAP;
    let (_, list) = ui.allocate_space(vec2(ui.available_width(), height));
    // Register adjacent targets for Tab and Shift+Tab, even when the visible
    // panel ends before the first group. Only paint visible headers.
    let mut targets = ui.clip_rect();
    if ui.input(|i| i.key_pressed(egui::Key::Tab)) || ui.memory(|m| m.focused().is_some()) {
        targets.min.y -= stride + HEADER_ROW_H;
        targets.max.y = (targets.bottom() + stride).max(list.top());
    }
    let (first, mut pos) = expanded.first_visible(targets.top() - list.top(), stride);
    let mut y = list.top() + first as f32 * stride + expanded.height_before(pos);
    let mut toggle = None;
    let mut compare = None;
    let colors = style::colors(ui.ctx());
    for index in first..report.groups.len() {
        if y > targets.bottom() {
            break;
        }
        let group = &report.groups[index];
        let open = expanded.open.get(pos).is_some_and(|g| g.index == index);
        let header = Rect::from_min_size(pos2(list.left(), y), vec2(list.width(), header_h));
        let mut bounds = header;
        if open {
            bounds.max.y += body_height(group);
            pos += 1;
        }
        if targets.intersects(header) {
            let id = ui.make_persistent_id(("dup_group", group_key(group)));
            let mut button_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id(id.with("compare"))
                    .max_rect(header.shrink2(vec2(10.0, 0.0)))
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            let mut hit = header;
            hit.max.x -= compare_width + 16.0;
            let response = ui
                .interact(hit, id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if ui.is_rect_visible(header) {
                let fill = if response.hovered() {
                    colors.control_hover
                } else if open {
                    colors.control
                } else {
                    colors.card
                };
                let mut corners = egui::CornerRadius::same(style::CONTROL_RADIUS as u8);
                if open {
                    corners.sw = 0;
                    corners.se = 0;
                }
                ui.painter().rect_filled(header, corners, fill);
                header_text(ui, &response, group, open, narrow);
            }
            if activated(&response) {
                toggle = Some(index);
            }
            let button = compare_button(&label).tooltip(&intro).show(&mut button_ui);
            if activated(&button) {
                compare = Some(index);
            }
        }
        if open {
            let table = Rect::from_min_max(header.left_bottom(), bounds.max);
            members::render(state, ui, model, group, table, targets);
        }
        if ui.is_rect_visible(bounds) {
            ui.painter().rect_stroke(
                bounds,
                style::CONTROL_RADIUS,
                Stroke::new(1.0, colors.card_border),
                StrokeKind::Inside,
            );
        }
        y = bounds.bottom() + GAP;
    }
    if let Some(index) = toggle {
        expanded.toggle(index, &report.groups[index]);
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, expanded));
    compare
}

fn compare_button(label: &str) -> ActionButton<'_> {
    ActionButton::new(label)
        .icon(SettingsIcon::DualPanel)
        .compact()
}

fn header_text(
    ui: &egui::Ui,
    response: &egui::Response,
    group: &DuplicateGroup,
    open: bool,
    narrow: bool,
) {
    let colors = style::colors(ui.ctx());
    let rect = response.rect;
    let painter = ui.painter();
    let origin = rect.left_center();
    disclosure::paint(
        painter,
        origin + vec2(17.0, 0.0),
        open,
        disclosure::GROUP_SIZE,
        colors.secondary,
    );
    settings_ui::paint_icon(
        painter,
        SettingsIcon::Copy,
        origin + vec2(42.0, 0.0),
        18.0,
        colors.secondary,
    );
    let mut left = rect.left() + 60.0;
    if group.has_hardlinks {
        settings_ui::paint_icon(
            painter,
            SettingsIcon::Warning,
            pos2(left + 8.0, origin.y),
            style::ICON_SIZE,
            colors.warning,
        );
        left += 23.0;
        response
            .clone()
            .on_hover_text(t!("disk_analysis.dup_review_hardlinks").to_string());
    }
    let copies = t!("disk_analysis.dup_copies", count = group.members.len());
    let each = t!(
        "disk_analysis.dup_each",
        size = format_size(group.logical_size)
    );
    let estimate = t!(
        "disk_analysis.dup_recoverable",
        size = format_size(group.recoverable)
    );
    let width = (rect.right() - left - 6.0).max(1.0);
    let recoverable = style::elided(
        painter,
        &estimate,
        FontId::proportional(TABLE_FONT_SIZE),
        colors.text,
        if narrow { width } else { width * 0.52 },
    );
    let available = if narrow {
        width
    } else {
        width - recoverable.size().x - 14.0
    };
    let count = style::elided(
        painter,
        &copies,
        FontId::proportional(TABLE_FONT_SIZE + 1.0),
        colors.text,
        available * 0.48,
    );
    let size = style::elided(
        painter,
        &each,
        FontId::proportional(style::BODY_SIZE),
        colors.secondary,
        available - count.size().x - 10.0,
    );
    let caption = || format!("{copies} · {each} · {estimate}");
    if count.elided || size.elided || recoverable.elided {
        response.clone().on_hover_text(caption());
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, caption())
    });
    let y = origin.y - if narrow { 10.0 } else { 0.0 };
    let amount = if narrow {
        pos2(left, origin.y + 10.0)
    } else {
        pos2(left + width - recoverable.size().x, y)
    };
    painter.galley(
        pos2(left + count.size().x + 10.0, y - size.size().y * 0.5),
        size,
        colors.secondary,
    );
    painter.galley(pos2(left, y - count.size().y * 0.5), count, colors.text);
    painter.galley(
        amount - vec2(0.0, recoverable.size().y * 0.5),
        recoverable,
        colors.text,
    );
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect.shrink(2.0), style::CONTROL_RADIUS);
    }
}

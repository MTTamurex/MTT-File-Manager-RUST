//! One Properties viewport, laid out like the Windows property sheet: tabs over
//! a page, OK / Cancel / Apply below, all in the app theme.
use super::{details, dialogs, general, hashes, security, signatures, title_bar, widgets};
use crate::app::properties::actions;
use crate::app::properties::loader::{self, Shared, Waker};
use crate::app::properties::model::{Dialog, Request, Tab, WindowModel};
use crate::app::properties::MIN_SIZE;
use crate::infrastructure::windows::file_properties::drive;
use crate::infrastructure::windows::file_properties::hashes::Algorithm;
use crate::infrastructure::windows::file_properties::security::sheet::SheetButton;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

#[cfg(test)]
mod tests;

/// Done after the model lock is released: these lock it again.
pub enum Intent {
    LoadTab(Tab),
    Apply { recursive: bool },
    StartHash(Algorithm),
    CancelHash,
    DiskCleanup,
    EditSecurity(SheetButton),
}

pub fn show(ui: &mut egui::Ui, shared: &Shared, waker: &Waker) {
    let ctx = ui.ctx().clone();
    if ctx.input(|input| input.viewport().close_requested()) {
        // The main window drops the viewport on its next frame. Until then
        // this frame is still drawn in full and the window is hidden at once:
        // an undrawn frame would show as an empty white window.
        shared.lock().closed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        waker.wake_main();
    }
    let mut intents = Vec::new();
    {
        let mut model = shared.lock();
        if model.close_when_applied && !model.applying {
            // A failed Apply keeps the window open so its error can be read.
            model.close_when_applied = false;
            if model.error.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        let typing = ctx.memory(|memory| memory.focused().is_some());
        if !typing
            && model.dialog.is_none()
            && ctx.input(|input| input.key_pressed(egui::Key::Escape))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Some(rect) = ctx.input(|input| input.viewport().inner_rect) {
            let size = rect.size();
            if size.x >= MIN_SIZE[0] && size.y >= MIN_SIZE[1] {
                model.size = Some([size.x, size.y]);
            }
        }
        let title = t!("properties.window_title", name = model.title_name()).to_string();
        if model.title_sent != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            model.title_sent = title;
        }
        title_bar::apply(&ctx, &mut model);
        layout(ui, &mut model, waker.id, &mut intents);
        dialogs::show(&ctx, &mut model, &mut intents);
        if !model.requests.is_empty() {
            waker.wake_main();
        }
    }
    for intent in intents {
        run(intent, shared, waker);
    }
}

fn run(intent: Intent, shared: &Shared, waker: &Waker) {
    match intent {
        Intent::LoadTab(tab) => loader::load_tab(shared, waker, tab),
        Intent::Apply { recursive } => actions::apply(shared, waker, recursive),
        Intent::StartHash(algorithm) => actions::start_hash(shared, waker, algorithm),
        Intent::CancelHash => actions::cancel_hash(shared),
        Intent::EditSecurity(page) => {
            crate::app::properties::security_editor::open(shared, waker, page)
        }
        Intent::DiskCleanup => {
            let facts = shared.lock().drive.ready().cloned();
            if let Some(Err(error)) = facts.map(|facts| drive::launch_disk_cleanup(&facts)) {
                shared.lock().error = Some(error.to_string());
            }
        }
    }
}

fn layout(
    ui: &mut egui::Ui,
    model: &mut WindowModel,
    id: egui::ViewportId,
    intents: &mut Vec<Intent>,
) {
    let ctx = ui.ctx().clone();
    // Scroll bars take their own strip: floating ones cover the page's edge
    // (the account list's border, the Edit button).
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    let background = theme::palette::background(&ctx, ctx.global_style().visuals.panel_fill);
    theme::effects::paint_backdrop(ui);
    ui.painter()
        .rect_filled(ui.max_rect(), 0.0, theme::effects::base(&ctx, background));
    let plain = egui::Frame::new().fill(theme::effects::bar(&ctx, background));
    egui::Panel::bottom(egui::Id::new(("properties_buttons", id)))
        .frame(plain.inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 10,
            bottom: 12,
        }))
        .show_separator_line(false)
        .show(ui, |ui| buttons(ui, model, intents));
    egui::CentralPanel::default()
        .frame(plain.inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 10,
            bottom: 0,
        }))
        .show(ui, |ui| {
            // The page starts right under the tabs: no gap between them.
            let spacing = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 0.0;
            let (page_frame, stroke) = page_style(&ctx);
            let selected_tab = tab_strip(ui, model, intents, page_frame.fill);
            let page_rect = page_frame
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = spacing;
                    // The page fills the window and never grows past it: long
                    // values wrap instead of pushing its right edge out of view.
                    ui.set_min_size(ui.available_size());
                    ui.set_max_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width());
                            page(ui, model, intents);
                        });
                })
                .response
                .rect;
            // A translucent fill cannot hide a border or another layer of
            // itself. Trace the outside of the sheet and the tab just once.
            let page = page_rect.shrink(stroke.width * 0.5);
            let mut outline = vec![
                page.left_top(),
                page.left_bottom(),
                page.right_bottom(),
                page.right_top(),
            ];
            if let Some(tab) = selected_tab {
                let tab = tab.shrink(stroke.width * 0.5);
                outline.push(egui::pos2(tab.right(), page.top()));
                outline.push(tab.right_top());
                outline.push(tab.left_top());
                if tab.left() > page.left() {
                    outline.push(egui::pos2(tab.left(), page.top()));
                }
            }
            ui.painter().add(egui::Shape::closed_line(outline, stroke));
        });
}

fn page_style(ctx: &egui::Context) -> (egui::Frame, egui::Stroke) {
    let fill = theme::palette::surface(ctx, ctx.global_style().visuals.extreme_bg_color);
    let border = theme::palette::border(
        ctx,
        ctx.global_style()
            .visuals
            .widgets
            .noninteractive
            .bg_stroke
            .color,
    );
    // Include the one-point outline in the original content insets.
    let frame = egui::Frame::new()
        .fill(theme::effects::content(ctx, fill))
        .inner_margin(egui::Margin::symmetric(17, 15));
    (frame, egui::Stroke::new(1.0, border))
}

fn tab_label(tab: Tab) -> String {
    match tab {
        Tab::General => t!("properties.tab_general"),
        Tab::Signatures => t!("properties.tab_signatures"),
        Tab::Security => t!("properties.tab_security"),
        Tab::Details => t!("properties.tab_details"),
        Tab::Hashes => t!("properties.tab_hashes"),
    }
    .to_string()
}

/// Tabs joined to the page below: the selected one shares the page's fill.
/// Returns the selected tab's rectangle, which joins the page below.
fn tab_strip(
    ui: &mut egui::Ui,
    model: &mut WindowModel,
    intents: &mut Vec<Intent>,
    fill: egui::Color32,
) -> Option<egui::Rect> {
    let tabs = model.tabs();
    if !tabs.contains(&model.tab) {
        model.tab = Tab::General;
    }
    let ctx = ui.ctx().clone();
    let mut selected_rect = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        // A later tab can receive the click. Reserve the fill below the
        // labels and paint it once the selection for this frame is known.
        let background = ui.painter().add(egui::Shape::Noop);
        for tab in tabs {
            let galley = ui.painter().layout_no_wrap(
                tab_label(tab),
                egui::TextStyle::Button.resolve(ui.style()),
                theme::text_color(&ctx),
            );
            let size = galley.size() + egui::vec2(20.0, 10.0);
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            let painter = ui.painter();
            if response.clicked() {
                model.tab = tab;
            }
            if model.tab == tab {
                selected_rect = Some(rect);
            } else if response.hovered() {
                painter.rect_filled(
                    rect.shrink(1.0),
                    4.0,
                    theme::palette::hover(&ctx, ctx.global_style().visuals.widgets.hovered.bg_fill),
                );
            }
            painter.galley(
                rect.center() - galley.size() / 2.0,
                galley,
                theme::text_color(&ctx),
            );
        }
        if let Some(rect) = selected_rect {
            let corners = egui::CornerRadius {
                nw: 4,
                ne: 4,
                sw: 0,
                se: 0,
            };
            ui.painter()
                .set(background, egui::Shape::rect_filled(rect, corners, fill));
        }
    });
    if matches!(model.tab, Tab::Details | Tab::Security) {
        intents.push(Intent::LoadTab(model.tab));
    }
    selected_rect
}

fn page(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    match model.tab {
        Tab::General => general::show(ui, model, intents),
        Tab::Signatures => signatures::show(ui, model),
        Tab::Security => security::show(ui, model, intents),
        Tab::Details => details::show(ui, model),
        Tab::Hashes => hashes::show(ui, model, intents),
    }
}

fn buttons(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    if let Some(error) = &model.error {
        widgets::error(ui, error);
        ui.add_space(6.0);
    }
    ui.horizontal(|ui| {
        if ui
            .link(t!("properties.windows_properties"))
            .on_hover_text(t!("properties.windows_properties_hint"))
            .clicked()
        {
            model
                .requests
                .push(Request::WindowsSheet(model.target.paths()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let can_apply = model.is_dirty() && !model.applying;
            if widgets::button(ui, &t!("properties.apply"), can_apply) {
                commit(model, intents, false);
            }
            if widgets::button(ui, &t!("properties.cancel"), true) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if widgets::button(ui, &t!("properties.ok"), !model.applying) {
                if can_apply {
                    commit(model, intents, true);
                } else {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            if model.applying {
                ui.spinner();
            }
        });
    });
}

/// Folders first ask whether their contents change too, as Windows does.
pub fn commit(model: &mut WindowModel, intents: &mut Vec<Intent>, close: bool) {
    if model.changes_folder_attributes() {
        model.dialog = Some(Dialog::ConfirmScope {
            recursive: false,
            close,
        });
        return;
    }
    intents.push(Intent::Apply { recursive: false });
    model.close_when_applied = close;
}

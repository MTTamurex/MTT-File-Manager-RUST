use super::{autohide, docks::Docks};
use crate::app::sidebar_autohide::{EdgeProbe, EdgeReveal, HIDE_DELAY};
use crate::app::tab_preferences::TabLayout;
use crate::app::ImageViewerApp;
use crate::ui::app::layers::tab_bar_layer;
use crate::ui::{tab_bar, theme};
use eframe::egui;
use std::time::{Duration, Instant};

const OPEN_DELAY: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Default)]
struct Hover {
    entered: Option<Instant>,
    reveal: EdgeReveal,
}

impl Hover {
    fn update(&mut self, enabled: bool, mut probe: EdgeProbe, now: Instant) -> Option<Duration> {
        let mut repaint = None;
        if !enabled || !probe.at_edge || self.reveal.is_open() {
            self.entered = None;
        } else {
            let elapsed = now.duration_since(*self.entered.get_or_insert(now));
            probe.at_edge = elapsed >= OPEN_DELAY;
            if !probe.at_edge {
                repaint = Some(OPEN_DELAY - elapsed);
            }
        }
        self.reveal.update(enabled, probe, now);
        if self.reveal.is_closing() {
            Some(HIDE_DELAY)
        } else {
            repaint
        }
    }
}

pub(super) fn overlay(
    ui: &egui::Ui,
    docks: Docks,
    prefs: TabLayout,
    covered: bool,
    dialog_open: bool,
) -> Option<egui::Rect> {
    let ctx = ui.ctx();
    let id = egui::Id::new("vertical_tabs_hover");
    let enabled = prefs.vertical && prefs.compact && prefs.expand_on_hover && !covered;
    let mut hover = ctx
        .data(|data| data.get_temp::<Hover>(id))
        .unwrap_or_default();
    if !enabled && !hover.reveal.is_open() && hover.entered.is_none() {
        return None;
    }
    let region = ui.available_rect_before_wrap();
    let x = region.left() + if docks.tabs_first { 0.0 } else { docks.sidebar };
    let expanded = region
        .with_min_x(x)
        .with_max_x((x + f32::from(prefs.expanded_width)).min(region.right()));
    let compact = expanded.with_max_x(x + docks.tabs);
    let pointer = ctx.pointer_hover_pos();
    let hold = egui::Popup::is_any_open(ctx)
        || ctx.dragged_id().is_some()
        || ctx.input(|i| i.pointer.any_down())
        || dialog_open;
    let probe = EdgeProbe {
        at_edge: ui.is_enabled()
            && !hold
            && ui.rect_contains_pointer(compact.shrink2(egui::vec2(5.0, 0.0))),
        over_panel: pointer.is_some_and(|p| expanded.contains(p)),
        hold,
    };
    let was_open = hover.reveal.is_open();
    if let Some(delay) = hover.update(enabled, probe, Instant::now()) {
        ctx.request_repaint_after(delay);
    }
    if was_open != hover.reveal.is_open() {
        ctx.request_repaint();
    }
    ctx.data_mut(|data| data.insert_temp(id, hover));
    hover.reveal.is_open().then_some(expanded)
}

pub(super) fn render(
    app: &mut ImageViewerApp,
    ui: &mut egui::Ui,
    width: f32,
    overlay: Option<egui::Rect>,
) {
    if width <= 0.0 {
        ui.skip_ahead_auto_ids(1);
        return;
    }
    let compact = app.tab_preferences.layout.compact;
    let action = show(
        ui,
        &mut tab_bar_layer::main_tabs(app),
        width,
        compact,
        overlay,
    );
    tab_bar_layer::dispatch(app, ui.ctx(), action);
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    tabs: &mut tab_bar::MainTabs<'_>,
    width: f32,
    compact: bool,
    overlay: Option<egui::Rect>,
) -> tab_bar::TabBarAction {
    let overlay_action = overlay.and_then(|rect| {
        let fill = theme::effects::overlay(
            ui.ctx(),
            theme::palette::surface(ui.ctx(), ui.visuals().panel_fill),
        );
        autohide::show_overlay(
            ui,
            "vertical_tabs_overlay",
            autohide::OverlaySide::Tabs,
            rect,
            egui::Frame::NONE.fill(fill),
            |ui| {
                // A new Area measures itself with disabled widgets. Keep the
                // focused row in the dock until the overlay can accept input.
                (!ui.is_sizing_pass()).then(|| tab_bar::render_vertical_tabs(ui, tabs, false, true))
            },
        )
    });
    egui::Panel::left("vertical_tabs")
        .exact_size(width)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(theme::effects::tab_strip(ui)))
        .show(ui, |ui| {
            overlay_action
                .unwrap_or_else(|| tab_bar::render_vertical_tabs(ui, tabs, compact, false))
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_delays_cancel_and_popups_hold_the_overlay() {
        let mut hover = Hover::default();
        let now = Instant::now();
        let over = EdgeProbe {
            at_edge: true,
            over_panel: true,
            hold: false,
        };
        let away = EdgeProbe::default();
        assert_eq!(hover.update(true, over, now), Some(OPEN_DELAY));
        hover.update(true, away, now + OPEN_DELAY / 2);
        assert_eq!(hover.update(true, over, now + OPEN_DELAY), Some(OPEN_DELAY));
        assert!(!hover.reveal.is_open());
        let opened = now + OPEN_DELAY * 2;
        hover.update(true, over, opened);
        assert!(hover.reveal.is_open());
        let on_overlay = EdgeProbe {
            at_edge: false,
            ..over
        };
        hover.update(true, on_overlay, opened + HIDE_DELAY);
        assert_eq!(
            hover.update(true, away, opened + HIDE_DELAY * 2),
            Some(HIDE_DELAY)
        );
        hover.update(
            true,
            EdgeProbe { hold: true, ..away },
            opened + HIDE_DELAY * 3,
        );
        hover.update(true, away, opened + HIDE_DELAY * 4);
        assert!(hover.reveal.is_open());
        hover.update(true, away, opened + HIDE_DELAY * 5);
        assert!(!hover.reveal.is_open());
    }

    #[test]
    fn sidebar_takes_precedence_and_expansion_never_changes_the_docked_region() {
        for left_of_sidebar in [true, false] {
            let ctx = egui::Context::default();
            let prefs = TabLayout {
                vertical: true,
                left_of_sidebar,
                compact: true,
                expand_on_hover: true,
                expanded_width: 210,
            };
            let docks = Docks {
                sidebar: 200.0,
                tabs: 46.0,
                preview: 300.0,
                tabs_first: left_of_sidebar,
            };
            let x = if left_of_sidebar { 0.0 } else { 200.0 };
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(egui::pos2(x + 20.0, 220.0))],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let before = ui.available_rect_before_wrap();
                let hover = Hover {
                    entered: Some(Instant::now() - OPEN_DELAY),
                    ..Default::default()
                };
                ctx.data_mut(|data| data.insert_temp(egui::Id::new("vertical_tabs_hover"), hover));
                let rect = overlay(ui, docks, prefs, false, false).unwrap();
                assert_eq!(rect.left(), x);
                assert_eq!(rect.width(), 210.0);
                assert_eq!(ui.available_rect_before_wrap(), before);
                assert!(overlay(ui, docks, prefs, true, false).is_none());
                assert!(overlay(ui, docks, prefs, false, false).is_none());
            });
        }
    }
}

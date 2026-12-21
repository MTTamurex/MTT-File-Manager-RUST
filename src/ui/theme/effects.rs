//! Resolve window composition separately from the colour palette. Child
//! viewports share one egui context, but each has its own native window.
use crate::domain::window_effects::{Effect, WindowEffects};
use crate::infrastructure::windows::window_effects as native;
use eframe::{egui, egui_wgpu::winit::RootAlpha};
use windows::Win32::Foundation::HWND;

#[cfg(test)]
mod native_tests;
mod paint;
mod popup;
#[cfg(test)]
mod tests;
pub(crate) use native::TitleBar;
pub(crate) use paint::{
    bar, base, content, navigation_bar, overlay, paint_glass, surface, tab_strip,
};
pub(super) use popup::PopupEffects;
pub(crate) use popup::{popup_frame, PopupBackground};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    Renderer,
    WindowsSettings,
    Material,
}

#[derive(Clone, Copy, Default)]
struct Applied {
    hwnd: isize,
    dark: bool,
    maximized_tabs: bool,
    requested: WindowEffects,
    issue: Option<Unavailable>,
    recheck: bool,
}

impl Applied {
    fn effective(self) -> WindowEffects {
        if self.issue.is_none() {
            self.requested
        } else {
            WindowEffects::default()
        }
    }

    fn composition(self) -> native::Composition {
        let kind = self.effective().kind;
        native::Composition {
            kind,
            dark: self.dark,
            hide_caption: self.maximized_tabs && kind != Effect::Off,
        }
    }
}

fn state(ctx: &egui::Context, id: egui::ViewportId) -> Applied {
    ctx.data(|data| data.get_temp(id.0)).unwrap_or_default()
}

pub(crate) fn current(ctx: &egui::Context) -> WindowEffects {
    state(ctx, ctx.viewport_id()).effective()
}

pub(crate) fn root(ctx: &egui::Context) -> WindowEffects {
    state(ctx, egui::ViewportId::ROOT).effective()
}

pub(crate) fn issue(ctx: &egui::Context, kind: Effect) -> Option<Unavailable> {
    let applied = state(ctx, egui::ViewportId::ROOT);
    applied.issue.filter(|_| applied.requested.kind == kind)
}

pub(crate) fn recheck_system(ctx: &egui::Context) {
    let mut root = state(ctx, egui::ViewportId::ROOT);
    // Polling a viewer must not retry a rejected DWM material every second.
    // Renderer support is checked on each paint; material changes retry on selection.
    if root.requested.kind != Effect::Off
        && matches!(root.issue, None | Some(Unavailable::WindowsSettings))
    {
        root.recheck = true;
        ctx.data_mut(|data| data.insert_temp(egui::ViewportId::ROOT.0, root));
    }
}

/// Called before painting. A change in strength only affects the fills;
/// switching between two active materials keeps the same GPU surface.
pub(crate) fn sync_root(
    ctx: &egui::Context,
    hwnd: Option<HWND>,
    requested: WindowEffects,
    alpha: Option<&RootAlpha>,
    title_bar: TitleBar,
) -> bool {
    let supported = hwnd.is_some() && alpha.is_some_and(RootAlpha::supported);
    let updated = sync(ctx, hwnd, requested, supported, title_bar);
    let active = current(ctx).kind != Effect::Off;
    if updated {
        if let Some(alpha) = alpha {
            alpha.request(active);
        }
        eframe::egui_wgpu::winit::invalidate_presented_frames();
        // Deferred Properties windows can be idle when the parent changes.
        let viewports = ctx.input(|input| input.raw.viewports.keys().copied().collect::<Vec<_>>());
        for viewport in viewports {
            ctx.request_repaint_of(viewport);
        }
    }
    active
}

/// Only Properties opts into the root's effect. Floating tabs have their own
/// transparent padding, and must never acquire a backdrop.
pub(crate) fn sync_properties(ctx: &egui::Context, hwnd: HWND) {
    if ctx.viewport_id() == egui::ViewportId::ROOT {
        return;
    }
    sync(ctx, Some(hwnd), root(ctx), true, TitleBar::Native);
}

fn sync(
    ctx: &egui::Context,
    hwnd: Option<HWND>,
    requested: WindowEffects,
    supported: bool,
    title_bar: TitleBar,
) -> bool {
    let id = ctx.viewport_id();
    let previous = state(ctx, id);
    if requested.kind == Effect::Off && previous.requested.kind == Effect::Off {
        return false;
    }
    let dark = ctx.global_style().visuals.dark_mode;
    let maximized_tabs =
        title_bar == TitleBar::Tabs && ctx.input(|i| i.viewport().maximized == Some(true));
    let handle = hwnd.map_or(0, |window| window.0 as isize);
    let same_window = handle == previous.hwnd;
    let same_material = same_window
        && dark == previous.dark
        && maximized_tabs == previous.maximized_tabs
        && requested.kind == previous.requested.kind
        && (previous.issue != Some(Unavailable::Renderer)) == supported;
    if same_material && !previous.recheck {
        if requested == previous.requested {
            return false;
        }
        ctx.data_mut(|data| {
            data.insert_temp(
                id.0,
                Applied {
                    requested,
                    ..previous
                },
            )
        });
        return true;
    }

    let issue = if requested.kind == Effect::Off {
        None
    } else if !supported {
        Some(Unavailable::Renderer)
    } else if id == egui::ViewportId::ROOT && !native::allowed() {
        Some(Unavailable::WindowsSettings)
    } else {
        None
    };
    let mut applied = Applied {
        hwnd: handle,
        dark,
        maximized_tabs,
        requested,
        issue,
        recheck: false,
    };
    if let Some(hwnd) = hwnd {
        let before = if same_window {
            previous.composition()
        } else {
            native::Composition::default()
        };
        if let Err(err) = native::apply(hwnd, title_bar, before, applied.composition()) {
            log::warn!(
                "[WINDOW] {:?} composition unavailable: {err}",
                requested.kind
            );
            applied.issue = Some(Unavailable::Material);
        }
    }
    ctx.data_mut(|data| data.insert_temp(id.0, applied));
    applied.effective() != previous.effective()
        || applied.issue != previous.issue
        || dark != previous.dark
        || !same_window
}

//! Resolve window composition separately from the colour palette. Child
//! viewports share one egui context, but each has its own native window.
use crate::domain::window_effects::{Effect, WindowAppearance, WindowBackground, WindowEffects};
use crate::infrastructure::windows::window_effects as native;
use eframe::{egui, egui_wgpu::winit::RootAlpha};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

#[cfg(test)]
mod native_tests;
mod paint;
mod picture;
mod popup;
#[cfg(test)]
mod tests;
pub(crate) use native::TitleBar;
pub(crate) use paint::{
    bar, base, content, modal, navigation_bar, overlay, paint_backdrop, surface, tab_strip,
    window_frame,
};
pub(crate) use picture::{image_status, tray_image, ImageStatus, TrayImage};
pub(super) use popup::PopupEffects;
pub(crate) use popup::{popup_frame, visit_popup_frames, PopupBackground};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    Renderer,
    WindowsSettings,
    Material,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Recheck {
    #[default]
    None,
    Settings,
    Composition,
}

#[derive(Clone, Copy, Default)]
struct Applied {
    hwnd: isize,
    dark: bool,
    maximized_tabs: bool,
    requested: WindowEffects,
    image: Option<ImageStatus>,
    issue: Option<Unavailable>,
    retry_after: Option<Instant>,
    recheck: Recheck,
}

impl Applied {
    fn effective(self) -> WindowEffects {
        if self.requested.active()
            && self.issue.is_none()
            && self
                .image
                .is_none_or(|s| matches!(s, ImageStatus::Ready { .. }))
        {
            self.requested
        } else {
            WindowEffects::default()
        }
    }

    fn composition(self) -> native::Composition {
        // An image is composed entirely inside an opaque window. This also
        // resets DWM when switching sources without changing the effect.
        let kind = if self.image.is_some() {
            Effect::Off
        } else {
            self.effective().kind
        };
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

/// A Windows notification can invalidate native attributes on every window.
pub(crate) fn recheck_system(ctx: &egui::Context) {
    request_recheck(ctx, Recheck::Composition);
}

pub(crate) fn poll_system_settings(ctx: &egui::Context) {
    request_recheck(ctx, Recheck::Settings);
}

fn request_recheck(ctx: &egui::Context, reason: Recheck) {
    let now = Instant::now();
    let viewports = ctx.input(|input| input.raw.viewports.keys().copied().collect::<Vec<_>>());
    for id in viewports {
        let mut applied = state(ctx, id);
        if !applied.requested.active() || applied.issue == Some(Unavailable::Renderer) {
            continue;
        }
        // A notification takes priority over polling and can end a retry delay.
        if reason == Recheck::Settings
            && (applied.recheck != Recheck::None
                || applied.retry_after.is_some_and(|deadline| now < deadline))
        {
            continue;
        }
        applied.recheck = reason;
        ctx.data_mut(|data| data.insert_temp(id.0, applied));
        if id != egui::ViewportId::ROOT {
            ctx.request_repaint_of(id);
        }
    }
}

#[derive(Clone, Copy)]
enum Image<'a> {
    Selected(&'a WindowBackground),
    Shared(ImageStatus),
}

/// Only crossing the opaque/translucent boundary changes the GPU surface.
pub(crate) fn sync_root(
    ctx: &egui::Context,
    hwnd: Option<HWND>,
    requested: &WindowAppearance,
    alpha: Option<&RootAlpha>,
    title_bar: TitleBar,
) -> bool {
    let image = picture::selection(ctx, requested).map(Image::Selected);
    let supported = image.is_some() || (hwnd.is_some() && alpha.is_some_and(RootAlpha::supported));
    let updated = sync(ctx, hwnd, requested.effect, image, supported, title_bar);
    let active = current(ctx).active();
    // The painter can return to opaque mode independently of the HWND and
    // its DWM attributes. Keep it in sync without reapplying the material.
    if let Some(alpha) = alpha {
        alpha.request(active && image.is_none());
    }
    if updated {
        eframe::egui_wgpu::winit::invalidate_presented_frames();
        super::repaint_viewports(ctx);
    }
    active
}

/// Only Properties opts into the root's effect. Floating tabs have their own
/// transparent padding, and must never acquire a backdrop.
pub(crate) fn sync_properties(ctx: &egui::Context, hwnd: HWND) {
    let id = ctx.viewport_id();
    if id == egui::ViewportId::ROOT {
        return;
    }
    // Each Properties window has a new id. egui keeps temporary data until exit.
    if ctx.input(|input| input.viewport().close_requested()) {
        ctx.data_mut(|data| data.remove::<Applied>(id.0));
        return;
    }
    let parent = state(ctx, egui::ViewportId::ROOT);
    sync(
        ctx,
        Some(hwnd),
        parent.effective(),
        parent.image.map(Image::Shared),
        true,
        TitleBar::Native,
    );
}

fn sync(
    ctx: &egui::Context,
    hwnd: Option<HWND>,
    requested: WindowEffects,
    image: Option<Image<'_>>,
    supported: bool,
    title_bar: TitleBar,
) -> bool {
    let id = ctx.viewport_id();
    let previous = state(ctx, id);
    if !requested.active() && !previous.requested.active() {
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
        && image.is_some() == previous.image.is_some()
        && requested.kind == previous.requested.kind
        && requested.active() == previous.requested.active()
        && (previous.issue != Some(Unavailable::Renderer)) == supported;
    let reuse = same_material && previous.recheck == Recheck::None;
    let issue = if reuse {
        previous.issue
    } else if !requested.active() {
        None
    } else if !supported {
        Some(Unavailable::Renderer)
    } else if id == egui::ViewportId::ROOT && !native::allowed() {
        Some(Unavailable::WindowsSettings)
    } else {
        None
    };
    // Decide accessibility before starting file I/O or uploading textures.
    let image = image.map(|image| match image {
        Image::Selected(_) if issue.is_some() => {
            picture::release(ctx);
            ImageStatus::Empty
        }
        Image::Selected(bg) => picture::prepare(ctx, bg, requested.intensity),
        Image::Shared(status) => status,
    });
    if reuse {
        if requested == previous.requested && image == previous.image {
            return false;
        }
        ctx.data_mut(|data| {
            data.insert_temp(
                id.0,
                Applied {
                    requested,
                    image,
                    ..previous
                },
            )
        });
        return true;
    }

    let mut applied = Applied {
        hwnd: handle,
        dark,
        maximized_tabs,
        requested,
        image,
        issue,
        retry_after: None,
        recheck: Recheck::None,
    };
    let refresh = match (previous.recheck, hwnd) {
        (Recheck::Composition, _) => true,
        (Recheck::Settings, Some(hwnd)) if same_material && previous.issue.is_none() => {
            native::backdrop_lost(hwnd, applied.composition().kind)
        }
        _ => false,
    };
    if let Some(hwnd) = hwnd {
        let before = if same_window {
            previous.composition()
        } else {
            native::Composition::default()
        };
        if let Err(err) = native::apply(hwnd, title_bar, before, applied.composition(), refresh) {
            if !same_material || previous.issue != Some(Unavailable::Material) {
                log::warn!(
                    "[WINDOW] {:?} composition unavailable: {err}",
                    requested.kind
                );
            }
            applied.issue = Some(Unavailable::Material);
            // Viewers poll once per second. Avoid repeatedly applying an
            // unsupported material while still recovering from DWM restarts.
            applied.retry_after = Some(Instant::now() + Duration::from_secs(30));
        }
    }
    ctx.data_mut(|data| data.insert_temp(id.0, applied));
    refresh
        || applied.image != previous.image
        || applied.effective() != previous.effective()
        || applied.issue != previous.issue
        || dark != previous.dark
        || !same_window
}

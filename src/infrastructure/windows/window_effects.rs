//! Native window composition for Acrylic, Mica, Mica Alt and per-pixel alpha.
use super::{app_theme, window_corners};
use crate::domain::window_effects::Effect;
use std::mem::size_of;
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmIsCompositionEnabled,
    DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMNCRP_USEWINDOWSTYLE, DWMSBT_AUTO,
    DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_NCRENDERING_POLICY,
    DWMWA_SYSTEMBACKDROP_TYPE, DWM_SYSTEMBACKDROP_TYPE,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub(crate) fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: the buffer is writable and its size is specified in both places.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
}

pub(crate) fn allowed() -> bool {
    !high_contrast()
        && app_theme::transparency_enabled()
        && unsafe { DwmIsCompositionEnabled() }.is_ok_and(|enabled| enabled.as_bool())
}

fn backdrop(kind: Effect) -> Option<DWM_SYSTEMBACKDROP_TYPE> {
    match kind {
        Effect::Mica => Some(DWMSBT_MAINWINDOW),
        Effect::MicaAlt => Some(DWMSBT_TABBEDWINDOW),
        Effect::Acrylic => Some(DWMSBT_TRANSIENTWINDOW),
        Effect::Off | Effect::Transparent | Effect::Glass => None,
    }
}

pub(crate) fn current_backdrop(hwnd: HWND) -> Result<DWM_SYSTEMBACKDROP_TYPE> {
    let mut value = DWM_SYSTEMBACKDROP_TYPE::default();
    // SAFETY: DWM writes one correctly sized backdrop type during the call.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_mut(&mut value).cast(),
            std::mem::size_of_val(&value) as u32,
        )?;
    }
    Ok(value)
}

/// Standalone viewers have no main-window subclass to forward DWM notifications.
pub(crate) fn backdrop_lost(hwnd: HWND, kind: Effect) -> bool {
    backdrop(kind)
        .is_some_and(|expected| current_backdrop(hwnd).is_ok_and(|actual| actual != expected))
}

fn set_backdrop(hwnd: HWND, material: DWM_SYSTEMBACKDROP_TYPE) -> Result<()> {
    // SAFETY: DWM reads one DWM_SYSTEMBACKDROP_TYPE during this call.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&material).cast(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TitleBar {
    Tabs,
    Native,
}

fn reset_backdrop(hwnd: HWND, title_bar: TitleBar) {
    let _ = set_backdrop(hwnd, DWMSBT_AUTO);
    if title_bar == TitleBar::Native {
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default()) };
    }
}

// winit retains WS_CAPTION for snapping even on undecorated windows. When
// maximized, DWM can paint that caption under the translucent tab strip.
// Keep the styles and hit testing intact, and restore the frame on unmaximize.
fn set_caption_hidden(hwnd: HWND, hidden: bool) -> Result<()> {
    let policy = if hidden {
        DWMNCRP_DISABLED
    } else {
        DWMNCRP_USEWINDOWSTYLE
    };
    // SAFETY: DWM copies this DWMNCRENDERINGPOLICY during the call.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            std::ptr::from_ref(&policy).cast(),
            std::mem::size_of_val(&policy) as u32,
        )
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Composition {
    pub kind: Effect,
    pub dark: bool,
    pub hide_caption: bool,
}

fn update(
    hwnd: HWND,
    title_bar: TitleBar,
    previous: Composition,
    next: Composition,
    refresh: bool,
) -> Result<()> {
    if previous.hide_caption != next.hide_caption || (refresh && next.hide_caption) {
        set_caption_hidden(hwnd, next.hide_caption)?;
    }
    if !refresh && previous.kind == next.kind && previous.dark == next.dark {
        return Ok(());
    }
    let Some(material) = backdrop(next.kind) else {
        if backdrop(previous.kind).is_some() {
            reset_backdrop(hwnd, title_bar);
        }
        return Ok(());
    };
    let _ = window_corners::apply_dark_title_bar(hwnd, next.dark);
    set_backdrop(hwnd, material)?;
    // The borderless DirectComposition visual already covers the client.
    // Extending the native frame brings back the caption buttons on restore.
    if title_bar == TitleBar::Tabs {
        return Ok(());
    }
    extend_frame(hwnd)
}

fn extend_frame(hwnd: HWND) -> Result<()> {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }
}

/// A GDI popup needs the extended frame even for plain per-pixel alpha.
pub(crate) fn apply_popup(hwnd: HWND, kind: Effect, dark: bool) -> Result<()> {
    match kind {
        Effect::Off => Ok(()),
        Effect::Transparent | Effect::Glass => extend_frame(hwnd),
        Effect::Acrylic | Effect::Mica | Effect::MicaAlt => apply(
            hwnd,
            TitleBar::Native,
            Composition::default(),
            Composition {
                kind,
                dark,
                hide_caption: false,
            },
            false,
        ),
    }
}

/// Roll back both parts of the frame when a request falls back to opaque.
pub(crate) fn apply(
    hwnd: HWND,
    title_bar: TitleBar,
    previous: Composition,
    next: Composition,
    refresh: bool,
) -> Result<()> {
    let result = update(hwnd, title_bar, previous, next, refresh);
    if result.is_err() {
        if backdrop(previous.kind).is_some() || backdrop(next.kind).is_some() {
            reset_backdrop(hwnd, title_bar);
        }
        if previous.hide_caption || next.hide_caption {
            let _ = set_caption_hidden(hwnd, false);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_system_materials_request_a_backdrop() {
        assert_eq!(backdrop(Effect::Mica), Some(DWMSBT_MAINWINDOW));
        assert_eq!(backdrop(Effect::MicaAlt), Some(DWMSBT_TABBEDWINDOW));
        assert_eq!(backdrop(Effect::Acrylic), Some(DWMSBT_TRANSIENTWINDOW));
        for kind in [Effect::Off, Effect::Glass, Effect::Transparent] {
            assert_eq!(backdrop(kind), None);
        }
    }
}

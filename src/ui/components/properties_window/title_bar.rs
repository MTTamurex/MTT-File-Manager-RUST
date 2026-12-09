//! Paints a Properties window's native title bar in the app theme.
//! eframe does not expose a child viewport's HWND: it is found once, by its
//! exact title, among this UI thread's windows.
use crate::app::properties::model::WindowModel;
use eframe::egui;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowTextW, IsWindow};

pub fn apply(ctx: &egui::Context, model: &mut WindowModel) {
    let dark = ctx.global_style().visuals.dark_mode;
    let caption = crate::ui::theme::current_palette(ctx).map(|palette| {
        [
            palette.background.r(),
            palette.background.g(),
            palette.background.b(),
        ]
    });
    let wanted = Some((dark, caption));
    let cached = model
        .native
        .hwnd
        .map(|raw| HWND(raw as *mut _))
        // SAFETY: IsWindow accepts any value and only reports validity.
        .filter(|hwnd| unsafe { IsWindow(Some(*hwnd)) }.as_bool());
    if cached.is_some() && model.native.painted == wanted {
        return;
    }
    let Some(hwnd) = cached.or_else(|| find(&model.title_sent)) else {
        // The title reaches the OS after this frame: look again shortly.
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        return;
    };
    crate::ui::theme::apply_native_title_bar(ctx, hwnd);
    model.native.hwnd = Some(hwnd.0 as isize);
    model.native.painted = wanted;
}

struct Search {
    title: Vec<u16>,
    found: Option<HWND>,
}

fn find(title: &str) -> Option<HWND> {
    if title.is_empty() {
        return None;
    }
    let mut search = Search {
        title: title.encode_utf16().collect(),
        found: None,
    };
    // SAFETY: the callback only runs during this synchronous call, while `search` lives.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(matches_title),
            LPARAM(std::ptr::from_mut(&mut search) as isize),
        );
    }
    search.found
}

unsafe extern "system" fn matches_title(hwnd: HWND, state: LPARAM) -> BOOL {
    // SAFETY: `state` is the `Search` passed by `find`, alive for the enumeration.
    let search = unsafe { &mut *(state.0 as *mut Search) };
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(hwnd, &mut buffer) } as usize;
    if buffer[..length] == search.title[..] {
        search.found = Some(hwnd);
        BOOL(0)
    } else {
        BOOL(1)
    }
}

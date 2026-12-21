//! Paints a Properties window's native title bar in the app theme.
//! eframe does not expose a child viewport's HWND: it is found once, by its
//! exact title, among this UI thread's windows not yet claimed by another
//! Properties window (two items can share a name, and so a title).
use crate::app::properties::model::WindowModel;
use eframe::egui;
use parking_lot::Mutex;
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
    let Some(hwnd) = cached.or_else(|| claim(&model.title_sent)) else {
        // The title reaches the OS after this frame: look again shortly.
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        return;
    };
    if cached.is_none() || model.native.painted != wanted {
        crate::ui::theme::apply_native_title_bar(ctx, hwnd);
        model.native.hwnd = Some(hwnd.0 as isize);
        model.native.painted = wanted;
    }
    crate::ui::theme::effects::sync_properties(ctx, hwnd);
}

/// Native windows already matched to a Properties window.
static CLAIMED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

struct Search {
    title: Vec<u16>,
    claimed: Vec<isize>,
    found: Option<HWND>,
}

fn claim(title: &str) -> Option<HWND> {
    if title.is_empty() {
        return None;
    }
    let mut claimed = CLAIMED.lock();
    // SAFETY: IsWindow accepts any value and only reports validity.
    claimed.retain(|&raw| unsafe { IsWindow(Some(HWND(raw as *mut _))) }.as_bool());
    let found = find(title, claimed.clone())?;
    claimed.push(found.0 as isize);
    Some(found)
}

fn find(title: &str, claimed: Vec<isize>) -> Option<HWND> {
    let mut search = Search {
        title: title.encode_utf16().collect(),
        claimed,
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
    if buffer[..length] == search.title[..] && !search.claimed.contains(&(hwnd.0 as isize)) {
        search.found = Some(hwnd);
        BOOL(0)
    } else {
        BOOL(1)
    }
}

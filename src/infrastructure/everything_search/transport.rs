use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use mtt_search_protocol::search_pattern::SearchPattern;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetWindowThreadProcessId, MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassW,
    SendMessageTimeoutW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WM_USER,
    WNDCLASSW,
};

use super::{protocol, Interrupted, Unavailable};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Instance {
    window: usize,
    pid: u32,
}

impl Instance {
    fn hwnd(self) -> HWND {
        HWND(self.window as *mut _)
    }

    pub(super) fn current(self) -> bool {
        window_pid(self.hwnd()) == Some(self.pid)
    }

    pub(super) fn ensure_loaded(self, deadline: Instant) -> Result<(), Unavailable> {
        if !self.current() {
            return Err(Unavailable::Missing);
        }
        match send(
            self.hwnd(),
            WM_USER,
            WPARAM(protocol::IS_DB_LOADED),
            LPARAM(0),
            deadline,
        ) {
            Some(0) => Err(Unavailable::Loading),
            Some(_) => Ok(()),
            None if !self.current() => Err(Unavailable::Missing),
            None => Err(Unavailable::Unresponsive),
        }
    }
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

fn send(hwnd: HWND, msg: u32, param: WPARAM, data: LPARAM, deadline: Instant) -> Option<usize> {
    let remaining = deadline.checked_duration_since(Instant::now())?;
    let millis = remaining.as_millis().clamp(1, 350) as u32;
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            param,
            data,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            millis,
            Some(&mut result),
        )
    };
    (sent.0 != 0).then_some(result)
}

fn class_instance(class: PCWSTR, deadline: Instant) -> Result<Instance, Unavailable> {
    let window = unsafe { FindWindowW(class, None) }.map_err(|_| Unavailable::Missing)?;
    let pid = window_pid(window).ok_or(Unavailable::Missing)?;
    let command = |command| {
        send(window, WM_USER, WPARAM(command), LPARAM(0), deadline).ok_or(Unavailable::Unresponsive)
    };
    if command(protocol::GET_MAJOR_VERSION)? != 1 || command(protocol::GET_MINOR_VERSION)? < 4 {
        return Err(Unavailable::Missing);
    }
    let instance = Instance {
        window: window.0 as usize,
        pid,
    };
    instance.ensure_loaded(deadline)?;
    Ok(instance)
}

pub(super) fn find_instance(deadline: Instant) -> Result<Instance, Unavailable> {
    let mut reason = Unavailable::Missing;
    for class in [
        w!("EVERYTHING_TASKBAR_NOTIFICATION"),
        w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5b)"),
        w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"),
    ] {
        match class_instance(class, deadline) {
            Ok(instance) => return Ok(instance),
            Err(Unavailable::Missing) => {}
            Err(other) if reason != Unavailable::Loading => reason = other,
            Err(_) => {}
        }
    }
    Err(reason)
}

struct PendingReply {
    instance: Instance,
    id: u32,
    bytes: Option<Vec<u8>>,
    oversized: bool,
}

thread_local! {
    static REPLY: RefCell<Option<PendingReply>> = const { RefCell::new(None) };
}

unsafe extern "system" fn reply_proc(
    hwnd: HWND,
    msg: u32,
    sender: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg != WM_COPYDATA {
        return unsafe { DefWindowProcW(hwnd, msg, sender, lparam) };
    }
    let Some(data) = (unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }) else {
        return LRESULT(0);
    };
    let len = data.cbData as usize;
    if len == 0 || data.lpData.is_null() {
        return LRESULT(0);
    }
    REPLY.with_borrow_mut(|reply| {
        let Some(reply) = reply.as_mut() else {
            return LRESULT(0);
        };
        if data.dwData != reply.id as usize
            || reply.bytes.is_some()
            || reply.oversized
            || (sender.0 != 0 && sender.0 != reply.instance.window)
        {
            return LRESULT(0);
        }
        if len > protocol::MAX_REPLY_BYTES {
            reply.oversized = true;
            return LRESULT(1);
        }
        // Windows owns the COPYDATA buffer until this window procedure returns.
        let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), len) };
        reply.bytes = Some(bytes.to_vec());
        LRESULT(1)
    })
}

pub(super) struct ReplyWindow {
    handle: HWND,
    batch_size: u32,
}

impl ReplyWindow {
    pub(super) fn new(result_limit: usize) -> Option<Self> {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }.ok()?.0);
        let name = w!("MTT.FileManager.EverythingReply");
        if !REGISTERED.get_or_init(|| unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(reply_proc),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            }) != 0
        }) {
            return None;
        }
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                name,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        }
        .ok()
        .map(|handle| {
            // Everything reruns the whole search for every batch, so one
            // batch should cover the page whenever the reply size allows.
            let batch_size = u32::try_from(result_limit)
                .unwrap_or(u32::MAX)
                .clamp(protocol::BATCH_SIZE, protocol::MAX_BATCH_SIZE)
                .next_multiple_of(protocol::BATCH_SIZE);
            Self { handle, batch_size }
        })
    }

    pub(super) fn batch(
        &self,
        instance: Instance,
        query: SearchPattern<'_>,
        offset: u32,
        fields: protocol::Fields,
        deadline: Instant,
        cancelled: &impl Fn() -> bool,
    ) -> Result<protocol::Batch, Interrupted> {
        let mut count = if offset == 0 {
            self.batch_size
        } else {
            self.batch_size.max(protocol::BATCH_SIZE * 4)
        };
        loop {
            if let Some(batch) = self.request_batch(
                instance,
                query,
                (offset, count),
                fields,
                protocol::Sort::NameAscending,
                deadline,
                cancelled,
            )? {
                return Ok(batch);
            }
            if count == 1 {
                return Err(Unavailable::Unresponsive.into());
            }
            count /= 2;
        }
    }

    /// Exactly the `count` results from `offset` in `sort` order: the rows a
    /// scrolled list shows. A reply too large for one message is an error.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn window(
        &self,
        instance: Instance,
        query: SearchPattern<'_>,
        offset: u32,
        count: u32,
        fields: protocol::Fields,
        sort: protocol::Sort,
        deadline: Instant,
        cancelled: &impl Fn() -> bool,
    ) -> Result<protocol::Batch, Interrupted> {
        self.request_batch(
            instance,
            query,
            (offset, count),
            fields,
            sort,
            deadline,
            cancelled,
        )?
        .ok_or_else(|| Unavailable::Unresponsive.into())
    }

    #[allow(clippy::too_many_arguments)]
    fn request_batch(
        &self,
        instance: Instance,
        query: SearchPattern<'_>,
        (offset, count): (u32, u32),
        fields: protocol::Fields,
        sort: protocol::Sort,
        deadline: Instant,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Option<protocol::Batch>, Interrupted> {
        static NEXT_ID: AtomicU32 = AtomicU32::new(1);
        if cancelled() {
            return Err(Interrupted::Cancelled);
        }
        if !instance.current() {
            return Err(Unavailable::Missing.into());
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let bytes =
            protocol::encode_query(self.handle.0 as u32, id, query, offset, count, fields, sort);
        let data = COPYDATASTRUCT {
            dwData: protocol::QUERY2_W,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr().cast_mut().cast(),
        };
        REPLY.set(Some(PendingReply {
            instance,
            id,
            bytes: None,
            oversized: false,
        }));
        let received = (|| {
            let sent = send(
                instance.hwnd(),
                WM_COPYDATA,
                WPARAM(self.handle.0 as usize),
                LPARAM(&data as *const _ as isize),
                deadline,
            );
            if cancelled() {
                return Err(Interrupted::Cancelled);
            }
            match sent {
                Some(1) => {}
                Some(_) => return Err(Unavailable::Missing.into()),
                None if !instance.current() => return Err(Unavailable::Missing.into()),
                None => return Err(Unavailable::Unresponsive.into()),
            }
            loop {
                if cancelled() {
                    return Err(Interrupted::Cancelled);
                }
                let (oversized, bytes) = REPLY.with_borrow_mut(|reply| {
                    let reply = reply
                        .as_mut()
                        .expect("reply pending until the request completes");
                    (reply.oversized, reply.bytes.take())
                });
                if oversized {
                    return Ok(None);
                }
                if let Some(bytes) = bytes {
                    let batch = protocol::decode_batch(&bytes, offset, count, fields, sort)
                        .ok_or(Unavailable::Unresponsive)?;
                    if cancelled() {
                        return Err(Interrupted::Cancelled);
                    }
                    if batch.entries.is_empty() {
                        instance.ensure_loaded(deadline)?;
                    }
                    return Ok(Some(batch));
                }
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .ok_or(Unavailable::Unresponsive)?;
                unsafe {
                    MsgWaitForMultipleObjectsEx(
                        None,
                        remaining.as_millis().clamp(1, 15) as u32,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    let mut msg = MSG::default();
                    // PeekMessage also delivers incoming, non-queued WM_COPYDATA.
                    if PeekMessageW(&mut msg, Some(self.handle), 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
            }
        })();
        REPLY.set(None);
        received
    }
}

impl Drop for ReplyWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

#[cfg(test)]
pub(super) fn test_instance(name: &str, deadline: Instant) -> Result<Instance, Unavailable> {
    let class: Vec<_> = format!("EVERYTHING_TASKBAR_NOTIFICATION_({name})")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    class_instance(PCWSTR(class.as_ptr()), deadline)
}

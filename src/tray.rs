use crate::{MSG_LEAVE, MSG_WHEEL, wide};
use std::{cell::Cell, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::{Shell::*, WindowsAndMessaging::*},
};

pub const ID: u16 = 1;
pub const CALLBACK: u32 = WM_APP + 1;

pub struct Tray {
    data: NOTIFYICONDATAW,
    added: bool,
}

impl Tray {
    pub fn new(window: HWND, icon: HICON) -> Self {
        let mut tray = Self {
            data: NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: u32::from(ID),
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                uCallbackMessage: CALLBACK,
                hIcon: icon,
                ..Default::default()
            },
            added: false,
        };
        tray.tooltip("屏幕亮度");
        tray
    }

    pub fn add(&mut self) -> bool {
        if unsafe { Shell_NotifyIconW(NIM_ADD, &self.data) } == 0 {
            return false;
        }
        self.added = true;
        self.data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &self.data) } == 0 {
            self.remove();
        }
        self.added
    }

    pub fn added(&self) -> bool {
        self.added
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data) };
            self.added = false;
        }
    }

    pub fn tooltip(&mut self, text: &str) {
        let text = wide(text);
        self.data.szTip.fill(0);
        let len = text.len().min(self.data.szTip.len() - 1);
        self.data.szTip[..len].copy_from_slice(&text[..len]);
        if self.added {
            let data = NOTIFYICONDATAW {
                uFlags: NIF_TIP | NIF_SHOWTIP,
                ..self.data
            };
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        }
    }

    pub fn rect(&self) -> Option<RECT> {
        if !self.added {
            return None;
        }
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.data.hWnd,
            uID: self.data.uID,
            ..Default::default()
        };
        let mut rect = RECT::default();
        let hr = unsafe { Shell_NotifyIconGetRect(&id, &mut rect) };
        (hr == 0 && rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
    }

    pub fn hit_rect(&self) -> Option<RECT> {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return None;
        }
        let rect = self.rect()?;
        (inside(rect, point) && shell_at(point)).then_some(rect)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

fn shell_at(point: POINT) -> bool {
    let mut class = [0u16; 80];
    // WindowFromPoint catches occlusion. The root must still be a taskbar/overflow surface.
    let count = unsafe {
        GetClassNameW(
            GetAncestor(WindowFromPoint(point), GA_ROOT),
            class.as_mut_ptr(),
            class.len() as i32,
        )
    };
    count > 0
        && [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland",
        ]
        .iter()
        .any(|name| {
            class[..count as usize]
                .iter()
                .copied()
                .eq(name.encode_utf16())
        })
}

pub fn inside(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

pub fn same(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

#[derive(Clone, Copy)]
struct Hit {
    window: HWND,
    epoch: usize,
    rect: RECT,
}

thread_local! {
    // A low-level hook is called on its installing thread, via that thread's message queue.
    static HIT: Cell<Option<Hit>> = const { Cell::new(None) };
}

pub struct Hover {
    hook: HHOOK,
    epoch: usize,
}

impl Hover {
    pub fn new() -> Self {
        Self {
            hook: null_mut(),
            epoch: 0,
        }
    }

    pub fn active(&self) -> bool {
        !self.hook.is_null()
    }

    pub fn arm(&mut self, window: HWND, instance: HINSTANCE, rect: RECT) -> bool {
        self.disarm();
        self.epoch = self.epoch.wrapping_add(1);
        self.hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0) };
        if self.hook.is_null() {
            return false;
        }
        HIT.set(Some(Hit {
            window,
            epoch: self.epoch,
            rect,
        }));
        true
    }

    pub fn validates(&self, rect: RECT) -> bool {
        HIT.get().is_some_and(|hit| same(hit.rect, rect))
    }

    pub fn epoch(&self) -> usize {
        self.epoch
    }

    pub fn disarm(&mut self) {
        HIT.set(None);
        if !self.hook.is_null() {
            unsafe { UnhookWindowsHookEx(self.hook) };
            self.hook = null_mut();
        }
    }
}

impl Drop for Hover {
    fn drop(&mut self) {
        self.disarm();
    }
}

unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0
        && let Some(hit) = HIT.get()
    {
        // Windows owns the structure for the duration of this hook invocation.
        let input = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        if !inside(hit.rect, input.pt) {
            HIT.set(None);
            unsafe { PostMessageW(hit.window, MSG_LEAVE, hit.epoch, 0) };
        } else if message == WM_MOUSEWHEEL as WPARAM {
            let units = (input.mouseData >> 16) as i16;
            if units != 0
                && unsafe { PostMessageW(hit.window, MSG_WHEEL, hit.epoch, LPARAM::from(units)) }
                    != 0
            {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

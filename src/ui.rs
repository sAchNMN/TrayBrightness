use crate::{
    MSG_OSD_DRAG, MSG_OSD_HOVER, MSG_PANEL_CLOSE, MSG_RELATIVE, MSG_SLIDER, MSG_SURFACE_WHEEL,
    state::Status, wide,
};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Controls::*,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            EnableWindow, GetCapture, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE,
            TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_NEXT, VK_PRIOR,
            VK_RIGHT, VK_UP,
        },
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

#[path = "appearance.rs"]
mod appearance;
use appearance::{Painter, paint};

const OSD_CLASS: &str = "TrayBrightness.Osd";
const OSD_TRACK_CLASS: &str = "TrayBrightness.OsdTrack";
const PANEL_CLASS: &str = "TrayBrightness.Panel";
// CommCtrl.h defines TBM_GETPOS as WM_USER. windows-sys 0.61 omits the alias.
const TBM_GETPOS: u32 = WM_USER;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub value: Option<u8>,
    pub status: Status,
    pub detail: &'static str,
}

thread_local! {
    // Window callbacks can be entered synchronously during layout. Painting only reads this copy.
    static VIEW: Cell<View> = const { Cell::new(View { value: None, status: Status::Probing, detail: "正在读取显示器亮度…" }) };
    static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
    static ADJUSTABLE: Cell<bool> = const { Cell::new(false) };
    static DRAG: Cell<HWND> = const { Cell::new(null_mut()) };
    static DRAG_VALUE: Cell<Option<u8>> = const { Cell::new(None) };
    static HOT: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub struct Ui {
    pub osd: HWND,
    pub panel: HWND,
    osd_track: HWND,
    slider: HWND,
}

impl Ui {
    pub fn create(owner: HWND, instance: HINSTANCE) -> Option<Self> {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if unsafe { InitCommonControlsEx(&controls) } == 0
            || !register(instance, OSD_CLASS, Some(osd_proc))
            || !register(instance, OSD_TRACK_CLASS, Some(osd_track_proc))
            || !register(instance, PANEL_CLASS, Some(panel_proc))
        {
            return None;
        }
        let mut ui = Self {
            osd: null_mut(),
            panel: null_mut(),
            osd_track: null_mut(),
            slider: null_mut(),
        };
        ui.osd = create_window(
            OSD_CLASS,
            "屏幕亮度",
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            owner,
            instance,
        );
        if !ui.osd.is_null() {
            // Use an owned input surface because HTTRANSPARENT alone cannot pass hits across threads.
            ui.osd_track = create_window(
                OSD_TRACK_CLASS,
                "",
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
                ui.osd,
                instance,
            );
        }
        ui.panel = create_window(
            PANEL_CLASS,
            "亮度调节",
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            owner,
            instance,
        );
        if ui.osd.is_null()
            || ui.osd_track.is_null()
            || ui.panel.is_null()
            || unsafe { SetLayeredWindowAttributes(ui.osd, 0, 255, LWA_ALPHA) } == 0
            || unsafe { SetLayeredWindowAttributes(ui.osd_track, 0, 1, LWA_ALPHA) } == 0
        {
            return None;
        }
        ui.slider = unsafe {
            CreateWindowExW(
                0,
                TRACKBAR_CLASSW,
                wide("亮度").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_NOTICKS,
                0,
                0,
                0,
                0,
                ui.panel,
                1 as HMENU,
                instance,
                null_mut(),
            )
        };
        if ui.slider.is_null()
            || unsafe { SetWindowSubclass(ui.slider, Some(slider_proc), 1, owner as usize) } == 0
        {
            return None;
        }
        unsafe {
            SendMessageW(ui.slider, TBM_SETRANGEMAX, 0, 100);
            SendMessageW(ui.slider, TBM_SETLINESIZE, 0, 2);
        }
        Some(ui)
    }

    pub fn update(&self, view: View, enabled: bool) {
        let availability_changed = ADJUSTABLE.replace(enabled) != enabled;
        let previous = VIEW.replace(view);
        if self.panel_visible() {
            if view.value != previous.value || availability_changed {
                self.sync_slider(view, enabled);
            }
            if view != previous {
                unsafe { InvalidateRect(self.panel, null_mut(), 0) };
            }
        }
        if self.osd_visible() && view != previous {
            unsafe { InvalidateRect(self.osd, null_mut(), 0) };
        }
        if availability_changed && self.osd_visible() && !self.osd_dragging() {
            self.sync_osd_track();
        }
    }

    fn sync_slider(&self, view: View, enabled: bool) {
        unsafe {
            EnableWindow(self.slider, i32::from(enabled));
            if let Some(value) = view.value
                && SendMessageW(self.slider, TBM_GETPOS, 0, 0) != LRESULT::from(value)
            {
                SendMessageW(self.slider, TBM_SETPOS, 1, LPARAM::from(value));
            }
        }
    }

    pub fn panel_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.panel) != 0 }
    }

    pub fn osd_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.osd) != 0 }
    }

    pub fn show_osd(&self) {
        if self.osd_visible() {
            if !ADJUSTABLE.get() {
                self.sync_osd_track();
            }
            return;
        }
        appearance::theme();
        // The primary monitor owns desktop coordinate (0, 0) in this DPI context.
        let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        if let Some(work) = work_area(monitor) {
            let dpi = position_for_dpi(self.osd, work.left, work.top);
            let w = scale(280, dpi).min(work.right - work.left);
            let h = scale(56, dpi);
            appearance::shape(self.osd, w, h, h);
            let x = work.left + (work.right - work.left - w) / 2;
            let y = (work.bottom - scale(48, dpi) - h).max(work.top);
            unsafe {
                SetWindowPos(
                    self.osd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            self.sync_osd_track();
        }
    }

    fn sync_osd_track(&self) {
        let bounds = track(self.osd, 48, 68);
        let mut origin = POINT {
            x: bounds.left,
            y: bounds.top,
        };
        unsafe {
            if ADJUSTABLE.get()
                && bounds.left < bounds.right
                && ClientToScreen(self.osd, &mut origin) != 0
            {
                SetWindowPos(
                    self.osd_track,
                    HWND_TOPMOST,
                    origin.x,
                    origin.y,
                    bounds.right - bounds.left + 1,
                    bounds.bottom - bounds.top + 1,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                clear_hot(self.osd_track);
                ShowWindow(self.osd_track, SW_HIDE);
            }
        }
    }

    pub fn hide_osd(&self) {
        end_drag(self.osd_track);
        clear_hot(self.osd_track);
        unsafe { ShowWindow(self.osd_track, SW_HIDE) };
        unsafe { ShowWindow(self.osd, SW_HIDE) };
    }

    pub fn osd_dragging(&self) -> bool {
        DRAG.get() == self.osd_track
    }

    pub fn osd_engaged(&self) -> bool {
        self.osd_dragging() || HOT.get() == self.osd_track
    }

    pub fn update_theme(&self) {
        let panel = self.panel_visible();
        let osd = self.osd_visible();
        if (panel || osd) && appearance::theme() {
            unsafe {
                if panel {
                    InvalidateRect(self.panel, null_mut(), 0);
                    InvalidateRect(self.slider, null_mut(), 0);
                }
                if osd {
                    InvalidateRect(self.osd, null_mut(), 0);
                }
            }
        }
    }

    pub fn show_panel(&self, anchor: RECT, enabled: bool) {
        appearance::theme();
        let monitor = unsafe { MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST) };
        if let Some(work) = work_area(monitor) {
            let center_x = anchor.left + (anchor.right - anchor.left) / 2;
            let center_y = anchor.top + (anchor.bottom - anchor.top) / 2;
            let dpi = position_for_dpi(self.panel, center_x, center_y);
            let w = scale(288, dpi).min(work.right - work.left);
            let h = scale(92, dpi).min(work.bottom - work.top);
            appearance::shape(self.panel, w, h, scale(36, dpi));
            let x = (center_x - w / 2).clamp(work.left, work.right - w);
            let gap = scale(8, dpi);
            let y = (if center_y < work.top + (work.bottom - work.top) / 2 {
                anchor.bottom + gap
            } else {
                anchor.top - h - gap
            })
            .clamp(work.top, work.bottom - h);
            self.sync_slider(VIEW.get(), enabled);
            unsafe { InvalidateRect(self.slider, null_mut(), 0) };
            unsafe {
                MoveWindow(
                    self.slider,
                    scale(12, dpi),
                    scale(42, dpi),
                    w - scale(24, dpi),
                    scale(34, dpi),
                    1,
                );
                SetWindowPos(self.panel, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
                SetForegroundWindow(self.panel);
                if enabled {
                    SetFocus(self.slider);
                }
            }
        }
    }

    pub fn hide_panel(&self) {
        end_drag(self.slider);
        clear_hot(self.slider);
        unsafe { ShowWindow(self.panel, SW_HIDE) };
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        // Destroying the panel also destroys its trackbar and the attached subclass.
        for window in [self.panel, self.osd_track, self.osd] {
            if !window.is_null() {
                unsafe { DestroyWindow(window) };
            }
        }
        PAINTER.with_borrow_mut(|painter| *painter = None);
    }
}

fn register(instance: HINSTANCE, class: &str, proc: WNDPROC) -> bool {
    let class = wide(class);
    let config = WNDCLASSW {
        lpfnWndProc: proc,
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    unsafe { RegisterClassW(&config) != 0 }
}

fn create_window(class: &str, title: &str, styles: u32, owner: HWND, instance: HINSTANCE) -> HWND {
    unsafe {
        CreateWindowExW(
            styles,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            owner,
            null_mut(),
            instance,
            null_mut(),
        )
    }
}

fn work_area(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.rcWork)
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn position_for_dpi(window: HWND, x: i32, y: i32) -> u32 {
    unsafe {
        SetWindowPos(
            window,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        GetDpiForWindow(window).max(96)
    }
}

unsafe extern "system" fn osd_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => crate::callback(|| paint(window, true)),
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

unsafe extern "system" fn osd_track_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR if ADJUSTABLE.get() && l as u16 == HTCLIENT as u16 => hand_cursor(),
        WM_MOUSEWHEEL if ADJUSTABLE.get() => {
            let osd = unsafe { GetWindow(window, GW_OWNER) };
            unsafe {
                SendMessageW(
                    GetWindow(osd, GW_OWNER),
                    MSG_SURFACE_WHEEL,
                    1,
                    wheel_units(w),
                )
            };
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if ADJUSTABLE.get() => {
            begin_drag(window);
            update_osd_hover(window, inside_client(window, l));
            osd_drag(window, Some(l), DRAG.get() != window);
            invalidate_osd(window);
            0
        }
        WM_MOUSEMOVE if ADJUSTABLE.get() => {
            update_osd_hover(window, inside_client(window, l));
            if DRAG.get() == window {
                osd_drag(window, Some(l), false);
            }
            0
        }
        WM_MOUSELEAVE => {
            update_osd_hover(window, false);
            0
        }
        WM_LBUTTONUP if end_drag(window) => {
            update_osd_hover(window, inside_client(window, l));
            osd_drag(window, Some(l), true);
            invalidate_osd(window);
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE if end_drag(window) => {
            osd_drag(window, None, true);
            invalidate_osd(window);
            0
        }
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

unsafe extern "system" fn panel_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => crate::callback(|| paint(window, false)),
        WM_ERASEBKGND => 1,
        WM_MOUSEWHEEL => {
            unsafe {
                SendMessageW(
                    GetWindow(window, GW_OWNER),
                    MSG_SURFACE_WHEEL,
                    0,
                    wheel_units(w),
                )
            };
            0
        }
        WM_HSCROLL if l != 0 => {
            // Native key-up sends TB_ENDTRACK even when the subclass handled key-down.
            if w as u16 == TB_ENDTRACK as u16 {
                return 0;
            }
            let control = l as HWND;
            let position = unsafe { SendMessageW(control, TBM_GETPOS, 0, 0) };
            unsafe {
                SendMessageW(
                    GetWindow(window, GW_OWNER),
                    MSG_SLIDER,
                    position as WPARAM,
                    0,
                )
            };
            0
        }
        WM_ACTIVATE if w as u16 == WA_INACTIVE as u16 => {
            unsafe { PostMessageW(GetWindow(window, GW_OWNER), MSG_PANEL_CLOSE, 0, 0) };
            0
        }
        WM_KEYDOWN if w == WPARAM::from(VK_ESCAPE) => {
            unsafe { PostMessageW(GetWindow(window, GW_OWNER), MSG_PANEL_CLOSE, 1, 0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

unsafe extern "system" fn slider_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    owner: usize,
) -> LRESULT {
    match message {
        WM_MOUSEWHEEL => {
            unsafe { SendMessageW(owner as HWND, MSG_SURFACE_WHEEL, 0, wheel_units(w)) };
            return 0;
        }
        WM_SETCURSOR if ADJUSTABLE.get() && l as u16 == HTCLIENT as u16 => {
            return hand_cursor();
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe { SetFocus(window) };
            begin_drag(window);
            panel_drag(window, owner as HWND, l, false);
            unsafe { InvalidateRect(window, null_mut(), 0) };
            return 0;
        }
        WM_MOUSEMOVE => {
            if set_hot(window, ADJUSTABLE.get() && inside_client(window, l)) {
                unsafe { InvalidateRect(window, null_mut(), 0) };
            }
            if DRAG.get() == window {
                panel_drag(window, owner as HWND, l, false);
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            if clear_hot(window) {
                unsafe { InvalidateRect(window, null_mut(), 0) };
            }
            return 0;
        }
        WM_LBUTTONUP if end_drag(window) => {
            panel_drag(window, owner as HWND, l, true);
            unsafe { InvalidateRect(window, null_mut(), 0) };
            return 0;
        }
        WM_CAPTURECHANGED | WM_CANCELMODE if end_drag(window) => {
            unsafe { InvalidateRect(window, null_mut(), 0) };
        }
        WM_KEYDOWN if w == WPARAM::from(VK_ESCAPE) => {
            unsafe { PostMessageW(owner as HWND, MSG_PANEL_CLOSE, 1, 0) };
            return 0;
        }
        WM_KEYDOWN => {
            let delta = match w as u16 {
                VK_LEFT | VK_UP => -2,
                VK_RIGHT | VK_DOWN => 2,
                VK_PRIOR => -unsafe { SendMessageW(window, TBM_GETPAGESIZE, 0, 0) },
                VK_NEXT => unsafe { SendMessageW(window, TBM_GETPAGESIZE, 0, 0) },
                _ => 0,
            };
            if delta != 0 {
                unsafe { SendMessageW(owner as HWND, MSG_RELATIVE, 0, delta) };
                return 0;
            }
        }
        WM_PAINT => return crate::callback(|| appearance::paint_slider(window)),
        WM_ERASEBKGND => return 1,
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, w, l) }
}

fn wheel_units(w: WPARAM) -> LPARAM {
    LPARAM::from((w >> 16) as i16)
}

fn hand_cursor() -> LRESULT {
    unsafe { SetCursor(LoadCursorW(null_mut(), IDC_HAND)) };
    1
}

fn inside_client(window: HWND, l: LPARAM) -> bool {
    let mut bounds = RECT::default();
    unsafe { GetClientRect(window, &mut bounds) };
    let x = mouse_x(l);
    let y = i32::from((l >> 16) as i16);
    x >= 0 && x < bounds.right && y >= 0 && y < bounds.bottom
}

fn clear_hot(window: HWND) -> bool {
    if HOT.get() != window {
        return false;
    }
    HOT.set(null_mut());
    true
}

fn set_hot(window: HWND, inside: bool) -> bool {
    if !inside {
        return clear_hot(window);
    }
    if HOT.get() == window {
        return false;
    }
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    if unsafe { TrackMouseEvent(&mut tracking) } == 0 {
        return false;
    }
    HOT.set(window);
    true
}

fn invalidate_osd(track: HWND) {
    unsafe { InvalidateRect(GetWindow(track, GW_OWNER), null_mut(), 0) };
}

fn update_osd_hover(track: HWND, inside: bool) {
    if set_hot(track, inside) {
        invalidate_osd(track);
        let osd = unsafe { GetWindow(track, GW_OWNER) };
        unsafe { SendMessageW(GetWindow(osd, GW_OWNER), MSG_OSD_HOVER, 0, 0) };
    }
}

fn mouse_x(l: LPARAM) -> i32 {
    i32::from(l as i16)
}

fn track(window: HWND, left: i32, right: i32) -> RECT {
    let mut client = RECT::default();
    unsafe { GetClientRect(window, &mut client) };
    let dpi = unsafe { GetDpiForWindow(window).max(1) };
    let y = client.bottom / 2;
    let band = scale(16, dpi);
    RECT {
        left: scale(left, dpi),
        right: client.right - scale(right, dpi),
        top: y - band,
        bottom: y + band,
    }
}

fn track_percent(x: i32, track: RECT) -> Option<u8> {
    let width = track.right - track.left;
    (width > 0).then(|| {
        let offset = (x - track.left).clamp(0, width);
        ((offset * 100 + width / 2) / width) as u8
    })
}

fn begin_drag(window: HWND) {
    unsafe { SetCapture(window) };
    if unsafe { GetCapture() } == window {
        DRAG.set(window);
        DRAG_VALUE.set(None);
    }
}

fn end_drag(window: HWND) -> bool {
    if DRAG.get() != window {
        return false;
    }
    // ReleaseCapture can synchronously deliver WM_CAPTURECHANGED.
    DRAG.set(null_mut());
    if unsafe { GetCapture() } == window {
        unsafe { ReleaseCapture() };
    }
    true
}

fn osd_drag(window: HWND, point: Option<LPARAM>, finished: bool) {
    let osd = unsafe { GetWindow(window, GW_OWNER) };
    let value = point.and_then(|l| {
        let mut bounds = RECT::default();
        unsafe { GetClientRect(window, &mut bounds) };
        bounds.right -= 1;
        track_percent(mouse_x(l), bounds)
    });
    if finished || DRAG_VALUE.replace(value) != value {
        unsafe {
            SendMessageW(
                GetWindow(osd, GW_OWNER),
                MSG_OSD_DRAG,
                value.map_or(101, WPARAM::from),
                LPARAM::from(finished),
            );
        }
    }
}

fn panel_drag(window: HWND, owner: HWND, l: LPARAM, finished: bool) {
    if let Some(value) = track_percent(mouse_x(l), track(window, 12, 12))
        && (finished || DRAG_VALUE.replace(Some(value)) != Some(value))
    {
        unsafe { SendMessageW(owner, MSG_SLIDER, WPARAM::from(value), 0) };
    }
}

fn draw(dc: HDC, font: HFONT, color: u32, text: &str, mut rect: RECT, alignment: u32) {
    let text = wide(text);
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut rect,
            alignment | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    }
}

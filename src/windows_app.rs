use crate::{
    autostart,
    state::{Brightness, OSD_TIME, Status, Wheel},
    tray::{self, Hover, Tray},
    ui::{Ui, View},
    worker::{Event, Worker},
};
use std::{
    cell::RefCell,
    mem::size_of,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::null_mut,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, RECT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Shell::{NIN_SELECT, NINF_KEY},
            WindowsAndMessaging::*,
        },
    },
    core::GUID,
};

pub const MSG_WHEEL: u32 = WM_APP + 2;
pub const MSG_LEAVE: u32 = WM_APP + 3;
pub const MSG_DEVICE: u32 = WM_APP + 4;
pub const MSG_SLIDER: u32 = WM_APP + 5;
pub const MSG_PANEL_CLOSE: u32 = WM_APP + 6;
pub const MSG_OSD_DRAG: u32 = WM_APP + 7;
const TIMER_HOVER: usize = 1;
const TIMER_OSD: usize = 2;
const TIMER_CONFIRM: usize = 3;
const TIMER_SHELL: usize = 4;
const TIMER_TOPOLOGY: usize = 5;
#[cfg(not(feature = "desktop-test"))]
const MAIN_WINDOW: &str = "TrayBrightness.Receiver";
#[cfg(feature = "desktop-test")]
const MAIN_WINDOW: &str = "TrayBrightness.Test.Receiver";
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const SHELL_RETRY: [u32; 5] = [125, 250, 500, 1000, 2000];

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn callback(call: impl FnOnce() -> LRESULT) -> LRESULT {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        unsafe { PostQuitMessage(1) };
        0
    })
}

struct MutexHandle(HANDLE);

impl Drop for MutexHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct MonitorNotifications(HDEVNOTIFY);

impl MonitorNotifications {
    fn register(window: HWND) -> Self {
        let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
            dbcc_size: size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
            dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE,
            dbcc_classguid: GUID::from_u128(0xe6f07b5f_ee97_4a90_b076_33f57bf4eaa7),
            ..Default::default()
        };
        Self(unsafe {
            RegisterDeviceNotificationW(
                window,
                (&raw const filter).cast(),
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        })
    }
}

impl Drop for MonitorNotifications {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { UnregisterDeviceNotification(self.0) };
        }
    }
}

pub fn run() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let instance = unsafe { GetModuleHandleW(null_mut()) };
    #[cfg(feature = "desktop-test")]
    crate::diagnostics::initialize();
    let name = if cfg!(feature = "desktop-test") {
        r"Local\TrayBrightness.DesktopTest"
    } else {
        r"Local\TrayBrightness"
    };
    let lock = unsafe { CreateMutexW(null_mut(), 0, wide(name).as_ptr()) };
    let error = unsafe { GetLastError() };
    if lock.is_null() {
        alert(null_mut(), "无法创建单实例锁。");
        return;
    }
    let _lock = MutexHandle(lock);
    if error == ERROR_ALREADY_EXISTS {
        return;
    }
    // Win32 MAKEINTRESOURCE encodes the 16-bit resource ID in the pointer value.
    let icon = unsafe { LoadIconW(instance, std::ptr::without_provenance(1)) };
    let class = wide(MAIN_WINDOW);
    let config = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: icon,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    if icon.is_null() || unsafe { RegisterClassW(&config) } == 0 {
        alert(null_mut(), "无法加载图标或注册窗口。");
        return;
    }
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("TrayBrightness").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if window.is_null() {
        alert(null_mut(), "无法创建消息窗口。");
        return;
    }
    let Some(app) = App::new(window, instance, icon) else {
        unsafe { DestroyWindow(window) };
        alert(null_mut(), "无法初始化亮度界面或设备线程。");
        return;
    };
    APP.replace(Some(app));
    APP.with_borrow_mut(|app| app.as_mut().unwrap().start());
    let mut message = MSG::default();
    let exit_code = loop {
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if result <= 0 {
            break if result == 0 { message.wParam } else { 1 };
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    };
    if let Some(mut app) = APP.take() {
        app.shutdown();
        drop(app);
    }
    unsafe { DestroyWindow(window) };
    if exit_code != 0 {
        alert(null_mut(), "亮度工具遇到内部错误，已退出。");
    }
}

fn alert(owner: HWND, text: &str) {
    unsafe {
        MessageBoxW(
            owner,
            wide(text).as_ptr(),
            wide("屏幕亮度").as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

enum Action {
    None,
    Menu,
    ShellFailed,
}

struct App {
    window: HWND,
    instance: HINSTANCE,
    tray: Tray,
    hover: Hover,
    last_hover: Option<(Instant, RECT)>,
    wheel: Wheel,
    ui: Ui,
    state: Brightness,
    worker: Worker,
    events: Receiver<Event>,
    taskbar_created: u32,
    _notifications: MonitorNotifications,
    shell_retry: usize,
    osd_until: Option<Instant>,
    detail: Option<&'static str>,
    resume: bool,
    suspended: bool,
    topology_at: Option<Instant>,
    menu: bool,
    shutting_down: bool,
    skip_click_until: Option<Instant>,
    tooltip: &'static str,
}

impl App {
    fn new(window: HWND, instance: HINSTANCE, icon: HICON) -> Option<Self> {
        let ui = Ui::create(window, instance)?;
        let (sender, events) = mpsc::channel();
        let address = window as usize;
        // This receiver window remains alive until the worker is joined. No message owns a pointer.
        let publish = move |event| {
            if sender.send(event).is_ok() {
                unsafe { PostMessageW(address as HWND, MSG_DEVICE, 0, 0) };
            }
        };
        #[cfg(not(feature = "desktop-test"))]
        let worker = Worker::start(crate::ddc::Physical::open, publish).ok()?;
        #[cfg(feature = "desktop-test")]
        let worker = Worker::start(crate::diagnostics::Simulated::open, publish).ok()?;
        let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        Some(Self {
            window,
            instance,
            tray: Tray::new(window, icon),
            hover: Hover::new(),
            last_hover: None,
            wheel: Wheel::default(),
            ui,
            state: Brightness::new(),
            worker,
            events,
            taskbar_created,
            _notifications: MonitorNotifications::register(window),
            topology_at: None,
            shell_retry: 0,
            osd_until: None,
            detail: None,
            resume: false,
            suspended: false,
            menu: false,
            shutting_down: false,
            skip_click_until: None,
            tooltip: "",
        })
    }

    fn start(&mut self) {
        self.render();
        self.worker.invalidate(self.state.generation);
        self.worker.probe(self.state.generation, true, false);
        self.install_tray();
    }

    fn install_tray(&mut self) -> bool {
        if self.tray.added() || self.tray.add() {
            return true;
        }
        if let Some(delay) = SHELL_RETRY.get(self.shell_retry) {
            self.shell_retry += 1;
            self.timer(TIMER_SHELL, *delay);
            true
        } else {
            false
        }
    }

    fn message(&mut self, message: u32, w: WPARAM, l: LPARAM) -> Action {
        if self.shutting_down {
            return Action::None;
        }
        if self.taskbar_created != 0 && message == self.taskbar_created {
            self.disarm();
            self.tray.remove();
            self.ui.hide_panel();
            self.kill(TIMER_SHELL);
            self.shell_retry = 0;
            self.install_tray();
            return Action::None;
        }
        #[cfg(feature = "desktop-test")]
        if message == tray::CALLBACK {
            if (l as u16) == WM_MOUSEMOVE as u16 {
                crate::diagnostics::note("tray-move", w as u32);
            } else {
                crate::diagnostics::note("tray-callback", u32::from(l as u16));
            }
        }
        match message {
            tray::CALLBACK if (l as usize >> 16) as u16 == tray::ID => match u32::from(l as u16) {
                WM_MOUSEMOVE if !self.menu => self.mouse_hover(POINT {
                    x: i32::from(w as i16),
                    y: i32::from((w >> 16) as i16),
                }),
                NIN_SELECT | NIN_KEYSELECT if !self.menu => self.toggle_panel(),
                WM_CONTEXTMENU if !self.menu => {
                    self.disarm();
                    self.ui.hide_panel();
                    self.hide_osd();
                    self.menu = true;
                    return Action::Menu;
                }
                _ => {}
            },
            MSG_WHEEL if w == self.hover.epoch() => self.scroll(l as i16),
            MSG_LEAVE if w == self.hover.epoch() => self.disarm(),
            MSG_SLIDER if self.ui.panel_visible() && w <= 100 => self.slider(w as u8),
            MSG_OSD_DRAG if self.ui.osd_visible() && !self.ui.panel_visible() => {
                self.kill(TIMER_OSD);
                if w <= 100 {
                    self.slider(w as u8);
                }
                if l != 0 {
                    self.show_osd(Instant::now());
                }
            }
            MSG_PANEL_CLOSE if self.ui.panel_visible() => {
                if w == 1 || unsafe { GetForegroundWindow() } != self.ui.panel {
                    if w == 0 && self.tray.hit_rect().is_some() {
                        self.skip_click_until = Some(Instant::now() + Duration::from_millis(300));
                    }
                    self.ui.hide_panel();
                }
            }
            MSG_DEVICE => self.device_events(),
            WM_TIMER => return self.on_timer(w),
            WM_DISPLAYCHANGE => self.topology(false),
            WM_DEVICECHANGE
                if matches!(
                    w as u32,
                    DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
                ) =>
            {
                self.topology(false)
            }
            WM_POWERBROADCAST if w as u32 == PBT_APMSUSPEND => {
                self.suspended = true;
                self.resume = false;
                self.invalidate_device();
            }
            WM_POWERBROADCAST
                if matches!(
                    w as u32,
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL
                ) =>
            {
                self.suspended = false;
                self.topology(true)
            }
            WM_CLOSE | WM_ENDSESSION if message == WM_CLOSE || w != 0 => self.shutdown(),
            #[cfg(feature = "desktop-test")]
            crate::diagnostics::MSG_DUMP => crate::diagnostics::dump(),
            _ => {}
        }
        Action::None
    }

    fn mouse_hover(&mut self, anchor: POINT) {
        let now = Instant::now();
        // When overflow is collapsed, Explorer reports the chevron rectangle for a hidden icon.
        // Require the Shell move notification's anchor to belong to the current icon rectangle.
        let Some(rect) = self
            .tray
            .hit_rect()
            .filter(|rect| tray::inside(*rect, anchor))
        else {
            self.disarm();
            return;
        };
        if self.hover.validates(rect) {
            return;
        }
        if self.hover.active() {
            self.disarm();
        }
        if self.last_hover.is_none_or(|(previous, old)| {
            !tray::same(old, rect) || now.duration_since(previous) >= Duration::from_millis(300)
        }) {
            self.refresh(now);
        }
        self.last_hover = Some((now, rect));
        self.arm_hover(rect);
    }

    fn arm_hover(&mut self, rect: RECT) {
        if self.state.can_adjust() && self.hover.arm(self.window, self.instance, rect) {
            self.timer(TIMER_HOVER, 65);
            #[cfg(feature = "desktop-test")]
            crate::diagnostics::note("hook-on", 0);
        }
    }

    fn refresh(&mut self, now: Instant) {
        if self.state.begin_refresh(now) {
            self.worker.probe(self.state.generation, false, false);
            self.render();
        }
    }

    fn still_hovering(&self) -> bool {
        self.state.can_adjust()
            && !self.menu
            && self
                .tray
                .hit_rect()
                .is_some_and(|rect| self.hover.validates(rect))
    }

    fn disarm(&mut self) {
        if self.hover.active() {
            self.hover.disarm();
            self.kill(TIMER_HOVER);
            #[cfg(feature = "desktop-test")]
            crate::diagnostics::note("hook-off", 0);
        }
        self.last_hover = None;
        self.wheel.clear();
    }

    fn scroll(&mut self, units: i16) {
        let now = Instant::now();
        if !self.still_hovering() {
            self.disarm();
            return;
        }
        let delta = self.wheel.delta(units);
        if delta == 0 {
            self.wheel
                .discard_outward_remainder(self.state.interaction_goal());
            return;
        }
        #[cfg(feature = "desktop-test")]
        let previous = self.state.display();
        if let Some(target) = self.state.step(delta, now) {
            self.worker.write(target);
        }
        self.wheel
            .discard_outward_remainder(self.state.interaction_goal());
        #[cfg(feature = "desktop-test")]
        if let Some(value) = self
            .state
            .display()
            .filter(|new| Some(*new) != previous || !self.ui.osd_visible())
        {
            crate::diagnostics::input(now, value, !self.ui.panel_visible());
        }
        self.render();
        self.schedule_confirmation(now);
        if !self.ui.panel_visible() {
            self.show_osd(now);
        }
    }

    fn slider(&mut self, value: u8) {
        let now = Instant::now();
        if let Some(target) = self.state.absolute(value, now) {
            self.worker.write(target);
        }
        self.render();
        self.schedule_confirmation(now);
    }

    fn toggle_panel(&mut self) {
        if self.ui.panel_visible() {
            self.ui.hide_panel();
            return;
        }
        let now = Instant::now();
        if self
            .skip_click_until
            .take()
            .is_some_and(|deadline| now < deadline)
        {
            return;
        }
        let Some(anchor) = self.tray.rect() else {
            return;
        };
        self.hide_osd();
        self.refresh(now);
        self.ui.show_panel(anchor, self.state.can_adjust());
    }

    fn device_events(&mut self) {
        let now = Instant::now();
        while let Ok(event) = self.events.try_recv() {
            let mut error = false;
            match event {
                Event::Probed(generation, result) if generation == self.state.generation => {
                    let initial = self.state.display().is_none();
                    let waiting = self.state.status == Status::Pending || self.ui.osd_visible();
                    self.detail = result.err().map(|fault| {
                        if initial && !fault.disconnected {
                            "亮度不可用，请检查 DDC/CI"
                        } else {
                            fault.message
                        }
                    });
                    if let Some(target) = self.state.refreshed(generation, result.ok(), now) {
                        self.worker.write(target);
                    }
                    error = result.is_err() && waiting;
                    if result.is_ok()
                        && !self.menu
                        && !self.hover.active()
                        && let Some((_, old)) = self.last_hover
                        && let Some(rect) =
                            self.tray.hit_rect().filter(|rect| tray::same(old, *rect))
                    {
                        self.arm_hover(rect);
                    }
                }
                Event::Written(target, result) => {
                    let failure = result.err();
                    if self.state.written(
                        target.stamp,
                        result.is_ok(),
                        failure.is_some_and(|f| f.disconnected),
                    ) {
                        self.detail = failure.map(|f| f.message);
                        error = result.is_err();
                    }
                }
                Event::Confirmed(target, result) => {
                    let failure = result.err();
                    if self.state.confirmed(
                        target,
                        result.ok(),
                        failure.is_some_and(|f| f.disconnected),
                        now,
                    ) {
                        self.detail = failure.map(|f| f.message);
                        error = result.is_err();
                    }
                }
                _ => {}
            }
            if !self.state.can_adjust() {
                self.disarm();
            }
            self.render();
            if error && !self.ui.panel_visible() {
                self.show_osd(now);
            }
        }
        self.schedule_confirmation(now);
    }

    fn render(&mut self) {
        let detail = match self.state.status {
            Status::Probing => "正在读取显示器亮度…",
            Status::Unavailable => self.detail.unwrap_or("亮度不可用，请检查 DDC/CI"),
            Status::Unconfirmed => self.detail.unwrap_or("未确认"),
            Status::WriteFailed => self.detail.unwrap_or("写入失败"),
            Status::Ready | Status::Pending => "",
        };
        let tooltip = if detail.is_empty() {
            "屏幕亮度"
        } else {
            detail
        };
        if tooltip != self.tooltip {
            self.tray.tooltip(tooltip);
            self.tooltip = tooltip;
        }
        self.ui.update(
            View {
                value: self.state.display(),
                status: self.state.status,
                detail,
            },
            self.state.can_adjust(),
        );
    }

    fn invalidate_device(&mut self) {
        self.state.invalidate();
        self.worker.invalidate(self.state.generation);
        self.disarm();
        self.hide_osd();
        self.ui.hide_panel();
        self.kill(TIMER_CONFIRM);
        self.kill(TIMER_TOPOLOGY);
        self.topology_at = None;
        self.detail = None;
        self.render();
    }

    fn topology(&mut self, resume: bool) {
        if self.suspended {
            return;
        }
        self.resume |= resume;
        if self.topology_at.is_none() {
            self.invalidate_device();
        }
        let now = Instant::now();
        let due = now + Duration::from_millis(240);
        self.topology_at = Some(due);
        self.deadline(TIMER_TOPOLOGY, due, now);
    }

    fn on_timer(&mut self, id: usize) -> Action {
        let now = Instant::now();
        #[cfg(feature = "desktop-test")]
        crate::diagnostics::note("timer", id as u32);
        match id {
            TIMER_HOVER => {
                if !self.still_hovering() {
                    self.disarm();
                }
            }
            TIMER_OSD => {
                if self.ui.osd_dragging() {
                    self.kill(id);
                } else if let Some(due) = self.osd_until.filter(|until| now < *until) {
                    self.deadline(TIMER_OSD, due, now);
                } else {
                    self.hide_osd();
                }
            }
            TIMER_CONFIRM => self.schedule_confirmation(now),
            TIMER_TOPOLOGY => {
                self.kill(id);
                if let Some(due) = self.topology_at {
                    if now < due {
                        self.deadline(id, due, now);
                    } else {
                        self.topology_at = None;
                        self.worker.probe(self.state.generation, true, self.resume);
                        self.resume = false;
                    }
                }
            }
            TIMER_SHELL => {
                self.kill(id);
                if !self.install_tray() {
                    self.shutdown();
                    return Action::ShellFailed;
                }
            }
            _ => {}
        }
        Action::None
    }

    fn schedule_confirmation(&mut self, now: Instant) {
        self.kill(TIMER_CONFIRM);
        if let Some(target) = self.state.confirm(now) {
            self.worker.confirm(target);
        } else if let Some(due) = self.state.confirmation_at() {
            self.deadline(TIMER_CONFIRM, due, now);
        }
    }

    fn show_osd(&mut self, now: Instant) {
        if self.ui.panel_visible() || self.menu || self.ui.osd_dragging() {
            return;
        }
        self.ui.show_osd();
        let due = now + OSD_TIME;
        self.osd_until = Some(due);
        self.deadline(TIMER_OSD, due, now);
    }

    fn hide_osd(&mut self) {
        if self.osd_until.take().is_some() {
            self.kill(TIMER_OSD);
            self.ui.hide_osd();
            #[cfg(feature = "desktop-test")]
            crate::diagnostics::note("osd-hide", 0);
        }
    }

    fn timer(&self, id: usize, delay: u32) {
        unsafe { SetTimer(self.window, id, delay, None) };
    }

    fn deadline(&self, id: usize, due: Instant, now: Instant) {
        self.timer(
            id,
            (due.saturating_duration_since(now)
                .as_nanos()
                .div_ceil(1_000_000) as u32)
                .max(10),
        );
    }

    fn kill(&self, id: usize) {
        unsafe { KillTimer(self.window, id) };
    }

    fn shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        self.disarm();
        self.tray.remove();
        self.hide_osd();
        self.ui.hide_panel();
        self.kill(TIMER_CONFIRM);
        self.kill(TIMER_TOPOLOGY);
        self.kill(TIMER_SHELL);
        self.worker.cancel();
        #[cfg(feature = "desktop-test")]
        crate::diagnostics::dump();
        unsafe { PostQuitMessage(0) };
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    callback(|| {
        #[cfg(feature = "desktop-test")]
        if message == crate::diagnostics::MSG_TRIAL {
            return APP.with_borrow(|app| {
                let Some(app) = app.as_ref() else { return 0 };
                crate::diagnostics::note("trial", w as u32);
                LRESULT::from(app.state.display().map_or(0, |value| value + 1))
                    | (LRESULT::from(app.hover.active()) << 8)
            });
        }
        if message == WM_QUERYENDSESSION {
            return 1;
        }
        let action = APP.with(|app| {
            app.try_borrow_mut()
                .map(|mut app| app.as_mut().map(|app| app.message(message, w, l)))
        });
        // Shell and User32 calls can dispatch sent messages while App is already borrowed.
        // Repost lifecycle notifications using only their scalar parameters.
        if action.is_err()
            && matches!(
                message,
                WM_CLOSE | WM_ENDSESSION | WM_DISPLAYCHANGE | WM_DEVICECHANGE | WM_POWERBROADCAST
            )
        {
            unsafe { PostMessageW(window, message, w, 0) };
            return LRESULT::from(message == WM_POWERBROADCAST);
        }
        let action = action.ok().flatten();
        match action {
            Some(Action::Menu) => popup(window),
            Some(Action::ShellFailed) => alert(window, "任务栏未能添加亮度图标，程序将退出。"),
            _ => {}
        }
        if message == WM_POWERBROADCAST && action.is_some() {
            1
        } else if message == WM_CLOSE && action.is_some() {
            0
        } else {
            unsafe { DefWindowProcW(window, message, w, l) }
        }
    })
}

fn popup(window: HWND) {
    #[cfg(not(feature = "desktop-test"))]
    let (flags, enabled) = autostart::menu_title(autostart::enabled());
    #[cfg(feature = "desktop-test")]
    let (flags, enabled) = autostart::menu_title(Ok(false));
    let menu = unsafe { CreatePopupMenu() };
    if !menu.is_null() {
        let mut point = POINT::default();
        unsafe {
            AppendMenuW(menu, flags, 1, wide("开机启动").as_ptr());
            AppendMenuW(menu, MF_STRING, 2, wide("退出").as_ptr());
            GetCursorPos(&mut point);
            SetForegroundWindow(window);
        }
        let picked = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                window,
                null_mut(),
            )
        };
        unsafe {
            DestroyMenu(menu);
            PostMessageW(window, WM_NULL, 0, 0);
        }
        match picked {
            1 => {
                #[cfg(not(feature = "desktop-test"))]
                if let Some(enabled) = enabled
                    && autostart::set(!enabled).is_err()
                {
                    alert(window, "无法更改开机启动，请检查当前账户权限。");
                }
                #[cfg(feature = "desktop-test")]
                let _ = enabled;
            }
            2 => {
                unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            }
            _ => {}
        }
    }
    APP.with_borrow_mut(|app| {
        if let Some(app) = app.as_mut() {
            app.menu = false;
        }
    });
}

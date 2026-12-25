use crate::{
    state::Reading,
    worker::{Fault, Monitor},
};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Devices::Display::{
        DestroyPhysicalMonitor, GetNumberOfPhysicalMonitorsFromHMONITOR,
        GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
        SetVCPFeature,
    },
    Foundation::{GetLastError, LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
    UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
};

const BRIGHTNESS: u8 = 0x10;
const UNAVAILABLE: Fault = Fault {
    disconnected: true,
    message: "亮度不可用，请检查 DDC/CI",
};

pub struct Physical(PHYSICAL_MONITOR);

impl Physical {
    pub fn open() -> Result<Self, Fault> {
        let mut primary: HMONITOR = null_mut();
        // EnumDisplayMonitors invokes the callback synchronously on this thread.
        let result = unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null_mut(),
                Some(find_primary),
                (&mut primary as *mut HMONITOR) as LPARAM,
            )
        };
        if result == 0 || primary.is_null() {
            return Err(UNAVAILABLE);
        }
        let mut count = 0;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(primary, &mut count) } == 0 {
            return Err(UNAVAILABLE);
        }
        if count != 1 {
            return Err(Fault {
                disconnected: true,
                message: "无法唯一确定主屏对应的物理显示器，已停用亮度调节",
            });
        }
        let mut monitor = Self(PHYSICAL_MONITOR::default());
        // The zero-initialized owner also releases a handle returned on partial failure.
        if unsafe { GetPhysicalMonitorsFromHMONITOR(primary, count, &mut monitor.0) } == 0
            || monitor.0.hPhysicalMonitor.is_null()
        {
            return Err(UNAVAILABLE);
        }
        Ok(monitor)
    }
}

unsafe extern "system" fn find_primary(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    context: LPARAM,
) -> i32 {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0
        && info.dwFlags & MONITORINFOF_PRIMARY != 0
    {
        // The caller owns this stack slot until enumeration returns.
        unsafe { *(context as *mut HMONITOR) = monitor };
    }
    1
}

fn fault(message: &'static str) -> Fault {
    let code = unsafe { GetLastError() };
    if matches!(code, 6 | 1167 | 0xc026_2581 | 0xc026_258d) {
        UNAVAILABLE
    } else {
        Fault {
            disconnected: false,
            message,
        }
    }
}

impl Monitor for Physical {
    fn read(&mut self) -> Result<Reading, Fault> {
        let (mut current, mut maximum) = (0, 0);
        if unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                self.0.hPhysicalMonitor,
                BRIGHTNESS,
                null_mut(),
                &mut current,
                &mut maximum,
            )
        } == 0
        {
            return Err(fault("未确认，请检查 DDC/CI"));
        }
        Reading::new(current, maximum).ok_or(UNAVAILABLE)
    }

    fn write(&mut self, raw: u32) -> Result<(), Fault> {
        if unsafe { SetVCPFeature(self.0.hPhysicalMonitor, BRIGHTNESS, raw) } == 0 {
            return Err(fault("写入失败，请检查 DDC/CI"));
        }
        Ok(())
    }
}

impl Drop for Physical {
    fn drop(&mut self) {
        if !self.0.hPhysicalMonitor.is_null() {
            unsafe { DestroyPhysicalMonitor(self.0.hPhysicalMonitor) };
        }
    }
}

#[cfg(not(feature = "desktop-test"))]
use crate::wide;
#[cfg(not(feature = "desktop-test"))]
use std::{io, os::windows::ffi::OsStrExt};
#[cfg(not(feature = "desktop-test"))]
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};

#[cfg(not(feature = "desktop-test"))]
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(not(feature = "desktop-test"))]
const VALUE: &str = "TrayBrightness";

#[cfg(not(feature = "desktop-test"))]
pub fn enabled() -> io::Result<bool> {
    let mut bytes = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(KEY).as_ptr(),
            wide(VALUE).as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    match status {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(not(feature = "desktop-test"))]
pub fn set(enabled: bool) -> io::Result<()> {
    let path = wide(KEY);
    let name = wide(VALUE);
    let status = if enabled {
        let exe = std::env::current_exe()?;
        let data: Vec<u16> = [u16::from(b'"')]
            .into_iter()
            .chain(exe.as_os_str().encode_wide())
            .chain([u16::from(b'"'), 0])
            .collect();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) }
    };
    if status == ERROR_SUCCESS || (!enabled && status == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub fn menu_title(enabled: std::io::Result<bool>) -> (u32, Option<bool>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MF_CHECKED, MF_GRAYED, MF_STRING};
    match enabled {
        Ok(true) => (MF_STRING | MF_CHECKED, Some(true)),
        Ok(false) => (MF_STRING, Some(false)),
        Err(_) => (MF_STRING | MF_GRAYED, None),
    }
}

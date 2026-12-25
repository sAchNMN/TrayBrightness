use crate::wide;
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "TrayBrightness";

pub enum Registration {
    Disabled,
    Current,
    Other,
    Missing,
}

pub fn registration() -> io::Result<Registration> {
    let key = wide(KEY);
    let name = wide(VALUE);
    let mut bytes = 0;
    let read = |data, bytes: &mut u32| unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            data,
            bytes,
        )
    };
    match read(null_mut(), &mut bytes) {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(Registration::Disabled),
        error => return Err(io::Error::from_raw_os_error(error as i32)),
    }
    // String values may lack a terminating NUL. Leave room for RegGetValueW to add it.
    let mut command = vec![0u16; (bytes as usize).div_ceil(2) + 1];
    bytes = (command.len() * 2) as u32;
    match read(command.as_mut_ptr().cast(), &mut bytes) {
        ERROR_SUCCESS => Ok(classify(&command, &std::env::current_exe()?)),
        ERROR_FILE_NOT_FOUND => Ok(Registration::Disabled),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn classify(command: &[u16], current: &Path) -> Registration {
    let command = command.split(|&unit| unit == 0).next().unwrap_or_default();
    let whitespace = |unit| matches!(unit, 9 | 32);
    let start = command
        .iter()
        .position(|&unit| !whitespace(unit))
        .unwrap_or(command.len());
    let command = &command[start..];
    let executable = if let Some(quoted) = command.strip_prefix(&[34]) {
        let Some(end) = quoted.iter().position(|&unit| unit == 34) else {
            return Registration::Missing;
        };
        &quoted[..end]
    } else {
        command
            .split(|&unit| whitespace(unit))
            .next()
            .unwrap_or_default()
    };
    let path = PathBuf::from(OsString::from_wide(executable));
    if !path.is_absolute() || !path.is_file() {
        Registration::Missing
    } else if path.as_os_str().eq_ignore_ascii_case(current.as_os_str())
        || path
            .canonicalize()
            .is_ok_and(|path| current.canonicalize().is_ok_and(|current| path == current))
    {
        Registration::Current
    } else {
        Registration::Other
    }
}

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
        if !matches!(registration()?, Registration::Current) {
            return Ok(());
        }
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) }
    };
    if status == ERROR_SUCCESS || (!enabled && status == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub fn menu_title(
    registration: std::io::Result<Registration>,
) -> (u32, &'static str, Option<bool>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MF_CHECKED, MF_GRAYED, MF_STRING};
    match registration {
        Ok(Registration::Current) => (MF_STRING | MF_CHECKED, "开机启动", Some(true)),
        Ok(Registration::Disabled) => (MF_STRING, "开机启动", Some(false)),
        Ok(Registration::Missing) => (MF_STRING, "开机启动（旧路径已失效）", Some(false)),
        Ok(Registration::Other) => (MF_STRING, "开机启动（指向其他位置）", Some(false)),
        Err(_) => (MF_STRING | MF_GRAYED, "开机启动", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_distinguishes_current_other_and_missing_paths() {
        let current = std::env::current_exe().unwrap();
        let command = format!("\"{}\" --option", current.display());
        assert!(matches!(
            classify(&wide(&command), &current),
            Registration::Current
        ));
        let other = format!("\"{}\\explorer.exe\"", std::env::var("WINDIR").unwrap());
        assert!(matches!(
            classify(&wide(&other), &current),
            Registration::Other
        ));
        let missing = format!("\"{}\\TrayBrightness-missing.exe\"", current.display());
        assert!(matches!(
            classify(&wide(&missing), &current),
            Registration::Missing
        ));
        assert!(matches!(
            classify(&wide("\"missing"), &current),
            Registration::Missing
        ));
    }
}

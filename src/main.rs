#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(non_snake_case)]

mod state;
mod worker;

#[cfg(all(windows, not(feature = "desktop-test")))]
mod autostart;
#[cfg(all(windows, not(feature = "desktop-test")))]
mod ddc;
#[cfg(all(windows, feature = "desktop-test"))]
mod diagnostics;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
use windows_app::*;

#[cfg(windows)]
fn main() {
    windows_app::run();
}

#[cfg(not(windows))]
fn main() {}

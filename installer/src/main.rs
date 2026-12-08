// SPDX-License-Identifier: GPL-3.0-only
//! The Vortex installer for Windows: one window that installs, updates or (as uninstall.exe,
//! built without a payload) removes Vortex for the current user.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod install;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> eframe::Result {
    ui::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Vortex installer is for Windows.");
}

//! Glowstarling in the notification area: runs the lighting engine with no console
//! window, and offers effect, brightness and lights-off from its menu.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The tray app is Windows only; use `glowstarling run`.");
}

#[cfg(windows)]
fn main() {
    app::main();
}

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod icon;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod window;

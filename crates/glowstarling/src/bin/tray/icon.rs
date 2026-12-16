//! The notification-area icon: drawing it, its tooltip and its notifications.

use glowstarling::engine::Status;
use glowstarling::log;
use std::sync::atomic::Ordering;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
    Shell_NotifyIconGetRect, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use crate::app::{App, WM_TRAY};


fn icon_data(app: &App) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = app.hwnd;
    nid.uID = 1;
    nid
}

pub(crate) fn tooltip(status: &Status, off: bool) -> String {
    let mut tip = String::from("Glowstarling: ");
    if let Some(p) = &status.problem {
        tip.push_str(p);
    } else if let Some(f) = status.failed_effects.first() {
        tip.push_str(&format!("{} stopped after an error (see Settings)", f.name));
    } else if !status.connected {
        tip.push_str("waiting for OpenRGB");
    } else if off {
        tip.push_str("lights off");
    } else {
        let effect = status.effects.first().map_or("starting", String::as_str);
        tip.push_str(&format!("{effect}, {} devices", status.devices));
        for g in &status.games {
            let name = glowstarling::games::info(g.id).map_or(g.id, |i| i.short_name);
            tip.push_str(&format!("\n{name}: {}", g.summary));
        }
    }
    tip.chars().take(127).collect()
}

pub(crate) fn add_icon(app: &mut App) {
    let mut nid = icon_data(app);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = app.icon_on;
    app.icon_tries += 1;
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
    if !ok {
        if app.icon_tries == 1 {
            log!("The taskbar isn't ready for the tray icon yet; trying again every second.");
        }
        return;
    }
    app.icon_added = true;
    app.shown = None;
    let id = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: app.hwnd,
        uID: 1,
        ..unsafe { std::mem::zeroed() }
    };
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    let found = unsafe { Shell_NotifyIconGetRect(&id, &mut rect) } == 0;
    if found {
        log!("Tray icon added at {},{} ({}x{}).", rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top);
    } else {
        log!("Tray icon added (in the hidden icons area).");
    }
    refresh_icon(app);
}

pub(crate) fn remove_icon(app: &App) {
    let nid = icon_data(app);
    unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

/// Updates the tooltip and icon when the engine's state changed.
pub(crate) fn refresh_icon(app: &mut App) {
    let off = app.control.lights_off.load(Ordering::Relaxed);
    let status = app.control.status();
    let tip = tooltip(&status, off);
    let dim = off || !status.connected;
    if app.shown.as_ref() == Some(&(tip.clone(), dim)) {
        return;
    }
    let mut nid = icon_data(app);
    nid.uFlags = NIF_ICON | NIF_TIP;
    nid.hIcon = if dim { app.icon_off } else { app.icon_on };
    for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *dst = src;
    }
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    app.shown = Some((tip, dim));
}

/// One notification per effect that stopped after an error; clicking it
/// opens the settings, which show what went wrong.
pub(crate) fn announce_failures(app: &mut App) {
    if !app.icon_added {
        return;
    }
    let failed = app.control.status().failed_effects;
    let new = failed.iter().find(|f| !app.failed_shown.contains(&f.id));
    if let Some(f) = new {
        balloon(app, "An effect stopped", &format!("{} stopped after an error. Click to see what went wrong.", f.name));
        app.balloon_opens_settings = true;
    }
    app.failed_shown = failed.into_iter().map(|f| f.id).collect();
}

pub(crate) fn balloon(app: &mut App, title: &str, text: &str) {
    app.balloon_opens_settings = false;
    let mut nid = icon_data(app);
    nid.uFlags = windows_sys::Win32::UI::Shell::NIF_INFO;
    nid.dwInfoFlags = windows_sys::Win32::UI::Shell::NIIF_INFO;
    let copy = |dst: &mut [u16], text: &str| {
        let room = dst.len() - 1;
        for (d, c) in dst.iter_mut().zip(text.encode_utf16().take(room)) {
            *d = c;
        }
    };
    copy(&mut nid.szInfoTitle, title);
    copy(&mut nid.szInfo, text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

/// Draws the tray icon: a color wheel, or a grey one when the lights are off.
pub(crate) fn make_icon(size: i32, color: bool) -> HICON {
    let n = size as usize;
    let mut pixels = vec![0u8; n * n * 4];
    let c = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 / 2.0 - 0.5;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let alpha = (radius - d + 0.5).clamp(0.0, 1.0);
            if alpha == 0.0 {
                continue;
            }
            let hue = (dy.atan2(dx) / std::f32::consts::TAU + 1.0).fract();
            let white = (1.0 - d / radius).powf(2.0) * 0.9;
            let [r, g, b] = if color { hsv(hue) } else { [0.55, 0.55, 0.55] };
            let mix = |v: f32| ((v + (1.0 - v) * white) * 255.0) as u8;
            let i = (y * n + x) * 4;
            pixels[i..i + 4].copy_from_slice(&[mix(b), mix(g), mix(r), (alpha * 255.0) as u8]);
        }
    }
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = std::ptr::null_mut();
        let color_bmp =
            CreateDIBSection(std::ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if !color_bmp.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
        }
        let mask = vec![0u8; n.div_ceil(16) * 2 * n];
        let mask_bmp = CreateBitmap(size, size, 1, 1, mask.as_ptr().cast());
        let icon_info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask_bmp, hbmColor: color_bmp };
        let icon = CreateIconIndirect(&icon_info);
        DeleteObject(color_bmp);
        DeleteObject(mask_bmp);
        icon
    }
}

fn hsv(h: f32) -> [f32; 3] {
    let k = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        1.0 - (k.min(4.0 - k).clamp(0.0, 1.0))
    };
    [k(5.0), k(3.0), k(1.0)]
}

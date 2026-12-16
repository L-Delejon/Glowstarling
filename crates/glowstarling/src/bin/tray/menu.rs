//! The tray menu (right click) and the commands it and the icon run.

use glowstarling::config::Config;
use glowstarling::system::{self, wide};
use glowstarling::settings::Server;
use glowstarling::{config_edit, effects, install, log};
use std::sync::atomic::Ordering;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use crate::app::{message, with_app};
use crate::icon::{refresh_icon, tooltip};
use crate::update::{can_update_itself, start_update};

use crate::window;

const ID_OFF: usize = 2;
const ID_AUTOSTART: usize = 3;
const ID_CONFIG: usize = 4;
const ID_EFFECTS_DIR: usize = 5;
const ID_LOG: usize = 6;
const ID_QUIT: usize = 7;
pub(crate) const ID_SETTINGS: usize = 8;
const ID_AWAY: usize = 9;
const ID_START_OPENRGB: usize = 10;
pub(crate) const ID_UPDATE: usize = 11;
const ID_CHECK_UPDATES: usize = 12;
const ID_AUTO_UPDATE: usize = 13;
const ID_KEYBOARD_SCREEN: usize = 14;
const ID_EFFECT: usize = 100;
const ID_BRIGHTNESS: usize = 200;
/// The main settings, then each profile.
const ID_PROFILE: usize = 300;

const BRIGHTNESS_STEPS: [u32; 6] = [100, 75, 50, 35, 20, 10];

fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
    unsafe { AppendMenuW(menu, flags, id, wide(text).as_ptr()) };
}

fn checked(on: bool) -> u32 {
    if on { MF_CHECKED } else { MF_UNCHECKED }
}

pub(crate) fn show_menu(hwnd: HWND) {
    // Collect what the menu shows first: the menu's own message loop below
    // runs the timer, which needs the app state.
    let Some((cfg, off, status, effects_dir)) = with_app(|app| {
        (
            Config::load(&app.config_path).unwrap_or_default(),
            app.control.lights_off.load(Ordering::Relaxed),
            app.control.status(),
            app.effects_dir.clone(),
        )
    }) else {
        return;
    };
    let (choice, effect_ids) = {
        unsafe {
            let menu = CreatePopupMenu();
            append(menu, MF_STRING | MF_GRAYED, 0, &tooltip(&status, off).replace('\n', " | "));
            append(menu, MF_SEPARATOR, 0, "");
            append(menu, MF_STRING, ID_SETTINGS, "Settings and layout...");
            SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);

            let effects_menu = CreatePopupMenu();
            let mut ids = Vec::new();
            for (i, src) in effects::available(&effects_dir).into_iter().enumerate() {
                let name = effects::Effect::load(&src, &toml::Table::new()).map_or(src.id.clone(), |fx| fx.name);
                append(effects_menu, MF_STRING | checked(src.id == cfg.effect.name), ID_EFFECT + i, &name);
                ids.push(src.id);
            }
            AppendMenuW(menu, MF_POPUP, effects_menu as usize, wide("Effect").as_ptr());

            let brightness_menu = CreatePopupMenu();
            let current = (cfg.brightness * 100.0).round() as u32;
            for (i, step) in BRIGHTNESS_STEPS.iter().enumerate() {
                append(brightness_menu, MF_STRING | checked(*step == current), ID_BRIGHTNESS + i, &format!("{step}%"));
            }
            AppendMenuW(menu, MF_POPUP, brightness_menu as usize, wide("Brightness").as_ptr());

            if !cfg.profiles.is_empty() {
                let profiles_menu = CreatePopupMenu();
                let active = cfg.profile().map(|p| p.name.as_str());
                append(profiles_menu, MF_STRING | checked(active.is_none()), ID_PROFILE, "Main settings");
                for (i, p) in cfg.profiles.iter().enumerate() {
                    append(profiles_menu, MF_STRING | checked(active == Some(&p.name)), ID_PROFILE + 1 + i, &p.name);
                }
                AppendMenuW(menu, MF_POPUP, profiles_menu as usize, wide("Profile").as_ptr());
            }
            append(menu, MF_STRING | checked(off), ID_OFF, "Lights off");
            append(menu, MF_STRING | checked(cfg.off_while_away), ID_AWAY, "Lights off while locked or asleep");
            append(menu, MF_SEPARATOR, 0, "");

            let autostart = system::autostart_command().is_some_and(|c| c.to_lowercase().contains("glowstarling-tray"));
            append(menu, MF_STRING | checked(autostart), ID_AUTOSTART, "Start with Windows");
            append(menu, MF_STRING | checked(cfg.start_openrgb), ID_START_OPENRGB, "Start OpenRGB when needed");
            append(menu, MF_STRING | checked(cfg.keyboard_screen), ID_KEYBOARD_SCREEN, "Song or effect on keyboard screen");
            append(menu, MF_STRING, ID_CONFIG, "Edit settings file");
            append(menu, MF_STRING, ID_EFFECTS_DIR, "Open my effects folder");
            append(menu, MF_STRING, ID_LOG, "Open log");
            append(menu, MF_SEPARATOR, 0, "");

            let update = with_app(|app| {
                let u = app.update.lock().unwrap_or_else(|e| e.into_inner()).clone();
                u.map(|u| (u, app.updating.load(std::sync::atomic::Ordering::SeqCst)))
            })
            .flatten();
            if let Some((u, updating)) = update {
                if updating {
                    append(menu, MF_STRING | MF_GRAYED, ID_UPDATE, &format!("Updating to Glowstarling {}...", u.version));
                } else if can_update_itself(&u) {
                    append(menu, MF_STRING, ID_UPDATE, &format!("Update to Glowstarling {}", u.version));
                } else {
                    append(menu, MF_STRING, ID_UPDATE, &format!("Get Glowstarling {}...", u.version));
                }
                append(menu, MF_SEPARATOR, 0, "");
            }
            append(menu, MF_STRING | checked(cfg.check_for_updates), ID_CHECK_UPDATES, "Check for updates");
            let grayed = if cfg.check_for_updates { 0 } else { MF_GRAYED };
            append(menu, MF_STRING | grayed | checked(cfg.auto_update), ID_AUTO_UPDATE, "Install updates automatically");
            append(menu, MF_SEPARATOR, 0, "");
            append(menu, MF_STRING, ID_QUIT, "Quit Glowstarling");

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            // Without this the menu doesn't close when you click elsewhere.
            SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            (choice, ids)
        }
    };
    let profile_names = cfg.profiles.iter().map(|p| p.name.clone()).collect();
    with_app(|app| {
        app.menu_effects = effect_ids;
        app.menu_profiles = profile_names;
    });
    if choice != 0 {
        run_command(hwnd, choice);
    }
}

pub(crate) fn run_command(hwnd: HWND, id: usize) {
    let Some((config_path, effects_dir, log_path, effect, profile)) = with_app(|app| {
        (
            app.config_path.clone(),
            app.effects_dir.clone(),
            app.log_path.clone(),
            id.checked_sub(ID_EFFECT).and_then(|i| app.menu_effects.get(i).cloned()),
            // Some(None): the main settings.
            id.checked_sub(ID_PROFILE)
                .filter(|&i| i <= app.menu_profiles.len())
                .map(|i| i.checked_sub(1).and_then(|i| app.menu_profiles.get(i).cloned())),
        )
    }) else {
        return;
    };
    let result = match id {
        ID_QUIT => {
            unsafe { DestroyWindow(hwnd) };
            Ok(())
        }
        ID_OFF => {
            with_app(|app| {
                let off = !app.control.lights_off.load(Ordering::Relaxed);
                app.control.lights_off.store(off, Ordering::Relaxed);
                log!("Lights {}.", if off { "off" } else { "on" });
            });
            Ok(())
        }
        ID_AUTOSTART => {
            let on = system::autostart_command().is_some_and(|c| c.to_lowercase().contains("glowstarling-tray"));
            let exe = std::env::current_exe().ok();
            system::set_autostart(if on { None } else { exe.as_deref() })
        }
        ID_SETTINGS => open_settings(),
        ID_UPDATE => {
            let page = with_app(|app| {
                let u = app.update.lock().unwrap_or_else(|e| e.into_inner()).clone();
                match u {
                    Some(u) if can_update_itself(&u) => {
                        start_update(app, u);
                        None
                    }
                    // Busy updating: nothing more to do.
                    Some(_) if app.updating.load(std::sync::atomic::Ordering::SeqCst) => None,
                    Some(u) => Some(u.page),
                    // Clicked "updated": what's new in this version.
                    None => Some(format!("{}/tag/v{}", glowstarling::update::RELEASES_PAGE, install::VERSION)),
                }
            })
            .flatten();
            if let Some(page) = page {
                system::open_url(&page);
            }
            Ok(())
        }
        ID_CHECK_UPDATES => {
            let on = Config::load(&config_path).map(|c| c.check_for_updates).unwrap_or(true);
            config_edit::set_flag(&config_path, "check_for_updates", !on)
        }
        ID_AUTO_UPDATE => {
            let on = Config::load(&config_path).map(|c| c.auto_update).unwrap_or(true);
            config_edit::set_flag(&config_path, "auto_update", !on)
        }
        ID_KEYBOARD_SCREEN => {
            let on = Config::load(&config_path).map(|c| c.keyboard_screen).unwrap_or(true);
            config_edit::set_flag(&config_path, "keyboard_screen", !on)
        }
        ID_START_OPENRGB => {
            let on = Config::load(&config_path).map(|c| c.start_openrgb).unwrap_or(true);
            config_edit::set_flag(&config_path, "start_openrgb", !on)
        }
        ID_AWAY => {
            let on = Config::load(&config_path).map(|c| c.off_while_away).unwrap_or(true);
            config_edit::set_flag(&config_path, "off_while_away", !on)
        }
        ID_CONFIG => {
            system::open(&config_path);
            Ok(())
        }
        ID_EFFECTS_DIR => {
            let _ = std::fs::create_dir_all(&effects_dir);
            system::open(&effects_dir);
            Ok(())
        }
        ID_LOG => {
            system::open(&log_path);
            Ok(())
        }
        _ if profile.is_some() => {
            let name = profile.flatten();
            with_app(|app| app.control.lights_off.store(false, Ordering::Relaxed));
            log!("Profile: {}.", name.as_deref().unwrap_or("main settings"));
            config_edit::use_profile(&config_path, name.as_deref())
        }
        _ if (ID_BRIGHTNESS..ID_BRIGHTNESS + BRIGHTNESS_STEPS.len()).contains(&id) => {
            config_edit::set_brightness(&config_path, BRIGHTNESS_STEPS[id - ID_BRIGHTNESS] as f32 / 100.0)
        }
        _ => match effect {
            Some(name) => {
                // Picking an effect also turns the lights back on.
                with_app(|app| app.control.lights_off.store(false, Ordering::Relaxed));
                config_edit::set_effect(&config_path, &name)
            }
            None => Ok(()),
        },
    };
    if let Err(e) = result {
        log!("Menu action failed: {e:#}");
        message(&format!("{e:#}"));
    }
    with_app(refresh_icon);
}

/// Opens the settings window, starting the settings server the first time.
/// Without WebView2 (it comes with Windows 11), the page opens in the browser instead.
fn open_settings() -> anyhow::Result<()> {
    let url = with_app(|app| -> anyhow::Result<String> {
        if app.settings.is_none() {
            app.settings =
                Some(Server::start(app.control.clone(), app.config_path.clone(), app.effects_dir.clone())?);
        }
        Ok(app.settings.as_ref().map(Server::url).unwrap_or_default())
    })
    .unwrap_or_else(|| Ok(String::new()))?;
    if url.is_empty() {
        return Ok(());
    }
    // Outside with_app: creating the web view runs a message loop.
    if let Err(e) = window::show(&url) {
        log!("The settings window could not open ({e:#}); using the browser.");
        system::open_url(&url);
    }
    Ok(())
}

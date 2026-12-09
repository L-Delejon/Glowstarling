//! Glowstarling in the notification area: runs the lighting engine with no console
//! window, and offers effect, brightness and lights-off from its menu.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The tray app is Windows only; use `glowstarling run`.");
}

#[cfg(windows)]
fn main() {
    tray::main();
}

#[cfg(windows)]
mod tray {
    use glowstarling::config::{self, Config};
    use glowstarling::engine::{self, Control, Status};
    use glowstarling::system::{self, InstanceLock, wide};
    use glowstarling::settings::Server;
    use glowstarling::{config_edit, effects, install, log};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::thread::JoinHandle;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
        Shell_NotifyIconGetRect, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    /// Sent by a second copy of the tray app: open the settings page.
    const WM_OPEN_SETTINGS: u32 = WM_APP + 2;
    const CLASS_NAME: &str = install::TRAY_WINDOW_CLASS;
    const TIMER_STATUS: usize = 1;

    const ID_OFF: usize = 2;
    const ID_AUTOSTART: usize = 3;
    const ID_CONFIG: usize = 4;
    const ID_EFFECTS_DIR: usize = 5;
    const ID_LOG: usize = 6;
    const ID_QUIT: usize = 7;
    const ID_SETTINGS: usize = 8;
    const ID_AWAY: usize = 9;
    const ID_START_OPENRGB: usize = 10;
    const ID_UPDATE: usize = 11;
    const ID_CHECK_UPDATES: usize = 12;
    /// Windows' message when the notification balloon is clicked.
    const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
    const ID_EFFECT: usize = 100;
    const ID_BRIGHTNESS: usize = 200;
    /// The main settings, then each profile.
    const ID_PROFILE: usize = 300;

    const BRIGHTNESS_STEPS: [u32; 6] = [100, 75, 50, 35, 20, 10];

    struct App {
        hwnd: HWND,
        control: Arc<Control>,
        config_path: PathBuf,
        effects_dir: PathBuf,
        log_path: PathBuf,
        engine: Option<JoinHandle<()>>,
        icon_on: HICON,
        icon_off: HICON,
        shown: Option<(String, bool)>,
        taskbar_created: u32,
        /// Effect ids in the order the menu shows them.
        menu_effects: Vec<String>,
        /// Profile names in the order the menu shows them.
        menu_profiles: Vec<String>,
        /// Started the first time you open the settings.
        settings: Option<Server>,
        /// Windows accepted the icon; until then the timer keeps trying
        /// (at sign-in the taskbar may not be ready yet).
        icon_added: bool,
        icon_tries: u32,
        /// Seconds without OpenRGB since the tray started; OpenRGB is started
        /// once, after a few.
        waiting_for_openrgb: u32,
        /// A newer release, found by the update checker.
        update: Arc<std::sync::Mutex<Option<glowstarling::update::Update>>>,
        /// The version the balloon was last shown for.
        update_shown: Option<String>,
    }

    thread_local! {
        static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    }

    /// Runs `f` with the app state. Never call anything that runs a message loop
    /// (menus, message boxes) inside `f`: the messages it dispatches need the state too.
    /// If the state is busy anyway, `f` is skipped instead of crashing.
    fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
        APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
    }

    pub fn main() {
        system::make_dpi_aware();
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--uninstall") {
            uninstall(args.iter().any(|a| a == "--quiet"));
            return;
        }
        let Some(_lock) = InstanceLock::acquire() else {
            // Starting Glowstarling again (from the Start menu, say) opens the running one's settings.
            let hwnd = unsafe { FindWindowW(wide(CLASS_NAME).as_ptr(), std::ptr::null()) };
            if hwnd.is_null() {
                message("Glowstarling is already running in a command window. Close it first.");
            } else {
                unsafe { PostMessageW(hwnd, WM_OPEN_SETTINGS, 0, 0) };
            }
            return;
        };
        let moved = config::move_old_app_dir();
        let log_path = config::app_dir().join("glowstarling.log");
        let _ = log::to_file(&log_path);
        log!("Glowstarling tray started.");
        if let Some(m) = moved {
            log!("{m}");
        }

        let control = Arc::new(Control::default());
        let config_path = config::default_config_path();
        let effects_dir = config::user_effects_dir();
        let engine = {
            let (control, config_path, effects_dir) = (control.clone(), config_path.clone(), effects_dir.clone());
            std::thread::Builder::new()
                .name("engine".into())
                .spawn(move || {
                    if let Err(e) = engine::run(config_path, effects_dir, &control) {
                        log!("The lighting engine stopped: {e:#}");
                        control.status.lock().unwrap_or_else(|e| e.into_inner()).problem = Some(format!("{e:#}"));
                    }
                })
                .ok()
        };

        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = wide(CLASS_NAME);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            // A hidden top-level window (not message-only) so Explorer's
            // "TaskbarCreated" broadcast reaches us after it restarts.
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("Glowstarling").as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                message("Glowstarling could not create its tray icon.");
                return;
            }
            let size = GetSystemMetrics(SM_CXSMICON).max(16);
            APP.with(|a| {
                *a.borrow_mut() = Some(App {
                    hwnd,
                    control,
                    config_path,
                    effects_dir,
                    log_path,
                    engine,
                    icon_on: make_icon(size, true),
                    icon_off: make_icon(size, false),
                    shown: None,
                    taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                    menu_effects: Vec::new(),
                    menu_profiles: Vec::new(),
                    settings: None,
                    icon_added: false,
                    icon_tries: 0,
                    waiting_for_openrgb: 0,
                    update: start_update_checks(config::default_config_path()),
                    update_shown: None,
                })
            });
            with_app(add_icon);
            SetTimer(hwnd, TIMER_STATUS, 1000, None);
            // Tells us when the PC is locked and unlocked.
            windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
                hwnd,
                windows_sys::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
            );

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        shut_down();
    }

    fn shut_down() {
        let app = APP.with(|a| a.borrow_mut().take());
        if let Some(mut app) = app {
            app.control.quit.store(true, Ordering::Relaxed);
            remove_icon(&app);
            if let Some(engine) = app.engine.take() {
                let _ = engine.join();
            }
            unsafe {
                DestroyIcon(app.icon_on);
                DestroyIcon(app.icon_off);
            }
        }
        log!("Glowstarling tray closed.");
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_OPEN_SETTINGS => {
                run_command(hwnd, ID_SETTINGS);
                0
            }
            WM_TRAY => {
                let event = (lparam as u32) & 0xFFFF;
                if event == NIN_BALLOONUSERCLICK {
                    run_command(hwnd, ID_UPDATE);
                } else if event == WM_RBUTTONUP {
                    show_menu(hwnd);
                } else if event == WM_LBUTTONUP {
                    run_command(hwnd, ID_SETTINGS);
                }
                0
            }
            WM_TIMER if wparam == TIMER_STATUS => {
                let start = with_app(|app| {
                    if !app.icon_added && app.icon_tries < 120 {
                        add_icon(app);
                    }
                    refresh_icon(app);
                    announce_update(app);
                    if app.control.status().connected {
                        app.waiting_for_openrgb = u32::MAX; // connected once: never start it ourselves
                    } else {
                        app.waiting_for_openrgb = app.waiting_for_openrgb.saturating_add(1);
                    }
                    (app.waiting_for_openrgb == OPENRGB_AFTER).then(|| app.config_path.clone())
                })
                .flatten();
                // Outside with_app: Windows' question runs a message loop.
                if let Some(config_path) = start {
                    start_openrgb_if_needed(&config_path);
                }
                0
            }
            WM_POWERBROADCAST => {
                if wparam as u32 == PBT_APMSUSPEND {
                    going_to_sleep();
                } else if wparam as u32 == PBT_APMRESUMEAUTOMATIC {
                    // Devices may have reset while asleep: set them up again.
                    log!("Windows woke up; setting the lights up again.");
                    with_app(|app| {
                        app.control.asleep.store(false, Ordering::Relaxed);
                        app.control.rebuild.store(true, Ordering::Relaxed);
                    });
                }
                1
            }
            WM_WTSSESSION_CHANGE => {
                let locked = match wparam as u32 {
                    WTS_SESSION_LOCK => Some(true),
                    WTS_SESSION_UNLOCK => Some(false),
                    _ => None,
                };
                if let Some(locked) = locked {
                    log!("PC {}.", if locked { "locked" } else { "unlocked" });
                    with_app(|app| app.control.locked.store(locked, Ordering::Relaxed));
                }
                0
            }
            WM_ENDSESSION if wparam != 0 => {
                with_app(|app| app.control.quit.store(true, Ordering::Relaxed));
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => {
                if with_app(|app| msg == app.taskbar_created && msg != 0) == Some(true) {
                    with_app(|app| {
                        app.icon_added = false;
                        app.icon_tries = 0;
                        add_icon(app);
                    });
                    return 0;
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
    }

    /// Windows is about to sleep: turn the lights off first if the config says so,
    /// waiting up to a second and a half for the engine to send black.
    fn going_to_sleep() {
        let Some((control, away)) =
            with_app(|app| (app.control.clone(), Config::load(&app.config_path).unwrap_or_default().off_while_away))
        else {
            return;
        };
        control.asleep.store(true, Ordering::Relaxed);
        if !away {
            return;
        }
        log!("Windows is going to sleep; turning the lights off.");
        control.dark.store(false, Ordering::Relaxed);
        let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        while !control.dark.load(Ordering::Relaxed) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Checks for a newer release now and then once a day, on a thread of its own.
    fn start_update_checks(config_path: PathBuf) -> Arc<std::sync::Mutex<Option<glowstarling::update::Update>>> {
        let found = Arc::new(std::sync::Mutex::new(None));
        let out = found.clone();
        let _ = std::thread::Builder::new().name("updates".into()).spawn(move || {
            // Give sign-in a moment: the network may not be up yet.
            std::thread::sleep(std::time::Duration::from_secs(30));
            loop {
                if Config::load(&config_path).map(|c| c.check_for_updates).unwrap_or(true) {
                    match glowstarling::update::check(install::VERSION) {
                        Ok(Some(u)) => {
                            log!("Glowstarling {} is out (you have {}).", u.version, install::VERSION);
                            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(u);
                        }
                        Ok(None) => {}
                        Err(e) => log!("Update check: {e:#}"),
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(24 * 60 * 60));
            }
        });
        found
    }

    /// Shows a notification once per new version.
    fn announce_update(app: &mut App) {
        let Some(u) = app.update.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
        if app.update_shown.as_deref() == Some(&u.version) || !app.icon_added {
            return;
        }
        app.update_shown = Some(u.version.clone());
        let mut nid = icon_data(app);
        nid.uFlags = windows_sys::Win32::UI::Shell::NIF_INFO;
        nid.dwInfoFlags = windows_sys::Win32::UI::Shell::NIIF_INFO;
        let copy = |dst: &mut [u16], text: &str| {
            let room = dst.len() - 1;
            for (d, c) in dst.iter_mut().zip(text.encode_utf16().take(room)) {
                *d = c;
            }
        };
        copy(&mut nid.szInfoTitle, &format!("Glowstarling {} is out", u.version));
        copy(&mut nid.szInfo, "Click here to see what's new and download the setup.");
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// Seconds without OpenRGB before starting it.
    const OPENRGB_AFTER: u32 = 4;

    fn start_openrgb_if_needed(config_path: &std::path::Path) {
        let cfg = Config::load(config_path).unwrap_or_default();
        if !cfg.start_openrgb || system::is_running("OpenRGB.exe") {
            return;
        }
        match system::find_openrgb(cfg.openrgb_exe.as_deref()) {
            Some(exe) => {
                log!("OpenRGB isn't running; starting {}.", exe.display());
                if let Err(e) = system::start_openrgb(&exe) {
                    log!("{e:#}");
                }
            }
            None => log!(
                "OpenRGB isn't running and isn't in the usual place; start it yourself, or set openrgb_exe in the config."
            ),
        }
    }

    fn icon_data(app: &App) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = app.hwnd;
        nid.uID = 1;
        nid
    }

    fn tooltip(status: &Status, off: bool) -> String {
        let mut tip = String::from("Glowstarling: ");
        if let Some(p) = &status.problem {
            tip.push_str(p);
        } else if !status.connected {
            tip.push_str("waiting for OpenRGB");
        } else if off {
            tip.push_str("lights off");
        } else {
            let effect = status.effects.first().map_or("starting", String::as_str);
            tip.push_str(&format!("{effect}, {} devices", status.devices));
            if let Some(w) = &status.wow {
                tip.push_str(&format!("\nWoW: {w}"));
            }
        }
        tip.chars().take(127).collect()
    }

    fn add_icon(app: &mut App) {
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

    fn remove_icon(app: &App) {
        let nid = icon_data(app);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }

    /// Updates the tooltip and icon when the engine's state changed.
    fn refresh_icon(app: &mut App) {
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

    fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
        unsafe { AppendMenuW(menu, flags, id, wide(text).as_ptr()) };
    }

    fn checked(on: bool) -> u32 {
        if on { MF_CHECKED } else { MF_UNCHECKED }
    }

    fn show_menu(hwnd: HWND) {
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
                append(menu, MF_STRING, ID_CONFIG, "Edit settings file");
                append(menu, MF_STRING, ID_EFFECTS_DIR, "Open my effects folder");
                append(menu, MF_STRING, ID_LOG, "Open log");
                append(menu, MF_SEPARATOR, 0, "");

                if let Some(u) = with_app(|app| app.update.lock().unwrap_or_else(|e| e.into_inner()).clone()).flatten() {
                    append(menu, MF_STRING, ID_UPDATE, &format!("Get Glowstarling {}...", u.version));
                    append(menu, MF_SEPARATOR, 0, "");
                }
                append(menu, MF_STRING | checked(cfg.check_for_updates), ID_CHECK_UPDATES, "Check for updates");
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

    fn run_command(hwnd: HWND, id: usize) {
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
                let page = with_app(|app| app.update.lock().unwrap_or_else(|e| e.into_inner()).clone())
                    .flatten()
                    .map_or(glowstarling::update::RELEASES_PAGE.to_string(), |u| u.page);
                system::open_url(&page);
                Ok(())
            }
            ID_CHECK_UPDATES => {
                let on = Config::load(&config_path).map(|c| c.check_for_updates).unwrap_or(true);
                config_edit::set_flag(&config_path, "check_for_updates", !on)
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

    /// Opens the settings page in the browser, starting its server the first time.
    fn open_settings() -> anyhow::Result<()> {
        let url = with_app(|app| -> anyhow::Result<String> {
            if app.settings.is_none() {
                app.settings =
                    Some(Server::start(app.control.clone(), app.config_path.clone(), app.effects_dir.clone())?);
            }
            Ok(app.settings.as_ref().map(Server::url).unwrap_or_default())
        })
        .unwrap_or_else(|| Ok(String::new()))?;
        if !url.is_empty() {
            system::open_url(&url);
        }
        Ok(())
    }

    /// Removes Glowstarling (Installed apps runs this). `quiet`: no questions,
    /// and settings are kept.
    fn uninstall(quiet: bool) {
        let ask = |text: &str, flags: u32| unsafe {
            MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Remove Glowstarling").as_ptr(), flags)
        };
        if !quiet
            && ask(
                "Remove Glowstarling from this PC?

Your lights go back to OpenRGB, which stays installed.",
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        let delete_settings = !quiet
            && ask(
                &format!(
                    "Also delete your Glowstarling settings and your own effects?

{}

Choose No to keep them for                      a later install.",
                    config::app_dir().display()
                ),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDYES;
        match install::uninstall(delete_settings) {
            Ok(()) if !quiet => {
                ask("Glowstarling is removed.", MB_OK | MB_ICONINFORMATION);
            }
            Ok(()) => {}
            Err(e) if !quiet => {
                ask(&format!("Glowstarling could not be removed completely:

{e:#}"), MB_OK | MB_ICONWARNING);
            }
            Err(_) => std::process::exit(1),
        }
    }

    fn message(text: &str) {
        unsafe {
            MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Glowstarling").as_ptr(), MB_OK | MB_ICONINFORMATION)
        };
    }

    /// Draws the tray icon: a color wheel, or a grey one when the lights are off.
    fn make_icon(size: i32, color: bool) -> HICON {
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
}

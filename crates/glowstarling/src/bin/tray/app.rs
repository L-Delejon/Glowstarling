//! The tray app itself: its state, its hidden window and what Windows tells it
//! (clicks on the icon, the timer, sleep, lock, sign-out).

use glowstarling::config::{self, Config};
use glowstarling::engine::{self, Control};
use glowstarling::system::{self, InstanceLock, wide};
use glowstarling::settings::Server;
use glowstarling::{install, log};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use crate::icon::{add_icon, announce_failures, make_icon, refresh_icon, remove_icon};
use crate::menu::{ID_SETTINGS, ID_UPDATE, run_command, show_menu};
use crate::update::{announce_update, start_update_checks};


pub(crate) const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of the tray app: open the settings page.
const WM_OPEN_SETTINGS: u32 = WM_APP + 2;
const CLASS_NAME: &str = install::TRAY_WINDOW_CLASS;
const TIMER_STATUS: usize = 1;

/// Windows' message when the notification balloon is clicked.
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

pub(crate) struct App {
    pub(crate) hwnd: HWND,
    pub(crate) control: Arc<Control>,
    pub(crate) config_path: PathBuf,
    pub(crate) effects_dir: PathBuf,
    pub(crate) log_path: PathBuf,
    pub(crate) engine: Option<JoinHandle<()>>,
    pub(crate) icon_on: HICON,
    pub(crate) icon_off: HICON,
    pub(crate) shown: Option<(String, bool)>,
    pub(crate) taskbar_created: u32,
    /// Effect ids in the order the menu shows them.
    pub(crate) menu_effects: Vec<String>,
    /// Profile names in the order the menu shows them.
    pub(crate) menu_profiles: Vec<String>,
    /// Started the first time you open the settings.
    pub(crate) settings: Option<Server>,
    /// Windows accepted the icon; until then the timer keeps trying
    /// (at sign-in the taskbar may not be ready yet).
    pub(crate) icon_added: bool,
    pub(crate) icon_tries: u32,
    /// Seconds without OpenRGB since the tray started; OpenRGB is started
    /// once, after a few.
    pub(crate) waiting_for_openrgb: u32,
    /// A newer release, found by the update checker.
    pub(crate) update: Arc<std::sync::Mutex<Option<glowstarling::update::Update>>>,
    /// The version the balloon was last shown for.
    pub(crate) update_shown: Option<String>,
    /// The version an automatic update was last considered for.
    pub(crate) auto_tried: Option<String>,
    /// An update is being downloaded or installed.
    pub(crate) updating: Arc<std::sync::atomic::AtomicBool>,
    /// A notification to show (title, text), from the updater.
    pub(crate) update_note: Arc<std::sync::Mutex<Option<(String, String)>>>,
    /// Effects already announced as stopped after an error.
    pub(crate) failed_shown: Vec<String>,
    /// The last notification was about a stopped effect: clicking it opens
    /// the settings instead of updating.
    pub(crate) balloon_opens_settings: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state. Never call anything that runs a message loop
/// (menus, message boxes) inside `f`: the messages it dispatches need the state too.
/// If the state is busy anyway, `f` is skipped instead of crashing.
pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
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
    // Started by the installer after updating itself.
    let just_updated = args.iter().any(|a| a == "--updated");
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
    {
        let (control, config_path) = (control.clone(), config_path.clone());
        let _ = std::thread::Builder::new()
            .name("keyboard screen".into())
            .spawn(move || glowstarling::keyboard_screen::run(control, config_path));
    }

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
                auto_tried: None,
                failed_shown: Vec::new(),
                balloon_opens_settings: false,
                updating: Arc::default(),
                update_note: Arc::new(std::sync::Mutex::new(just_updated.then(|| {
                    (
                        format!("Glowstarling updated to {}", install::VERSION),
                        "Your settings and effects are as you left them. Click to see what's new.".to_string(),
                    )
                }))),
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
                let settings = with_app(|app| app.balloon_opens_settings).unwrap_or(false);
                run_command(hwnd, if settings { ID_SETTINGS } else { ID_UPDATE });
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
                announce_failures(app);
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

pub(crate) fn message(text: &str) {
    unsafe {
        MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Glowstarling").as_ptr(), MB_OK | MB_ICONINFORMATION)
    };
}

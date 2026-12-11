//! Installing and removing Glowstarling for the current user. Used by the setup
//! program, `glowstarling-tray --uninstall` and `glowstarling install-addon`.
//!
//! Everything goes into the user's own folders and registry, so no
//! administrator rights are needed:
//! - programs in `%LOCALAPPDATA%\Programs\Glowstarling`
//! - a Start menu entry, start with Windows, and an entry in Installed apps
//! - the WoW addon in WoW Forever's AddOns folder, if WoW is installed
//!
//! Settings stay in `%APPDATA%\Glowstarling` (see `config`).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CLI_EXE: &str = "glowstarling.exe";
pub const TRAY_EXE: &str = "glowstarling-tray.exe";
/// The tray app's hidden window class, used to ask a running copy to close.
pub const TRAY_WINDOW_CLASS: &str = "GlowstarlingTray";
/// The same window from before the rename.
const OLD_TRAY_WINDOW_CLASS: &str = "RGBForgeTray";

pub const ADDON_FILES: &[(&str, &str)] = &[
    ("Glowstarling.toc", include_str!("../../../wow-addon/Glowstarling/Glowstarling.toc")),
    ("Spells.lua", include_str!("../../../wow-addon/Glowstarling/Spells.lua")),
    ("Glowstarling.lua", include_str!("../../../wow-addon/Glowstarling/Glowstarling.lua")),
];

const DEFAULT_WOW_DIR: &str = r"C:\Program Files (x86)\World of Warcraft";

/// `%LOCALAPPDATA%\Programs\Glowstarling`, where the programs go.
pub fn install_dir() -> PathBuf {
    local_appdata().join("Programs").join("Glowstarling")
}

fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// The Start menu entry.
pub fn shortcut_path() -> PathBuf {
    start_menu().join("Glowstarling.lnk")
}

fn start_menu() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(r"Microsoft\Windows\Start Menu\Programs")
}

/// The World of Warcraft folder holding WoW Forever (`_forever_`), if there is one:
/// where the Battle.net launcher put the game, or the usual place.
pub fn find_wow_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(windows)]
    if let Some(path) = registry_string(
        windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft",
        "InstallPath",
    ) {
        // The folder of the game version played last, like ...\World of Warcraft\_forever_\
        let path = PathBuf::from(path.trim_end_matches(['\\', '/']));
        candidates.extend(path.parent().map(Path::to_path_buf));
        candidates.push(path);
    }
    candidates.push(PathBuf::from(DEFAULT_WOW_DIR));
    candidates.into_iter().find(|dir| dir.join("_forever_").join("Interface").is_dir())
}

fn addons_dir(wow_dir: &Path) -> PathBuf {
    wow_dir.join("_forever_").join("Interface").join("AddOns")
}

/// Copies the addon into WoW Forever's AddOns folder and returns where it went.
/// Removes the addon from before the rename: two strips in the corner would clash.
pub fn install_addon(wow_dir: &Path) -> Result<PathBuf> {
    let addons = addons_dir(wow_dir);
    if !addons.parent().is_some_and(Path::is_dir) {
        bail!("no WoW Forever in {}", wow_dir.display());
    }
    let old = addons.join("RGBForge");
    if old.is_dir() {
        std::fs::remove_dir_all(&old).with_context(|| format!("removing the old addon {}", old.display()))?;
    }
    let target = addons.join("Glowstarling");
    std::fs::create_dir_all(&target).with_context(|| format!("creating {}", target.display()))?;
    for (file, text) in ADDON_FILES {
        std::fs::write(target.join(file), text).with_context(|| format!("writing into {}", target.display()))?;
    }
    Ok(target)
}

/// Whether the addon is in WoW Forever's AddOns folder.
pub fn addon_installed(wow_dir: &Path) -> bool {
    addons_dir(wow_dir).join("Glowstarling").is_dir()
}

/// Removes the addon; `false` if it wasn't there.
pub fn remove_addon(wow_dir: &Path) -> Result<bool> {
    let target = addons_dir(wow_dir).join("Glowstarling");
    if !target.is_dir() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&target).with_context(|| format!("removing {}", target.display()))?;
    Ok(true)
}

/// Asks running tray apps (this one and the one from before the rename) to quit,
/// and waits for them. `false` if one is still running after `wait`.
pub fn close_running_tray(wait: Duration) -> bool {
    #[cfg(windows)]
    {
        use crate::system::wide;
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
        let find = |class: &str| unsafe { FindWindowW(wide(class).as_ptr(), std::ptr::null()) };
        let classes = [TRAY_WINDOW_CLASS, OLD_TRAY_WINDOW_CLASS];
        for class in classes {
            let hwnd = find(class);
            if !hwnd.is_null() {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            }
        }
        let start = Instant::now();
        while classes.iter().any(|c| !find(c).is_null()) {
            if start.elapsed() > wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // The window goes first; give the process a moment to let go of its file.
        std::thread::sleep(Duration::from_millis(300));
    }
    #[cfg(not(windows))]
    let _ = wait;
    true
}

/// Writes a file, retrying for a few seconds while another program still holds it.
pub fn write_retrying(path: &Path, bytes: &[u8]) -> Result<()> {
    let start = Instant::now();
    loop {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() < Duration::from_secs(5) => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(e).with_context(|| format!("writing {}", path.display())),
        }
    }
}

#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glowstarling";

/// Lists Glowstarling under Installed apps, with an uninstall button that runs
/// `glowstarling-tray.exe --uninstall`.
#[cfg(windows)]
pub fn register_uninstall(dir: &Path, size_bytes: u64) -> Result<()> {
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
    let tray = dir.join(TRAY_EXE);
    let strings = [
        ("DisplayName", "Glowstarling".to_string()),
        ("DisplayVersion", VERSION.to_string()),
        ("Publisher", "Glowstarling".to_string()),
        ("InstallLocation", dir.display().to_string()),
        ("DisplayIcon", tray.display().to_string()),
        ("UninstallString", format!("\"{}\" --uninstall", tray.display())),
        ("QuietUninstallString", format!("\"{}\" --uninstall --quiet", tray.display())),
        ("URLInfoAbout", "https://github.com/L-Delejon/Glowstarling".to_string()),
    ];
    for (name, value) in strings {
        set_registry_string(HKEY_CURRENT_USER, UNINSTALL_KEY, name, &value)?;
    }
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", (size_bytes / 1024) as u32)] {
        set_registry_dword(HKEY_CURRENT_USER, UNINSTALL_KEY, name, value)?;
    }
    Ok(())
}

#[cfg(windows)]
pub fn unregister_uninstall() {
    use crate::system::wide;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(UNINSTALL_KEY).as_ptr()) };
}

#[cfg(windows)]
fn set_registry_string(root: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str, value: &str) -> Result<()> {
    use crate::system::wide;
    use windows_sys::Win32::System::Registry::{REG_SZ, RegSetKeyValueW};
    let data = wide(value);
    let status = unsafe {
        RegSetKeyValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32)
    };
    if status != 0 {
        bail!("Windows refused to save {name} in the registry (error {status})");
    }
    Ok(())
}

#[cfg(windows)]
fn set_registry_dword(root: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str, value: u32) -> Result<()> {
    use crate::system::wide;
    use windows_sys::Win32::System::Registry::{REG_DWORD, RegSetKeyValueW};
    let status = unsafe {
        RegSetKeyValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), REG_DWORD, (&value as *const u32).cast(), 4)
    };
    if status != 0 {
        bail!("Windows refused to save {name} in the registry (error {status})");
    }
    Ok(())
}

#[cfg(windows)]
fn registry_string(root: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<String> {
    use crate::system::wide;
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Creates a shortcut (`.lnk`) at `link` that starts `target`.
#[cfg(windows)]
pub fn create_shortcut(link: &Path, target: &Path, description: &str) -> Result<()> {
    use crate::system::wide;
    use std::ffi::c_void;
    use windows_sys::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::core::{GUID, HRESULT};

    const IID_ISHELLLINKW: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
    const IID_IPERSISTFILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
    // Positions in the interfaces' function tables.
    const QUERY_INTERFACE: usize = 0;
    const RELEASE: usize = 2;
    const SET_DESCRIPTION: usize = 7;
    const SET_WORKING_DIRECTORY: usize = 9;
    const SET_PATH: usize = 20;
    const SAVE: usize = 6;

    type Call1 = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
    type Save = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT;
    type QueryInterface = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;

    /// The function at `index` in a COM object's table.
    unsafe fn method<T: Copy>(obj: *mut c_void, index: usize) -> T {
        unsafe {
            let table = *(obj as *const *const usize);
            std::mem::transmute_copy(&*table.add(index))
        }
    }

    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let workdir = target.parent().unwrap_or(target);
    unsafe {
        let init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut shell_link: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &windows_sys::Win32::UI::Shell::ShellLink,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELLLINKW,
            &mut shell_link,
        );
        let result = (|| -> Result<()> {
            if hr < 0 || shell_link.is_null() {
                bail!("Windows could not make a shortcut (error {hr:#x})");
            }
            let check = |hr: HRESULT, what: &str| -> Result<()> {
                if hr < 0 { bail!("Windows could not set the shortcut's {what} (error {hr:#x})") } else { Ok(()) }
            };
            check(method::<Call1>(shell_link, SET_PATH)(shell_link, wide(&target.display().to_string()).as_ptr()), "target")?;
            check(
                method::<Call1>(shell_link, SET_WORKING_DIRECTORY)(shell_link, wide(&workdir.display().to_string()).as_ptr()),
                "folder",
            )?;
            check(method::<Call1>(shell_link, SET_DESCRIPTION)(shell_link, wide(description).as_ptr()), "description")?;
            let mut file: *mut c_void = std::ptr::null_mut();
            check(method::<QueryInterface>(shell_link, QUERY_INTERFACE)(shell_link, &IID_IPERSISTFILE, &mut file), "file")?;
            let saved = method::<Save>(file, SAVE)(file, wide(&link.display().to_string()).as_ptr(), 1);
            method::<Release>(file, RELEASE)(file);
            check(saved, "file")
        })();
        if !shell_link.is_null() {
            method::<Release>(shell_link, RELEASE)(shell_link);
        }
        if init >= 0 {
            CoUninitialize();
        }
        result
    }
}

/// What the setup program did, for its closing message.
pub struct Installed {
    pub dir: PathBuf,
    /// Where the WoW addon went, if it was installed.
    pub addon: Option<PathBuf>,
}

/// Installs the given programs for the current user: closes a running copy,
/// copies the programs, removes the install from before the rename, and adds the
/// Start menu entry, start with Windows and the Installed apps entry.
/// `wow_dir`: also install the WoW addon there.
#[cfg(windows)]
pub fn install(cli: &[u8], tray: &[u8], wow_dir: Option<&Path>) -> Result<Installed> {
    let dir = install_dir();
    if !close_running_tray(Duration::from_secs(10)) {
        bail!("Glowstarling is still running. Quit it from its tray icon and try again.");
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    write_retrying(&dir.join(CLI_EXE), cli)?;
    write_retrying(&dir.join(TRAY_EXE), tray)?;

    // From before the rename: its programs and Start menu entry. Its settings
    // folder moves over when the tray app starts.
    let old = local_appdata().join("Programs").join("RGBForge");
    if old.is_dir() {
        let _ = std::fs::remove_dir_all(&old);
    }
    let _ = std::fs::remove_file(start_menu().join("RGBForge.lnk"));

    let tray_path = dir.join(TRAY_EXE);
    create_shortcut(&shortcut_path(), &tray_path, "Glowstarling lighting")?;
    crate::system::set_autostart(Some(&tray_path))?;
    register_uninstall(&dir, (cli.len() + tray.len()) as u64)?;
    let addon = match wow_dir {
        Some(w) => Some(install_addon(w)?),
        None => None,
    };
    Ok(Installed { dir, addon })
}

/// Removes what `install` added. With `delete_settings`, also the settings folder
/// (config, your effects, log). The programs' folder is removed shortly after this
/// program exits, as a running program can't delete itself.
#[cfg(windows)]
pub fn uninstall(delete_settings: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    if !close_running_tray(Duration::from_secs(10)) {
        bail!("Glowstarling is still running. Quit it from its tray icon and try again.");
    }
    crate::system::set_autostart(None)?;
    let _ = std::fs::remove_file(shortcut_path());
    unregister_uninstall();
    if let Some(wow) = find_wow_dir() {
        remove_addon(&wow)?;
    }
    if delete_settings {
        let settings = crate::config::app_dir();
        if settings.is_dir() {
            std::fs::remove_dir_all(&settings).with_context(|| format!("removing {}", settings.display()))?;
        }
    }
    let dir = install_dir();
    if dir.is_dir() {
        // Wait a moment for this program to exit, then remove its folder.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd.exe")
            .raw_arg(format!("/d /c ping 127.0.0.1 -n 3 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("starting the clean-up of the programs' folder")?;
    }
    Ok(())
}

/// Whether OpenRGB's SDK server answers at `addr`.
pub fn openrgb_reachable(addr: &str) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    addr.to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok())
}

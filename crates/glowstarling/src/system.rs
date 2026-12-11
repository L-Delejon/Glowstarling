//! Small Windows helpers: time stamps, DPI awareness, single instance,
//! start-with-Windows, and opening files.

use anyhow::Result;
use std::path::Path;

#[cfg(windows)]
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Local time as `YYYY-MM-DD HH:MM:SS`, for the log.
#[cfg(windows)]
pub fn local_time() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(not(windows))]
pub fn local_time() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("{secs}")
}

/// Screen coordinates must be physical pixels for the WoW bridge.
pub fn make_dpi_aware() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Held while the lighting engine runs, so two engines never fight over the lights.
pub struct InstanceLock {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl InstanceLock {
    /// `None` when another Glowstarling engine (the tray app or `glowstarling run`) is running.
    pub fn acquire() -> Option<InstanceLock> {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
            use windows_sys::Win32::System::Threading::CreateMutexW;
            let handle = CreateMutexW(std::ptr::null(), 0, wide("Local\\Glowstarling.Engine").as_ptr());
            if handle.is_null() {
                return Some(InstanceLock { handle });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            Some(InstanceLock { handle })
        }
        #[cfg(not(windows))]
        Some(InstanceLock {})
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        #[cfg(windows)]
        if !self.handle.is_null() {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
        }
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Glowstarling";
/// What start-with-Windows was called before the rename.
#[cfg(windows)]
const OLD_RUN_VALUE: &str = "RGBForge";

/// The command Windows runs at sign-in, if start-with-Windows is on.
#[cfg(windows)]
pub fn autostart_command() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(RUN_VALUE).as_ptr(),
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

/// Turns start-with-Windows on (for `exe`) or off.
#[cfg(windows)]
pub fn set_autostart(exe: Option<&Path>) -> Result<()> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    // Drop the entry from when Glowstarling was called RGBForge.
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(OLD_RUN_VALUE).as_ptr()) };
    let status = match exe {
        Some(exe) => {
            let cmd = wide(&format!("\"{}\"", exe.display()));
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    wide(RUN_KEY).as_ptr(),
                    wide(RUN_VALUE).as_ptr(),
                    REG_SZ,
                    cmd.as_ptr().cast(),
                    (cmd.len() * 2) as u32,
                )
            }
        }
        None => {
            let s = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(RUN_VALUE).as_ptr()) };
            // Already off is fine.
            if s == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND { 0 } else { s }
        }
    };
    if status != 0 {
        anyhow::bail!("Windows refused to change the startup setting (error {status})");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn autostart_command() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn set_autostart(_exe: Option<&Path>) -> Result<()> {
    anyhow::bail!("starting with the system is only supported on Windows")
}

/// OpenRGB.exe: `configured` if given, else where the OpenRGB installer puts it.
pub fn find_openrgb(configured: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(p) = configured {
        return Some(std::path::PathBuf::from(p)).filter(|p| p.is_file());
    }
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|dir| {
            let dir = std::path::PathBuf::from(dir);
            [dir.join("OpenRGB").join("OpenRGB.exe"), dir.join("Programs").join("OpenRGB").join("OpenRGB.exe")]
        })
        .find(|p| p.is_file())
}

/// Whether a program called `exe_name` (e.g. "OpenRGB.exe") is running.
#[cfg(windows)]
pub fn is_running(exe_name: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(exe_name) {
                found = true;
                break;
            }
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn is_running(_exe_name: &str) -> bool {
    false
}

/// Starts OpenRGB minimized with its SDK server on. Windows asks for permission
/// first (OpenRGB needs administrator rights to reach some devices).
pub fn start_openrgb(exe: &Path) -> Result<()> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE;
        let dir = exe.parent().unwrap_or(exe);
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&exe.display().to_string()).as_ptr(),
            wide("--server --startminimized").as_ptr(),
            wide(&dir.display().to_string()).as_ptr(),
            SW_SHOWMINNOACTIVE,
        ) as isize;
        // 32 or less is an error; 5 means you said no to Windows' question.
        if r <= 32 {
            anyhow::bail!("Windows could not start OpenRGB (error {r})");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        anyhow::bail!("starting OpenRGB is only supported on Windows")
    }
}

/// Opens a web address in the default browser.
pub fn open_url(url: &str) {
    open(Path::new(url));
}

/// Opens a file or folder the way Explorer would.
pub fn open(path: &Path) {
    open_with(path, "");
}

/// Starts a program with arguments, the way Explorer would.
pub fn open_with(path: &Path, args: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&path.display().to_string()).as_ptr(),
            if args.is_empty() { std::ptr::null() } else { wide(args).as_ptr() },
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
    #[cfg(not(windows))]
    let _ = (path, args);
}

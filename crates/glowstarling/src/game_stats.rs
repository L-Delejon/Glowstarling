//! Frames per second and CPU and GPU temperatures while a game is in front, as
//! MSI Afterburner and RivaTuner Statistics Server (RTSS) share them with other
//! programs on this PC.
//!
//! RTSS counts frames for every program drawing 3D; the window in front being one
//! of them is what "a game is in front" means here. Afterburner, which reads the
//! temperatures with its own driver, shares them too. Both are read from their
//! shared memory (documented in their SDKs), with no extra rights and next to no CPU.

/// What the keyboard screen shows while you play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameStats {
    pub fps: f32,
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
}

/// The stats, if a game (a program RTSS counts frames for) is in front.
pub fn read() -> Option<GameStats> {
    let pid = win::foreground_pid()?;
    let fps = win::with_shared("RTSSSharedMemoryV2", |m| rtss_fps(m, pid)).flatten()?;
    let temps = win::with_shared("MAHMSharedMemory", |m| {
        (afterburner_value(m, "CPU temperature"), afterburner_value(m, "GPU temperature"))
    });
    let (cpu_temp, gpu_temp) = temps.unwrap_or((None, None));
    Some(GameStats { fps, cpu_temp, gpu_temp })
}

fn u32_at(m: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(m.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn f32_at(m: &[u8], at: usize) -> Option<f32> {
    u32_at(m, at).map(f32::from_bits)
}

const RTSS_SIGNATURE: u32 = u32::from_be_bytes(*b"RTSS");
const AFTERBURNER_SIGNATURE: u32 = u32::from_be_bytes(*b"MAHM");

/// The frame rate RTSS measured for process `pid`, if it draws frames.
///
/// RTSS's layout (`RTSSSharedMemory.h`, version 2): a header of signature,
/// version, app entry size, app array offset and app count; each app entry starts
/// with its process id, its path (260 bytes), flags, then the start and end of the
/// last measuring period in milliseconds and the frames drawn in it.
fn rtss_fps(m: &[u8], pid: u32) -> Option<f32> {
    if u32_at(m, 0)? != RTSS_SIGNATURE || u32_at(m, 4)? < 0x0002_0000 {
        return None;
    }
    let (entry_size, offset, count) = (u32_at(m, 8)? as usize, u32_at(m, 12)? as usize, u32_at(m, 16)? as usize);
    if entry_size < 284 {
        return None;
    }
    (0..count.min(m.len() / entry_size)).find_map(|i| {
        let at = offset.checked_add(i.checked_mul(entry_size)?)?;
        if u32_at(m, at)? != pid {
            return None;
        }
        let (t0, t1, frames) = (u32_at(m, at + 268)?, u32_at(m, at + 272)?, u32_at(m, at + 276)?);
        let ms = t1.wrapping_sub(t0);
        (frames > 0 && ms > 0 && ms < 60_000).then(|| frames as f32 * 1000.0 / ms as f32)
    })
}

/// A value Afterburner monitors, by its (English) name, like "CPU temperature".
///
/// Afterburner's layout (`MAHMSharedMemory.h`, version 2): a header of signature,
/// version, header size, entry count and entry size; each entry starts with five
/// 260-byte strings (name first), then the value as a float.
fn afterburner_value(m: &[u8], name: &str) -> Option<f32> {
    if u32_at(m, 0)? != AFTERBURNER_SIGNATURE {
        return None;
    }
    let (header, count, entry_size) = (u32_at(m, 8)? as usize, u32_at(m, 12)? as usize, u32_at(m, 16)? as usize);
    if entry_size < 1304 {
        return None;
    }
    (0..count.min(m.len() / entry_size)).find_map(|i| {
        let at = header.checked_add(i.checked_mul(entry_size)?)?;
        let field = m.get(at..at + 260)?;
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        if &field[..end] != name.as_bytes() {
            return None;
        }
        // Afterburner says "no value" with the largest float.
        f32_at(m, at + 1300).filter(|v| v.is_finite() && v.abs() < 1.0e6)
    })
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
        UnmapViewOfFile, VirtualQuery,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    pub fn foreground_pid() -> Option<u32> {
        let mut pid = 0;
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        (pid != 0).then_some(pid)
    }

    /// Runs `f` on the shared memory called `name`, if a program shares it now.
    /// Nothing is kept open, so Afterburner and RTSS can restart freely.
    pub fn with_shared<R>(name: &str, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let name = crate::system::wide(name);
        unsafe {
            let mapping = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
            if mapping.is_null() {
                return None;
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            let result = if view.Value.is_null() {
                None
            } else {
                let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                let got = VirtualQuery(view.Value, &mut info, size_of::<MEMORY_BASIC_INFORMATION>());
                let result = (got != 0)
                    .then(|| f(std::slice::from_raw_parts(view.Value as *const u8, info.RegionSize)));
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.Value });
                result
            };
            CloseHandle(mapping);
            result
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn foreground_pid() -> Option<u32> {
        None
    }
    pub fn with_shared<R>(_name: &str, _f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(m: &mut [u8], at: usize, v: u32) {
        m[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// RTSS memory with one app per (pid, period in ms, frames).
    fn rtss(apps: &[(u32, u32, u32)]) -> Vec<u8> {
        let (entry, offset) = (300, 64);
        let mut m = vec![0u8; offset + entry * apps.len()];
        put(&mut m, 0, RTSS_SIGNATURE);
        put(&mut m, 4, 0x0002_0015);
        put(&mut m, 8, entry as u32);
        put(&mut m, 12, offset as u32);
        put(&mut m, 16, apps.len() as u32);
        for (i, &(pid, ms, frames)) in apps.iter().enumerate() {
            let at = offset + i * entry;
            put(&mut m, at, pid);
            put(&mut m, at + 268, 5000);
            put(&mut m, at + 272, 5000 + ms);
            put(&mut m, at + 276, frames);
        }
        m
    }

    #[test]
    fn fps_is_for_the_program_in_front() {
        let m = rtss(&[(100, 1000, 0), (3616, 1000, 118), (9380, 500, 30)]);
        assert_eq!(rtss_fps(&m, 3616), Some(118.0));
        assert_eq!(rtss_fps(&m, 9380), Some(60.0));
        // Hooked but drawing nothing (a launcher), or not hooked at all: no game.
        assert_eq!(rtss_fps(&m, 100), None);
        assert_eq!(rtss_fps(&m, 42), None);
    }

    #[test]
    fn rtss_memory_must_be_valid() {
        let mut m = rtss(&[(3616, 1000, 118)]);
        put(&mut m, 0, u32::from_be_bytes(*b"DEAD")); // RTSS closing
        assert_eq!(rtss_fps(&m, 3616), None);
        let mut m = rtss(&[(3616, 1000, 118)]);
        put(&mut m, 16, 1_000_000); // more apps than the memory holds
        assert_eq!(rtss_fps(&m, 3616), Some(118.0));
        assert_eq!(rtss_fps(&m, 7), None);
        assert_eq!(rtss_fps(&m[..10], 3616), None);
    }

    /// Afterburner memory with (name, value) entries.
    fn afterburner(values: &[(&str, f32)]) -> Vec<u8> {
        let (header, entry) = (32, 1324);
        let mut m = vec![0u8; header + entry * values.len()];
        put(&mut m, 0, AFTERBURNER_SIGNATURE);
        put(&mut m, 4, 0x0002_0000);
        put(&mut m, 8, header as u32);
        put(&mut m, 12, values.len() as u32);
        put(&mut m, 16, entry as u32);
        for (i, (name, v)) in values.iter().enumerate() {
            let at = header + i * entry;
            m[at..at + name.len()].copy_from_slice(name.as_bytes());
            put(&mut m, at + 1300, v.to_bits());
        }
        m
    }

    #[test]
    fn afterburner_values_by_name() {
        let m = afterburner(&[
            ("GPU temperature", 51.0),
            ("CPU1 temperature", 55.0),
            ("CPU temperature", 61.0),
            ("Framerate 1% Low", f32::MAX),
        ]);
        assert_eq!(afterburner_value(&m, "CPU temperature"), Some(61.0));
        assert_eq!(afterburner_value(&m, "GPU temperature"), Some(51.0));
        assert_eq!(afterburner_value(&m, "Framerate 1% Low"), None);
        assert_eq!(afterburner_value(&m, "Fan speed"), None);
        assert_eq!(afterburner_value(&m[..100], "GPU temperature"), None);
    }
}

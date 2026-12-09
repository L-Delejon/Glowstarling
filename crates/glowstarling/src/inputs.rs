//! Things effects can react to besides the clock: the colors on the screen, the
//! sound playing, and key presses. Each one runs only while an effect in use
//! reads it (`screen.`, `audio.` or `keys.` in the effect's code), and nothing is
//! stored or sent anywhere: key presses become a position on the canvas and are
//! forgotten after `HIT_LIFETIME`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Size of the screen color grid effects see.
pub const GRID_W: usize = 32;
pub const GRID_H: usize = 18;
/// Frequency bands the audio is split into, lowest first.
pub const BANDS: usize = 16;
/// How long a key press stays visible to effects.
pub const HIT_LIFETIME: Duration = Duration::from_secs(3);

/// Which inputs an effect reads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Needs {
    pub screen: bool,
    pub audio: bool,
    pub keys: bool,
}

impl Needs {
    pub fn of(code: &str) -> Needs {
        Needs { screen: code.contains("screen."), audio: code.contains("audio."), keys: code.contains("keys.") }
    }

    pub fn any(self) -> bool {
        self.screen || self.audio || self.keys
    }

    pub fn union(self, o: Needs) -> Needs {
        Needs { screen: self.screen || o.screen, audio: self.audio || o.audio, keys: self.keys || o.keys }
    }
}

/// Sound levels, 0.0 to 1.0, adjusted to the loudness of what is playing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub level: f32,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub bands: [f32; BANDS],
}

/// A key press: where its key sits on the canvas, and seconds since.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub x: f32,
    pub y: f32,
    pub age: f32,
}

/// What the inputs show this frame.
#[derive(Debug, Clone, Default)]
pub struct InputState {
    /// `GRID_W` x `GRID_H` colors of the main screen, top row first.
    pub screen: Vec<[f32; 3]>,
    pub audio: Levels,
    pub hits: Vec<Hit>,
}

impl InputState {
    /// The screen's color under canvas point (x, y), 0.0 to 1.0 each, blended
    /// between grid cells. Black when the screen isn't read.
    pub fn screen_color(&self, x: f32, y: f32) -> [f32; 3] {
        if self.screen.len() != GRID_W * GRID_H {
            return [0.0; 3];
        }
        let fx = (x.clamp(0.0, 1.0) * GRID_W as f32 - 0.5).clamp(0.0, (GRID_W - 1) as f32);
        let fy = (y.clamp(0.0, 1.0) * GRID_H as f32 - 0.5).clamp(0.0, (GRID_H - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(GRID_W - 1), (y0 + 1).min(GRID_H - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: usize, y: usize| self.screen[y * GRID_W + x];
        let mut out = [0.0; 3];
        for (c, o) in out.iter_mut().enumerate() {
            let top = at(x0, y0)[c] * (1.0 - tx) + at(x1, y0)[c] * tx;
            let bottom = at(x0, y1)[c] * (1.0 - tx) + at(x1, y1)[c] * tx;
            *o = top * (1.0 - ty) + bottom * ty;
        }
        out
    }
}

/// Where keys sit on the canvas, by OpenRGB LED name ("Key: A"), and the middle
/// of the keyboard for keys it doesn't name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyMap {
    pub keys: HashMap<String, (f32, f32)>,
    pub middle: Option<(f32, f32)>,
}

/// Runs the inputs effects need and collects their state each frame.
#[derive(Default)]
pub struct Inputs {
    needs: Needs,
    state: InputState,
    #[cfg(windows)]
    screen: Option<win::ScreenWatch>,
    #[cfg(windows)]
    audio: Option<audio::Meter>,
    #[cfg(windows)]
    keys: Option<win::KeyWatch>,
    key_map: KeyMap,
    hits: Vec<(f32, f32, Instant)>,
}

impl Inputs {
    /// Starts the inputs in `needs` and stops the others.
    pub fn set_needs(&mut self, needs: Needs, key_map: KeyMap) {
        if needs != self.needs {
            log!(
                "Effects read:{}{}{}{}",
                if needs.screen { " the screen" } else { "" },
                if needs.audio { " the sound" } else { "" },
                if needs.keys { " key presses" } else { "" },
                if needs.any() { "." } else { " nothing extra." }
            );
        }
        self.needs = needs;
        self.key_map = key_map;
        #[cfg(windows)]
        {
            if !needs.screen {
                self.screen = None;
            }
            if !needs.audio {
                self.audio = None;
            }
            if !needs.keys {
                self.keys = None;
            }
        }
        if !needs.screen {
            self.state.screen.clear();
        }
        if !needs.audio {
            self.state.audio = Levels::default();
        }
        if !needs.keys {
            self.hits.clear();
            self.state.hits.clear();
        }
    }

    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// Reads the inputs in use; call once per frame.
    pub fn update(&mut self, now: Instant) -> &InputState {
        #[cfg(windows)]
        {
            if self.needs.screen {
                let watch = self.screen.get_or_insert_with(win::ScreenWatch::start);
                let latest = watch.latest();
                let grid = &mut self.state.screen;
                if grid.len() != latest.len() {
                    grid.clone_from(&latest);
                }
                // Ease toward the latest grab every frame: smooth on the LEDs although
                // the screen is read only 10 times a second, and a flicker on screen
                // doesn't flicker the room.
                for (cell, new) in grid.iter_mut().zip(&latest) {
                    for c in 0..3 {
                        cell[c] += (new[c] - cell[c]) * 0.3;
                    }
                }
            }
            if self.needs.audio {
                let meter = self.audio.get_or_insert_with(audio::Meter::start);
                self.state.audio = meter.levels();
            }
            if self.needs.keys {
                let watch = self.keys.get_or_insert_with(win::KeyWatch::default);
                for name in watch.pressed() {
                    let at = name.and_then(|n| self.key_map.keys.get(n).copied()).or(self.key_map.middle);
                    if let Some((x, y)) = at {
                        self.hits.push((x, y, now));
                    }
                }
            }
        }
        if self.needs.keys {
            self.hits.retain(|h| now.duration_since(h.2) < HIT_LIFETIME);
            // A fast typist makes many; effects only need the latest.
            if self.hits.len() > 32 {
                self.hits.drain(..self.hits.len() - 32);
            }
            self.state.hits =
                self.hits.iter().map(|&(x, y, at)| Hit { x, y, age: now.duration_since(at).as_secs_f32() }).collect();
        }
        &self.state
    }
}

/// OpenRGB's LED name for a Windows virtual key, `None` for keys that don't
/// light up on their own (or have no common name).
pub fn key_name(vk: u8) -> Option<&'static str> {
    Some(match vk {
        0x08 => "Key: Backspace",
        0x09 => "Key: Tab",
        0x0D => "Key: Enter",
        0x13 => "Key: Pause/Break",
        0x14 => "Key: Caps Lock",
        0x1B => "Key: Escape",
        0x20 => "Key: Space",
        0x21 => "Key: Page Up",
        0x22 => "Key: Page Down",
        0x23 => "Key: End",
        0x24 => "Key: Home",
        0x25 => "Key: Left Arrow",
        0x26 => "Key: Up Arrow",
        0x27 => "Key: Right Arrow",
        0x28 => "Key: Down Arrow",
        0x2C => "Key: Print Screen",
        0x2D => "Key: Insert",
        0x2E => "Key: Delete",
        0x30 => "Key: 0",
        0x31 => "Key: 1",
        0x32 => "Key: 2",
        0x33 => "Key: 3",
        0x34 => "Key: 4",
        0x35 => "Key: 5",
        0x36 => "Key: 6",
        0x37 => "Key: 7",
        0x38 => "Key: 8",
        0x39 => "Key: 9",
        0x41..=0x5A => return LETTERS.get((vk - 0x41) as usize).copied(),
        0x5B => "Key: Left Windows",
        0x5C => "Key: Right Windows",
        0x5D => "Key: Menu",
        0x60..=0x69 => return NUMPAD.get((vk - 0x60) as usize).copied(),
        0x6A => "Key: Number Pad *",
        0x6B => "Key: Number Pad +",
        0x6D => "Key: Number Pad -",
        0x6E => "Key: Number Pad .",
        0x6F => "Key: Number Pad /",
        0x70..=0x7B => return FKEYS.get((vk - 0x70) as usize).copied(),
        0x90 => "Key: Num Lock",
        0x91 => "Key: Scroll Lock",
        0xA0 => "Key: Left Shift",
        0xA1 => "Key: Right Shift",
        0xA2 => "Key: Left Control",
        0xA3 => "Key: Right Control",
        0xA4 => "Key: Left Alt",
        0xA5 => "Key: Right Alt",
        0xBA => "Key: ;",
        0xBB => "Key: =",
        0xBC => "Key: ,",
        0xBD => "Key: -",
        0xBE => "Key: .",
        0xBF => "Key: /",
        0xC0 => "Key: `",
        0xDB => "Key: [",
        0xDC => "Key: \\ (ANSI)",
        0xDD => "Key: ]",
        0xDE => "Key: '",
        _ => return None,
    })
}

const LETTERS: [&str; 26] = [
    "Key: A", "Key: B", "Key: C", "Key: D", "Key: E", "Key: F", "Key: G", "Key: H", "Key: I", "Key: J", "Key: K",
    "Key: L", "Key: M", "Key: N", "Key: O", "Key: P", "Key: Q", "Key: R", "Key: S", "Key: T", "Key: U", "Key: V",
    "Key: W", "Key: X", "Key: Y", "Key: Z",
];
const NUMPAD: [&str; 10] = [
    "Key: Number Pad 0",
    "Key: Number Pad 1",
    "Key: Number Pad 2",
    "Key: Number Pad 3",
    "Key: Number Pad 4",
    "Key: Number Pad 5",
    "Key: Number Pad 6",
    "Key: Number Pad 7",
    "Key: Number Pad 8",
    "Key: Number Pad 9",
];
const FKEYS: [&str; 12] =
    ["Key: F1", "Key: F2", "Key: F3", "Key: F4", "Key: F5", "Key: F6", "Key: F7", "Key: F8", "Key: F9", "Key: F10", "Key: F11", "Key: F12"];

/// Splits `samples` (mono, at `rate` per second; a power of two long) into
/// `BANDS` log-spaced bands from 40 Hz to 16 kHz: each band's strength.
pub fn band_strengths(samples: &[f32], rate: f32) -> [f32; BANDS] {
    let n = samples.len();
    let mut re: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(i, s)| s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()))
        .collect();
    let mut im = vec![0.0f32; n];
    fft(&mut re, &mut im);
    let mut out = [0.0f32; BANDS];
    let (lo, hi) = (40.0f32, 16_000.0f32);
    for (b, o) in out.iter_mut().enumerate() {
        let f0 = lo * (hi / lo).powf(b as f32 / BANDS as f32);
        let f1 = lo * (hi / lo).powf((b + 1) as f32 / BANDS as f32);
        let bin0 = ((f0 * n as f32 / rate) as usize).max(1);
        let bin1 = ((f1 * n as f32 / rate) as usize).max(bin0 + 1).min(n / 2);
        if bin0 >= bin1 {
            continue;
        }
        let power: f32 = (bin0..bin1).map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f32>() / (bin1 - bin0) as f32;
        *o = power.sqrt() / n as f32;
    }
    out
}

/// In-place radix-2 FFT; the length must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Turns raw band strengths into steady 0..1 levels that follow the music's
/// loudness: quiet songs still move the lights, loud ones don't max them out.
#[derive(Debug, Default)]
pub struct Leveler {
    peak: f32,
    levels: Levels,
}

impl Leveler {
    /// Range shown, in decibels below the recent peak.
    const RANGE_DB: f32 = 42.0;

    pub fn feed(&mut self, bands: &[f32; BANDS]) -> Levels {
        let loudest = bands.iter().copied().fold(0.0f32, f32::max);
        self.peak = (self.peak * 0.997).max(loudest).max(1e-6);
        let silent = loudest < 1e-5;
        let mut out = self.levels;
        for (o, &b) in out.bands.iter_mut().zip(bands) {
            let v = if silent { 0.0 } else { ((20.0 * (b / self.peak).max(1e-9).log10() + Self::RANGE_DB) / Self::RANGE_DB).clamp(0.0, 1.0) };
            // Rise fast, fall slowly, like a level meter.
            *o = if v > *o { *o + (v - *o) * 0.6 } else { *o * 0.88 + v * 0.12 };
        }
        let avg = |r: std::ops::Range<usize>| {
            let n = r.len() as f32;
            out.bands[r].iter().sum::<f32>() / n
        };
        out.bass = avg(0..4);
        out.mid = avg(4..10);
        out.treble = avg(10..BANDS);
        out.level = avg(0..BANDS);
        self.levels = out;
        out
    }
}

#[cfg(windows)]
mod win {
    use super::{GRID_H, GRID_W, key_name};

    /// The screen is sampled at this many pixels per grid cell across and down,
    /// then averaged: much faster than letting Windows average the whole screen.
    const SAMPLES: usize = 4;
    const SAMPLED_W: usize = GRID_W * SAMPLES;
    const SAMPLED_H: usize = GRID_H * SAMPLES;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, COLORONCOLOR, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
        SetStretchBltMode, StretchBlt,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    /// Reads the screen on a thread of its own, 10 times a second: reading it
    /// takes Windows about 17 ms, which must not hold up the lights.
    pub struct ScreenWatch {
        latest: Arc<Mutex<Vec<[f32; 3]>>>,
        stop: Arc<AtomicBool>,
    }

    impl ScreenWatch {
        pub fn start() -> ScreenWatch {
            let latest = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let (l, s) = (latest.clone(), stop.clone());
            let _ = std::thread::Builder::new().name("screen".into()).spawn(move || {
                let Some(mut grab) = ScreenGrab::new() else {
                    log!("Can't read the screen for Screen Ambience.");
                    return;
                };
                let mut grid = Vec::new();
                while !s.load(Ordering::Relaxed) {
                    if grab.grab(&mut grid) {
                        l.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&grid);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
            ScreenWatch { latest, stop }
        }

        /// The last grab, `GRID_W` x `GRID_H` colors; empty before the first.
        pub fn latest(&self) -> Vec<[f32; 3]> {
            self.latest.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    impl Drop for ScreenWatch {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Shrinks the main screen to the color grid, averaging as it goes.
    struct ScreenGrab {
        screen: HDC,
        mem: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
        bits: *mut u8,
    }

    impl ScreenGrab {
        fn new() -> Option<ScreenGrab> {
            unsafe {
                let screen = GetDC(null_mut());
                if screen.is_null() {
                    return None;
                }
                let mem = CreateCompatibleDC(screen);
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SAMPLED_W as i32,
                    biHeight: -(SAMPLED_H as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits: *mut c_void = null_mut();
                let bitmap = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if mem.is_null() || bitmap.is_null() || bits.is_null() {
                    if !mem.is_null() {
                        DeleteDC(mem);
                    }
                    ReleaseDC(null_mut(), screen);
                    return None;
                }
                let previous = SelectObject(mem, bitmap);
                SetStretchBltMode(mem, COLORONCOLOR);
                Some(ScreenGrab { screen, mem, bitmap, previous, bits: bits.cast() })
            }
        }

        /// Fills `grid` with the screen's colors; false if Windows refused.
        fn grab(&mut self, grid: &mut Vec<[f32; 3]>) -> bool {
            let ok = unsafe {
                let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                let ok =
                    StretchBlt(self.mem, 0, 0, SAMPLED_W as i32, SAMPLED_H as i32, self.screen, 0, 0, w, h, SRCCOPY);
                GdiFlush();
                ok != 0
            };
            if !ok {
                return false;
            }
            let px = unsafe { std::slice::from_raw_parts(self.bits, SAMPLED_W * SAMPLED_H * 4) };
            grid.resize(GRID_W * GRID_H, [0.0; 3]);
            for (i, cell) in grid.iter_mut().enumerate() {
                let (gx, gy) = (i % GRID_W, i / GRID_W);
                let mut sum = [0u32; 3];
                for sy in 0..SAMPLES {
                    let row = (gy * SAMPLES + sy) * SAMPLED_W + gx * SAMPLES;
                    for p in px[row * 4..(row + SAMPLES) * 4].as_chunks::<4>().0 {
                        sum[0] += p[2] as u32;
                        sum[1] += p[1] as u32;
                        sum[2] += p[0] as u32;
                    }
                }
                let n = (SAMPLES * SAMPLES * 255) as f32;
                *cell = sum.map(|v| v as f32 / n);
            }
            true
        }
    }

    impl Drop for ScreenGrab {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.mem, self.previous);
                DeleteObject(self.bitmap);
                DeleteDC(self.mem);
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }

    /// Notices keys going down. Only which key, never what is typed: the key
    /// becomes a position on the canvas right away.
    pub struct KeyWatch {
        down: [bool; 256],
    }

    impl Default for KeyWatch {
        fn default() -> Self {
            // Keys already held when watching starts don't count as presses.
            let mut down = [false; 256];
            for (vk, d) in down.iter_mut().enumerate() {
                *d = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
            }
            KeyWatch { down }
        }
    }

    impl KeyWatch {
        /// Keys pressed since the last call, by OpenRGB LED name (`None` for keys
        /// without one).
        pub fn pressed(&mut self) -> Vec<Option<&'static str>> {
            let mut out = Vec::new();
            // Skip mouse buttons and the either-side Shift, Ctrl and Alt codes
            // (their left and right codes are read instead).
            for vk in 0x08u8..=0xFE {
                if matches!(vk, 0x10..=0x12) {
                    continue;
                }
                let state = unsafe { GetAsyncKeyState(vk as i32) } as u16;
                let is_down = state & 0x8000 != 0;
                // Bit 0: pressed since the last check, which catches taps shorter than a frame.
                let tapped = state & 1 != 0;
                if (is_down || tapped) && !self.down[vk as usize] {
                    out.push(key_name(vk));
                }
                self.down[vk as usize] = is_down;
            }
            out
        }
    }
}

/// The sound playing, read from the default output device (WASAPI loopback) on
/// a thread of its own.
#[cfg(windows)]
mod audio {
    use super::{Leveler, Levels, band_strengths};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows_sys::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::core::{GUID, HRESULT};

    const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
    const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
    const IID_IAUDIO_CLIENT: GUID = GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
    const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID::from_u128(0xc8adbd64_e71e_48a0_a4de_185c395cd317);
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 2;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    /// Samples per analysis: about 43 ms at 48 kHz, enough to tell bass notes apart.
    const WINDOW: usize = 2048;

    // Positions in the interfaces' function tables.
    const RELEASE: usize = 2;
    const GET_DEFAULT_AUDIO_ENDPOINT: usize = 4;
    const ACTIVATE: usize = 3;
    const INITIALIZE: usize = 3;
    const GET_MIX_FORMAT: usize = 8;
    const START: usize = 10;
    const STOP: usize = 11;
    const GET_SERVICE: usize = 14;
    const GET_BUFFER: usize = 3;
    const RELEASE_BUFFER: usize = 4;
    const GET_NEXT_PACKET_SIZE: usize = 5;

    #[repr(C)]
    struct WaveFormat {
        tag: u16,
        channels: u16,
        rate: u32,
        bytes_per_sec: u32,
        block_align: u16,
        bits: u16,
        extra: u16,
        // WAVEFORMATEXTENSIBLE continues here when tag is EXTENSIBLE.
        valid_bits: u16,
        channel_mask: u32,
        sub_format: GUID,
    }

    unsafe fn method<T: Copy>(obj: *mut c_void, index: usize) -> T {
        unsafe {
            let table = *(obj as *const *const usize);
            std::mem::transmute_copy(&*table.add(index))
        }
    }

    unsafe fn release(obj: *mut c_void) {
        if !obj.is_null() {
            unsafe { method::<unsafe extern "system" fn(*mut c_void) -> u32>(obj, RELEASE)(obj) };
        }
    }

    pub struct Meter {
        levels: Arc<Mutex<Levels>>,
        stop: Arc<AtomicBool>,
    }

    impl Meter {
        pub fn start() -> Meter {
            let levels = Arc::new(Mutex::new(Levels::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let (l, s) = (levels.clone(), stop.clone());
            let _ = std::thread::Builder::new().name("audio".into()).spawn(move || {
                let mut warned = false;
                while !s.load(Ordering::Relaxed) {
                    // Runs until the device goes away (headphones unplugged, say);
                    // then picks up the new default device.
                    if let Err(e) = unsafe { listen(&l, &s) }
                        && !warned
                    {
                        log!("Can't hear the sound playing ({e}); trying again every few seconds.");
                        warned = true;
                    }
                    *l.lock().unwrap_or_else(|e| e.into_inner()) = Levels::default();
                    for _ in 0..30 {
                        if s.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });
            Meter { levels, stop }
        }

        pub fn levels(&self) -> Levels {
            *self.levels.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    impl Drop for Meter {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Captures and analyses the sound until `stop` is set or the device fails.
    unsafe fn listen(levels: &Mutex<Levels>, stop: &AtomicBool) -> Result<(), String> {
        unsafe {
            let init = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
            let mut objs: Vec<*mut c_void> = Vec::new();
            let mut format: *mut WaveFormat = std::ptr::null_mut();
            let result = (|| -> Result<(), String> {
                let check = |hr: HRESULT, what: &str| if hr < 0 { Err(format!("{what} failed, error {hr:#x}")) } else { Ok(()) };
                let mut enumerator: *mut c_void = std::ptr::null_mut();
                check(
                    CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut enumerator),
                    "finding sound devices",
                )?;
                objs.push(enumerator);
                let mut device: *mut c_void = std::ptr::null_mut();
                type GetDefault = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT;
                // Render (output) device, console role.
                check(method::<GetDefault>(enumerator, GET_DEFAULT_AUDIO_ENDPOINT)(enumerator, 0, 0, &mut device), "finding the speakers")?;
                objs.push(device);
                let mut client: *mut c_void = std::ptr::null_mut();
                type Activate = unsafe extern "system" fn(*mut c_void, *const GUID, u32, *const c_void, *mut *mut c_void) -> HRESULT;
                check(method::<Activate>(device, ACTIVATE)(device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, std::ptr::null(), &mut client), "opening the speakers")?;
                objs.push(client);
                type GetMixFormat = unsafe extern "system" fn(*mut c_void, *mut *mut WaveFormat) -> HRESULT;
                check(method::<GetMixFormat>(client, GET_MIX_FORMAT)(client, &mut format), "reading the sound format")?;
                let f = &*format;
                let float = f.tag == WAVE_FORMAT_IEEE_FLOAT
                    || (f.tag == WAVE_FORMAT_EXTENSIBLE && f.sub_format.data1 == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT.data1 && f.sub_format.data4 == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT.data4);
                let (channels, rate, bits) = (f.channels.max(1) as usize, f.rate as f32, f.bits);
                if !(float && bits == 32) && bits != 16 {
                    return Err(format!("unusual sound format ({bits}-bit)"));
                }
                type Initialize = unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const WaveFormat, *const GUID) -> HRESULT;
                // Shared mode, 100 ms buffer.
                check(
                    method::<Initialize>(client, INITIALIZE)(client, 0, AUDCLNT_STREAMFLAGS_LOOPBACK, 1_000_000, 0, format, std::ptr::null()),
                    "listening to the speakers",
                )?;
                let mut capture: *mut c_void = std::ptr::null_mut();
                type GetService = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
                check(method::<GetService>(client, GET_SERVICE)(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut capture), "listening to the speakers")?;
                objs.push(capture);
                type Simple = unsafe extern "system" fn(*mut c_void) -> HRESULT;
                check(method::<Simple>(client, START)(client), "starting to listen")?;

                type NextPacket = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
                type GetBuffer = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> HRESULT;
                type ReleaseBuffer = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
                let mut ring = vec![0.0f32; WINDOW];
                let mut pos = 0usize;
                let mut since = 0usize;
                let mut leveler = Leveler::default();
                let mut quiet_for = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                    let mut got = false;
                    loop {
                        let mut packet = 0u32;
                        check(method::<NextPacket>(capture, GET_NEXT_PACKET_SIZE)(capture, &mut packet), "reading sound")?;
                        if packet == 0 {
                            break;
                        }
                        let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                        check(
                            method::<GetBuffer>(capture, GET_BUFFER)(capture, &mut data, &mut frames, &mut flags, std::ptr::null_mut(), std::ptr::null_mut()),
                            "reading sound",
                        )?;
                        got = true;
                        for i in 0..frames as usize {
                            let mut sum = 0.0f32;
                            if flags & AUDCLNT_BUFFERFLAGS_SILENT == 0 && !data.is_null() {
                                for c in 0..channels {
                                    let at = i * channels + c;
                                    sum += if bits == 32 {
                                        *(data as *const f32).add(at)
                                    } else {
                                        *(data as *const i16).add(at) as f32 / 32768.0
                                    };
                                }
                            }
                            ring[pos] = sum / channels as f32;
                            pos = (pos + 1) % WINDOW;
                            since += 1;
                        }
                        check(method::<ReleaseBuffer>(capture, RELEASE_BUFFER)(capture, frames), "reading sound")?;
                    }
                    // Nothing playing: Windows sends no packets at all, so let the levels fall.
                    quiet_for = if got { 0 } else { quiet_for + 1 };
                    if since >= WINDOW / 2 || quiet_for >= 3 {
                        since = 0;
                        let samples: Vec<f32> = if quiet_for >= 3 {
                            vec![0.0; WINDOW]
                        } else {
                            (0..WINDOW).map(|i| ring[(pos + i) % WINDOW]).collect()
                        };
                        let out = leveler.feed(&band_strengths(&samples, rate));
                        *levels.lock().unwrap_or_else(|e| e.into_inner()) = out;
                    }
                }
                method::<Simple>(client, STOP)(client);
                Ok(())
            })();
            if !format.is_null() {
                CoTaskMemFree(format as *const c_void);
            }
            for o in objs.into_iter().rev() {
                release(o);
            }
            if init >= 0 {
                CoUninitialize();
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lands_in_its_band() {
        let rate = 48_000.0;
        let tone = |hz: f32| -> Vec<f32> {
            (0..2048).map(|i| (std::f32::consts::TAU * hz * i as f32 / rate).sin()).collect()
        };
        let low = band_strengths(&tone(80.0), rate);
        let high = band_strengths(&tone(8_000.0), rate);
        let loudest = |b: &[f32; BANDS]| (0..BANDS).max_by(|&i, &j| b[i].total_cmp(&b[j])).unwrap();
        assert!(loudest(&low) <= 3, "80 Hz in band {} (bass is bands 0-3)", loudest(&low));
        assert!(loudest(&high) >= 11, "8 kHz in band {}", loudest(&high));

        let mut l = Leveler::default();
        let mut levels = Levels::default();
        for _ in 0..10 {
            levels = l.feed(&low);
        }
        assert!(levels.bass > 0.6 && levels.treble < 0.3, "{levels:?}");
        for _ in 0..60 {
            levels = l.feed(&[0.0; BANDS]);
        }
        assert!(levels.level < 0.05, "silence falls back: {levels:?}");
    }

    #[test]
    fn screen_colors_blend_between_cells() {
        let s = InputState {
            screen: (0..GRID_W * GRID_H).map(|i| if i % GRID_W < GRID_W / 2 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }).collect(),
            ..Default::default()
        };
        assert_eq!(s.screen_color(0.0, 0.5), [1.0, 0.0, 0.0]);
        assert_eq!(s.screen_color(1.0, 0.5), [0.0, 0.0, 1.0]);
        let mid = s.screen_color(0.5, 0.5);
        assert!(mid[0] > 0.2 && mid[2] > 0.2, "{mid:?}");
    }

    #[test]
    fn keys_have_openrgb_names() {
        assert_eq!(key_name(0x41), Some("Key: A"));
        assert_eq!(key_name(0x70), Some("Key: F1"));
        assert_eq!(key_name(0x61), Some("Key: Number Pad 1"));
        assert_eq!(key_name(0xA0), Some("Key: Left Shift"));
        assert_eq!(key_name(0x01), None);
    }
}

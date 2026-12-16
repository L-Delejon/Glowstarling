//! The little screen on keyboards like the SteelSeries Apex Pro. While a game is in
//! front: frames per second and CPU and GPU temperatures (from MSI Afterburner, see
//! `crate::game_stats`). Otherwise the song playing (title and artist), or else
//! WoW's class and whether you're in combat, or else the effect name.
//!
//! OpenRGB can't draw on these screens, so the text goes through SteelSeries GG's
//! GameSense server on this PC (its address is in GG's `coreProps.json`). Text too
//! long for the screen scrolls. When the lights are off, or the setting is off,
//! the screen goes back to GG's own.

use crate::config::Config;
use crate::engine::{Control, GameStatus};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// Letters that fit on one line of a 128x40 screen.
const LINE_WIDTH: usize = 15;
/// How often the text moves one letter while scrolling.
const TICK: Duration = Duration::from_millis(300);
/// Ticks a long line rests at its start before scrolling (again).
const REST_TICKS: usize = 8;
/// Put between the end of a scrolling line and its start coming round again.
const GAP: &str = "     ";
/// GG gives the screen back after this long without hearing from us.
const GG_TIMEOUT_MS: u32 = 15_000;
/// So we send something at least this often.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// After GG doesn't answer, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(10);
/// How often the playing song and the settings are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

const GAME: &str = "GLOWSTARLING";
const EVENT: &str = "SCREEN";

/// Shows the song, game or effect on the keyboard's screen until `control.quit`.
/// Runs on a thread of its own.
pub fn run(control: Arc<Control>, config_path: PathBuf) {
    let mut setting = Setting::new(config_path);
    let mut media = media::Watch::default();
    let mut gg = GameSense::default();
    let mut top = Scroll::default();
    let mut bottom = Scroll::default();
    let mut lines: Option<(String, String)> = None;
    let mut last_look: Option<Instant> = None;

    while !control.quit.load(Ordering::Relaxed) {
        if last_look.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
            last_look = Some(Instant::now());
            let away = control.lights_off.load(Ordering::Relaxed)
                || control.locked.load(Ordering::Relaxed)
                || control.asleep.load(Ordering::Relaxed);
            lines = if setting.on() && !away {
                Some(if let Some(stats) = crate::game_stats::read() {
                    stats_lines(&stats)
                } else if let Some(song) = media.playing() {
                    (song.title, song.artist)
                } else {
                    idle_lines(&control)
                })
            } else {
                None
            };
        }
        match &lines {
            Some((t, b)) => {
                let frame = (top.show(t), bottom.show(b));
                gg.show(&frame.0, &frame.1);
            }
            None => gg.release(),
        }
        std::thread::sleep(TICK);
    }
    gg.release();
}

/// "FPS 118" over "CPU 61° GPU 51°"; a temperature Afterburner doesn't share is left out.
fn stats_lines(stats: &crate::game_stats::GameStats) -> (String, String) {
    let temp = |label: &str, t: Option<f32>| t.map(|t| format!("{label} {:.0}°", t));
    let temps: Vec<String> = [temp("CPU", stats.cpu_temp), temp("GPU", stats.gpu_temp)].into_iter().flatten().collect();
    (format!("FPS {:.0}", stats.fps), temps.join(" "))
}

/// With no music: the game in front, or else the effect name.
fn idle_lines(control: &Control) -> (String, String) {
    let status = control.status();
    if let Some(game) = status.games.first() {
        return game_lines(game);
    }
    (status.effects.into_iter().next().unwrap_or_else(|| "Glowstarling".into()), String::new())
}

/// "WoW - Warlock" over "In combat", from the game's summary ("warlock, in combat").
fn game_lines(game: &GameStatus) -> (String, String) {
    let name = crate::games::info(game.id).map_or(game.id, |g| g.short_name);
    match game.summary.split_once(", ") {
        Some((who, state)) => (format!("{name} - {}", words(who)), capitalized(state)),
        None => (name.to_string(), capitalized(&game.summary)),
    }
}

/// "death_knight" as "Death Knight".
fn words(id: &str) -> String {
    id.split(['_', ' ']).filter(|w| !w.is_empty()).map(capitalized).collect::<Vec<_>>().join(" ")
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// `keyboard_screen` from the config file, read again when the file changes.
struct Setting {
    path: PathBuf,
    modified: Option<SystemTime>,
    on: bool,
}

impl Setting {
    fn new(path: PathBuf) -> Setting {
        Setting { path, modified: None, on: true }
    }

    fn on(&mut self) -> bool {
        let modified = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if modified != self.modified {
            self.modified = modified;
            if let Ok(c) = Config::load(&self.path) {
                self.on = c.keyboard_screen;
            }
        }
        self.on
    }
}

/// One line of text, scrolling when it's longer than the screen is wide.
#[derive(Default)]
struct Scroll {
    text: String,
    step: usize,
}

impl Scroll {
    /// What the line shows now; each call moves a long line on by one tick.
    fn show(&mut self, text: &str) -> String {
        if text != self.text {
            self.text = text.to_string();
            self.step = 0;
        }
        let shown = window(text, self.step);
        self.step = self.step.wrapping_add(1);
        shown
    }
}

/// The part of `text` shown at tick `step`: all of it if it fits, otherwise
/// `LINE_WIDTH` letters going round, resting at the start each time.
fn window(text: &str, step: usize) -> String {
    let letters: Vec<char> = text.chars().collect();
    if letters.len() <= LINE_WIDTH {
        return text.to_string();
    }
    let round: Vec<char> = letters.iter().copied().chain(GAP.chars()).collect();
    let pos = step % (round.len() + REST_TICKS);
    let start = pos.saturating_sub(REST_TICKS);
    round.iter().cycle().skip(start).take(LINE_WIDTH).collect()
}

/// Keeps out what GG's screen can't show (line breaks, tabs, other control characters).
fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

/// Talks to SteelSeries GG's GameSense server.
#[derive(Default)]
struct GameSense {
    /// GG's address, once it answered and our screen event is set up there.
    ready: Option<String>,
    /// The lines GG shows now, and when they were sent.
    sent: Option<((String, String), Instant)>,
    /// When GG last didn't answer.
    failed: Option<Instant>,
    value: u32,
}

impl GameSense {
    fn show(&mut self, top: &str, bottom: &str) {
        let lines = (top.to_string(), bottom.to_string());
        if let Some((s, at)) = &self.sent
            && *s == lines
            && at.elapsed() < HEARTBEAT
        {
            return;
        }
        let Some(address) = self.connect() else { return };
        // A new value each time, so GG never takes it for the same event again.
        self.value = (self.value + 1) % 100;
        let body = serde_json::json!({
            "game": GAME,
            "event": EVENT,
            "data": { "value": self.value, "frame": { "top": lines.0, "bottom": lines.1 } },
        });
        if post(&address, "/game_event", &body).is_ok() {
            self.sent = Some((lines, Instant::now()));
        } else {
            self.lost();
        }
    }

    /// Gives the screen back to GG.
    fn release(&mut self) {
        if self.sent.take().is_some()
            && let Some(address) = &self.ready
        {
            let _ = post(address, "/stop_game", &serde_json::json!({ "game": GAME }));
        }
    }

    /// GG's address, setting our screen up there first if needed.
    fn connect(&mut self) -> Option<String> {
        if let Some(a) = &self.ready {
            return Some(a.clone());
        }
        if self.failed.is_some_and(|t| t.elapsed() < RETRY) {
            return None;
        }
        let address = gg_address();
        let set_up = address.as_deref().is_some_and(|a| set_up(a).is_ok());
        if set_up {
            log!("Showing on the keyboard screen through SteelSeries GG.");
            self.ready = address;
            self.failed = None;
        } else {
            self.failed = Some(Instant::now());
        }
        self.ready.clone()
    }

    fn lost(&mut self) {
        log!("SteelSeries GG stopped answering; will try again.");
        self.ready = None;
        self.sent = None;
        self.failed = Some(Instant::now());
    }
}

/// Tells GG about Glowstarling and the screen it draws: two lines, the top in bold.
fn set_up(address: &str) -> std::io::Result<()> {
    post(
        address,
        "/game_metadata",
        &serde_json::json!({
            "game": GAME,
            "game_display_name": "Glowstarling",
            "developer": "Glowstarling",
            "deinitialize_timer_length_ms": GG_TIMEOUT_MS,
        }),
    )?;
    post(
        address,
        "/bind_game_event",
        &serde_json::json!({
            "game": GAME,
            "event": EVENT,
            "value_optional": true,
            "handlers": [{
                "device-type": "screened-128x40",
                "zone": "one",
                "mode": "screen",
                "datas": [{
                    "lines": [
                        { "has-text": true, "context-frame-key": "top", "bold": true },
                        { "has-text": true, "context-frame-key": "bottom" },
                    ],
                    "length-millis": 0,
                }],
            }],
        }),
    )
}

/// GG's GameSense address (like `127.0.0.1:51248`), if GG is running.
fn gg_address() -> Option<String> {
    let dir = std::env::var_os("PROGRAMDATA")?;
    let file = Path::new(&dir).join("SteelSeries").join("SteelSeries Engine 3").join("coreProps.json");
    address_in(&std::fs::read_to_string(file).ok()?)
}

/// The address in `coreProps.json`; only one on this PC is accepted.
fn address_in(core_props: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(core_props).ok()?;
    let address = v["address"].as_str()?;
    let addr: std::net::SocketAddr = address.parse().ok()?;
    addr.ip().is_loopback().then(|| address.to_string())
}

/// Sends `body` to GG; Ok when it answers 200.
fn post(address: &str, path: &str, body: &serde_json::Value) -> std::io::Result<()> {
    use std::io::{Error, Read, Write};
    let addr: std::net::SocketAddr = address.parse().map_err(Error::other)?;
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    let mut answer = [0u8; 16];
    let mut got = 0;
    while got < answer.len() {
        match stream.read(&mut answer[got..])? {
            0 => break,
            n => got += n,
        }
    }
    if answer[..got].starts_with(b"HTTP/1.1 200") || answer[..got].starts_with(b"HTTP/1.0 200") {
        Ok(())
    } else {
        Err(Error::other(format!("GG answered {}", String::from_utf8_lossy(&answer[..got]).trim())))
    }
}

pub struct Song {
    pub title: String,
    pub artist: String,
}

#[cfg(windows)]
mod media {
    use super::{Song, clean};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
    };

    /// What Windows' media controls (the ones over the volume flyout) say is playing:
    /// Spotify, a browser tab, and so on.
    #[derive(Default)]
    pub struct Watch {
        manager: Option<Manager>,
        com: bool,
    }

    impl Watch {
        /// The song playing now, if any (paused doesn't count).
        pub fn playing(&mut self) -> Option<Song> {
            if !self.com {
                // Windows' media controls need COM on this thread.
                unsafe {
                    windows_sys::Win32::System::Com::CoInitializeEx(
                        std::ptr::null(),
                        windows_sys::Win32::System::Com::COINIT_MULTITHREADED as u32,
                    )
                };
                self.com = true;
            }
            if self.manager.is_none() {
                self.manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
            }
            let manager = self.manager.as_ref()?;
            let song = Self::find(manager);
            if song.is_err() {
                self.manager = None; // asked again next time
            }
            song.ok().flatten()
        }

        fn find(manager: &Manager) -> windows::core::Result<Option<Song>> {
            // The one Windows shows first, if it plays; otherwise any that plays.
            if let Ok(current) = manager.GetCurrentSession()
                && let Some(song) = Self::song(&current)?
            {
                return Ok(Some(song));
            }
            for session in manager.GetSessions()? {
                if let Some(song) = Self::song(&session)? {
                    return Ok(Some(song));
                }
            }
            Ok(None)
        }

        fn song(session: &Session) -> windows::core::Result<Option<Song>> {
            if session.GetPlaybackInfo()?.PlaybackStatus()? != PlaybackStatus::Playing {
                return Ok(None);
            }
            let props = session.TryGetMediaPropertiesAsync()?.join()?;
            let title = clean(&props.Title()?.to_string());
            if title.is_empty() {
                return Ok(None);
            }
            Ok(Some(Song { title, artist: clean(&props.Artist()?.to_string()) }))
        }
    }
}

#[cfg(not(windows))]
mod media {
    #[derive(Default)]
    pub struct Watch;
    impl Watch {
        pub fn playing(&mut self) -> Option<super::Song> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_lines_stay_put() {
        assert_eq!(window("Queen", 0), "Queen");
        assert_eq!(window("Queen", 57), "Queen");
    }

    #[test]
    fn long_lines_rest_then_scroll_round() {
        let text = "Bohemian Rhapsody";
        for step in 0..=REST_TICKS {
            assert_eq!(window(text, step), "Bohemian Rhapso");
        }
        assert_eq!(window(text, REST_TICKS + 1), "ohemian Rhapsod");
        let round = text.chars().count() + GAP.len();
        // Back at the start after one round, and resting again.
        assert_eq!(window(text, round + REST_TICKS), "Bohemian Rhapso");
        assert_eq!(window(text, round + REST_TICKS + 1), "Bohemian Rhapso");
        // Near the end, the start comes round after the gap.
        assert_eq!(window(text, REST_TICKS + round - 7), "dy     Bohemian");
    }

    #[test]
    fn scroll_starts_over_for_new_text() {
        let mut s = Scroll::default();
        for _ in 0..20 {
            s.show("Bohemian Rhapsody");
        }
        assert_eq!(s.show("Another One Bites the Dust"), "Another One Bit");
    }

    #[test]
    fn letters_are_counted_not_bytes() {
        assert_eq!(window("Beyoncé", 0), "Beyoncé");
        assert_eq!(window("Sigur Rós — Hoppípolla", 0).chars().count(), LINE_WIDTH);
    }

    #[test]
    fn the_game_shows_its_name_class_and_state() {
        let game = |summary: &str| GameStatus { id: "wow", summary: summary.into(), variant: None };
        assert_eq!(game_lines(&game("warlock, in combat")), ("WoW - Warlock".into(), "In combat".into()));
        assert_eq!(game_lines(&game("death_knight, out of combat")), ("WoW - Death Knight".into(), "Out of combat".into()));
        assert_eq!(game_lines(&game("loading")), ("WoW".into(), "Loading".into()));
    }

    #[test]
    fn game_stats_fit_the_screen() {
        use crate::game_stats::GameStats;
        let stats = GameStats { fps: 117.6, cpu_temp: Some(61.0), gpu_temp: Some(51.4) };
        let (top, bottom) = stats_lines(&stats);
        assert_eq!((top.as_str(), bottom.as_str()), ("FPS 118", "CPU 61° GPU 51°"));
        assert!(bottom.chars().count() <= LINE_WIDTH);
        let no_cpu = GameStats { cpu_temp: None, ..stats };
        assert_eq!(stats_lines(&no_cpu).1, "GPU 51°");
        let no_temps = GameStats { cpu_temp: None, gpu_temp: None, ..stats };
        assert_eq!(stats_lines(&no_temps).1, "");
    }

    #[test]
    fn control_characters_are_kept_out() {
        assert_eq!(clean(" Live\r\nat Wembley\t"), "Live  at Wembley");
    }

    #[test]
    fn only_a_local_gg_address_is_used() {
        assert_eq!(address_in(r#"{"address":"127.0.0.1:59010"}"#).as_deref(), Some("127.0.0.1:59010"));
        assert_eq!(address_in(r#"{"address":"10.0.0.5:59010"}"#), None);
        assert_eq!(address_in(r#"{"address":"localhost"}"#), None);
        assert_eq!(address_in("not json"), None);
    }
}

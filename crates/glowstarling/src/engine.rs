//! The lighting loop: render effects onto LED positions and push changes to OpenRGB.
//!
//! Resource rules:
//! - Animated effects run at the configured fps; nothing else wakes the loop.
//! - When every effect is static and no game needs reading, colors are sent
//!   once and the loop only wakes twice a second to check for config/device changes.
//! - A device is sent when its colors change, and otherwise refreshed once a
//!   second: some controllers (Corsair, for example) fall back to their built-in
//!   effect when updates stop, and other programs may overwrite the colors.

use crate::config::{Config, EffectRef};
use crate::effects::{self, Effect};
use crate::inputs::{InputState, Inputs, KeyMap, Needs};
use crate::layout::{LedPos, Rect, led_positions};
use crate::games::{self, GameInfo, Games};
use anyhow::{Context, Result};
use openrgb_sdk::{Client, Color, Controller};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Lets another thread (the tray app) steer a running engine and see how it is doing.
#[derive(Default)]
pub struct Control {
    /// Stop the engine; `run` returns soon after.
    pub quit: AtomicBool,
    /// Show black on every device instead of the effect.
    pub lights_off: AtomicBool,
    /// Set the devices up again (after Windows wakes up, for example).
    pub rebuild: AtomicBool,
    /// The PC is locked, or about to sleep: lights go off if the config says so.
    pub locked: AtomicBool,
    pub asleep: AtomicBool,
    /// The lights were last sent off (black), so it is safe to let Windows sleep.
    pub dark: AtomicBool,
    pub status: Mutex<Status>,
    /// One device (by preview slot) shows white for a moment, to judge its color balance.
    white_test: Mutex<Option<(usize, Instant)>>,
    /// Every device OpenRGB reports, with its place on the canvas.
    pub layout: Mutex<Vec<DeviceInfo>>,
    preview: Mutex<Preview>,
}

/// A device as the settings page shows it.
#[derive(Clone, Debug, serde::Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub location: String,
    pub kind: &'static str,
    /// The `match` (and `location`) of the config entry that applies, if any.
    pub config_match: Option<String>,
    pub config_location: Option<String>,
    /// Another device has the same name, so the config needs its location.
    pub duplicate_name: bool,
    pub enabled: bool,
    /// Has its own position in the config (otherwise it is stacked automatically).
    pub placed: bool,
    pub rect: Rect,
    /// LED positions inside the device, 0.0 to 1.0.
    pub leds: Vec<[f32; 2]>,
    /// Index into the preview colors; `None` for devices Glowstarling leaves alone.
    pub slot: Option<usize>,
    /// The device's own brightness and color balance (red, green, blue), 0.0 to 1.0.
    pub brightness: f32,
    pub balance: [f32; 3],
}

#[derive(Default)]
struct Preview {
    wanted_until: Option<Instant>,
    colors: Vec<Vec<[u8; 3]>>,
}

/// How long the engine keeps copying colors after the settings page last asked.
const PREVIEW_FOR: Duration = Duration::from_secs(2);
/// How long a device shows white after its color balance was touched.
const WHITE_TEST_FOR: Duration = Duration::from_secs(3);

/// A game being played, as the tray and the settings page show it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct GameStatus {
    pub id: &'static str,
    /// What is going on: "warlock, in combat".
    pub summary: String,
    /// The variant played (a WoW class).
    pub variant: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub devices: usize,
    /// Effect names in use, the default effect first.
    pub effects: Vec<String>,
    /// The games in front and being read.
    pub games: Vec<GameStatus>,
    /// The last problem worth showing, cleared when things work again.
    pub problem: Option<String>,
    /// Effects that stopped after an error while running. They start again
    /// when the config or the effects folder changes, or on `rebuild`.
    pub failed_effects: Vec<FailedEffect>,
}

/// An effect that stopped after an error, as the tray and settings page show it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FailedEffect {
    pub id: String,
    pub name: String,
    /// What went wrong, with the line in the script (`fire:12: ...`).
    pub error: String,
}

impl Control {
    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub fn layout(&self) -> Vec<DeviceInfo> {
        self.layout.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The colors last shown, per device slot. Asking keeps the copies coming for a while.
    pub fn preview(&self) -> Vec<Vec<[u8; 3]>> {
        let mut p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        p.wanted_until = Some(Instant::now() + PREVIEW_FOR);
        p.colors.clone()
    }

    /// Shows white on the device in preview slot `slot` for a few seconds.
    pub fn test_white(&self, slot: usize) {
        *self.white_test.lock().unwrap_or_else(|e| e.into_inner()) = Some((slot, Instant::now() + WHITE_TEST_FOR));
    }

    fn white_slot(&self, now: Instant) -> Option<usize> {
        let mut w = self.white_test.lock().unwrap_or_else(|e| e.into_inner());
        match *w {
            Some((slot, until)) if now < until => Some(slot),
            _ => {
                *w = None;
                None
            }
        }
    }

    fn publish_colors(&self, devices: &[Device], now: Instant) {
        let mut p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        if p.wanted_until.is_none_or(|t| now > t) {
            return;
        }
        p.colors = devices.iter().map(|d| d.colors.iter().map(|c| [c.r, c.g, c.b]).collect()).collect();
    }
}

const CLIENT_NAME: &str = "Glowstarling";
/// Shown while an effect can't start; cleared once one does.
const EFFECT_PROBLEM: &str = "an effect could not start (see the log)";
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
const IDLE_TICK: Duration = Duration::from_millis(500);
const CONFIG_CHECK_EVERY: Duration = Duration::from_secs(1);
const REFRESH_EVERY: Duration = Duration::from_secs(1);

struct Device {
    index: u32,
    name: String,
    type_name: &'static str,
    rect: Rect,
    positions: Vec<LedPos>,
    /// Red, green and blue multipliers: the device's own brightness and balance.
    gain: [f32; 3],
    colors: Vec<Color>,
    /// Colors last sent and when.
    sent: Option<(Vec<Color>, Instant)>,
}

struct Group {
    effect: Effect,
    devices: Vec<usize>,
    /// Why the effect stopped, once it failed: it isn't run again.
    error: Option<String>,
}

struct Takeover {
    game: &'static GameInfo,
    group: Group,
    /// Variant (WoW class) whose settings `group` was loaded with; "" for none.
    variant: &'static str,
}

struct Scene {
    devices: Vec<Device>,
    groups: Vec<Group>,
    /// Per game: its effect on every device, used instead of `groups` while you play.
    takeovers: Vec<Takeover>,
    all_static: bool,
    /// Games some effect in `groups` reads itself (enabled ones only).
    reads: Vec<&'static str>,
    /// Screen, sound or key presses some effect reads.
    needs: Needs,
    key_map: KeyMap,
    /// What those inputs show this frame.
    inputs: InputState,
    rendered_once: bool,
    info: Vec<DeviceInfo>,
}

/// Builds devices and effect groups for the current config and device list.
fn build_scene(cfg: &Config, controllers: &[Controller], effects_dir: &Path) -> Result<Scene> {
    // Pair each controller with its config entry (first match wins) and drop disabled ones.
    let chosen: Vec<(&Controller, Option<&crate::config::DeviceConfig>)> = controllers
        .iter()
        .map(|c| (c, cfg.device_for(&c.name, &c.location)))
        .filter(|(c, dc)| dc.is_none_or(|d| d.enabled) && !c.colors.is_empty())
        .collect();

    // Devices without a full position are stacked as full-width rows.
    let auto: Vec<usize> = chosen
        .iter()
        .enumerate()
        .filter(|(_, (_, dc))| !dc.is_some_and(|d| d.x.is_some() && d.y.is_some()))
        .map(|(i, _)| i)
        .collect();

    let mut devices = Vec::with_capacity(chosen.len());
    let mut groups: Vec<(EffectRef, Vec<usize>)> = Vec::new();
    for (i, (c, dc)) in chosen.iter().enumerate() {
        let rect = match dc {
            Some(d) if d.x.is_some() && d.y.is_some() => Rect {
                x: d.x.unwrap_or(0.0),
                y: d.y.unwrap_or(0.0),
                w: d.width.unwrap_or(1.0),
                h: d.height.unwrap_or(0.2),
            },
            _ => {
                let row = auto.iter().position(|&a| a == i).unwrap_or(0) as f32;
                let n = auto.len().max(1) as f32;
                Rect { x: 0.0, y: row / n, w: 1.0, h: 1.0 / n }
            }
        };
        let effect = dc.and_then(|d| d.effect.clone()).unwrap_or_else(|| cfg.effect.clone());
        match groups.iter_mut().find(|(e, _)| *e == effect) {
            Some((_, members)) => members.push(i),
            None => groups.push((effect, vec![i])),
        }
        let n = c.colors.len();
        devices.push(Device {
            index: c.index,
            name: c.name.clone(),
            type_name: kind_of(c),
            rect,
            positions: led_positions(c, rect),
            gain: dc.map_or([1.0; 3], |d| d.gain()),
            colors: vec![Color::BLACK; n],
            sent: None,
        });
    }

    // Where each keyboard key sits, for effects that light up key presses.
    let mut key_map = KeyMap::default();
    for ((c, _), dev) in chosen.iter().zip(&devices) {
        if kind_of(c) != "keyboard" {
            continue;
        }
        key_map.middle.get_or_insert((dev.rect.x + dev.rect.w / 2.0, dev.rect.y + dev.rect.h / 2.0));
        for (led, p) in c.leds.iter().zip(&dev.positions) {
            if led.name.starts_with("Key: ") {
                key_map.keys.entry(led.name.clone()).or_insert((p.x, p.y));
            }
        }
    }

    let mut info = Vec::with_capacity(controllers.len());
    for c in controllers {
        let dc = cfg.device_for(&c.name, &c.location);
        let slot = chosen.iter().position(|(cc, _)| std::ptr::eq(*cc, c));
        let rect = slot.map_or(Rect { x: 0.0, y: 0.0, w: 1.0, h: 0.1 }, |s| devices[s].rect);
        let leds = slot.map_or_else(Vec::new, |s| devices[s].positions.iter().map(|p| [p.lx, p.ly]).collect());
        info.push(DeviceInfo {
            name: c.name.clone(),
            location: c.location.clone(),
            kind: c.type_name(),
            config_match: dc.map(|d| d.name_match.clone()),
            config_location: dc.and_then(|d| d.location.clone()),
            duplicate_name: controllers.iter().filter(|o| o.name == c.name).count() > 1,
            enabled: dc.is_none_or(|d| d.enabled) && !c.colors.is_empty(),
            placed: dc.is_some_and(|d| d.x.is_some() && d.y.is_some()),
            rect,
            leds,
            slot,
            brightness: dc.and_then(|d| d.brightness).unwrap_or(1.0),
            balance: dc.map_or([1.0; 3], |d| [d.red.unwrap_or(1.0), d.green.unwrap_or(1.0), d.blue.unwrap_or(1.0)]),
        });
    }

    let mut built = Vec::with_capacity(groups.len());
    for (eref, members) in groups {
        let src = effects::find(effects_dir, &eref.name)?;
        let effect = Effect::load(&src, &eref.params)?;
        built.push(Group { effect, devices: members, error: None });
    }

    let mut reads: Vec<&'static str> = Vec::new();
    for id in built.iter().flat_map(|g| g.effect.reads_games()) {
        if !reads.contains(&id) && cfg.game(id).enabled {
            reads.push(id);
        }
    }

    // A game takes over every device while you play, unless every device shows
    // its effect already.
    let mut takeovers = Vec::new();
    for &game in games::ALL {
        let gc = cfg.game(game.id);
        let showing_already = built.iter().all(|g| g.effect.id == game.effect);
        if gc.enabled && gc.takeover && !showing_already && !devices.is_empty() {
            let src = effects::find(effects_dir, game.effect)?;
            let effect = Effect::load(&src, &gc.params_for(game, ""))?;
            let group = Group { effect, devices: (0..devices.len()).collect(), error: None };
            takeovers.push(Takeover { game, group, variant: "" });
        }
    }

    let all_static = built.iter().all(|g| g.effect.is_static);
    let needs =
        built.iter().chain(takeovers.iter().map(|t| &t.group)).fold(Needs::default(), |n, g| n.union(g.effect.needs));
    Ok(Scene {
        devices,
        groups: built,
        takeovers,
        all_static,
        reads,
        needs,
        key_map,
        inputs: InputState::default(),
        rendered_once: false,
        info,
    })
}

/// The device type effects see. A device with key-named LEDs is a keyboard,
/// whatever OpenRGB calls it, so it gets keyboard looks (WoW's health and power bars).
fn kind_of(c: &Controller) -> &'static str {
    if c.leds.iter().any(|l| l.name.starts_with("Key: ")) { "keyboard" } else { c.type_name() }
}

impl Scene {
    /// A scene that drives nothing: what's left when the effects can't be set up.
    fn empty() -> Scene {
        Scene {
            devices: vec![],
            groups: vec![],
            takeovers: vec![],
            all_static: true,
            reads: vec![],
            needs: Needs::default(),
            key_map: KeyMap::default(),
            inputs: InputState::default(),
            rendered_once: true,
            info: vec![],
        }
    }

    /// Whether game `id` needs reading: an effect reads it, or it may take over.
    fn reads_game(&self, id: &str) -> bool {
        self.reads.contains(&id) || self.takeovers.iter().any(|t| t.game.id == id)
    }

    /// Loads each game's effect again with the settings of the variant (WoW
    /// class) being played, if it has its own.
    fn use_variants(&mut self, cfg: &Config, effects_dir: &Path, games: &Games) {
        for t in &mut self.takeovers {
            let Some(variant) = games.get(t.game.id).filter(|g| g.active()).and_then(|g| g.variant()) else {
                continue;
            };
            if variant == t.variant {
                continue;
            }
            let gc = cfg.game(t.game.id);
            let had_own = gc.has_own(t.game, t.variant);
            t.variant = variant;
            if !had_own && !gc.has_own(t.game, variant) {
                continue; // same settings either way
            }
            let name = t.game.short_name;
            match effects::find(effects_dir, t.game.effect)
                .and_then(|src| Effect::load(&src, &gc.params_for(t.game, variant)))
            {
                Ok(effect) => {
                    log!("{name}: using the settings for {variant}.");
                    t.group.effect = effect;
                    t.group.error = None;
                }
                Err(e) => log!("{name}: could not load the settings for {variant}: {e:#}"),
            }
        }
    }

    /// The game whose effect is showing instead of the normal effects: the first
    /// one being played.
    fn takeover(&self, games: &Games) -> Option<&Takeover> {
        self.takeovers.iter().find(|t| t.group.error.is_none() && games.active(t.game.id))
    }

    /// Frames per second needed now: the fastest effect showing, at most `max`.
    fn fps(&self, games: &Games, max: u32) -> u32 {
        let showing: Vec<&Group> = match self.takeover(games) {
            Some(t) => vec![&t.group],
            None => self.groups.iter().collect(),
        };
        showing.iter().filter(|g| !g.effect.is_static).map(|g| g.effect.fps.unwrap_or(max)).max().unwrap_or(max).min(max)
    }

    /// Whether colors change from frame to frame right now.
    fn animated(&self, games: &Games) -> bool {
        !self.all_static || !self.reads.is_empty() || self.takeover(games).is_some()
    }

    /// The effects that stopped after an error.
    fn failed(&self) -> Vec<FailedEffect> {
        let groups = self.groups.iter().chain(self.takeovers.iter().map(|t| &t.group));
        groups
            .filter_map(|g| {
                let error = g.error.as_ref()?;
                Some(FailedEffect { id: g.effect.id.clone(), name: g.effect.name.clone(), error: error.clone() })
            })
            .collect()
    }

    fn render(&mut self, t: f64, dt: f64, games: &Games, brightness: f32) {
        let showing = self.takeover(games).map(|tk| tk.game.id);
        match showing {
            Some(id) => {
                if let Some(tk) = self.takeovers.iter_mut().find(|tk| tk.game.id == id) {
                    render_group(&mut tk.group, &mut self.devices, t, dt, games, &self.inputs, brightness);
                }
            }
            None => {
                for g in &mut self.groups {
                    render_group(g, &mut self.devices, t, dt, games, &self.inputs, brightness);
                }
            }
        }
        self.rendered_once = true;
    }

    /// Sends devices whose colors changed, or that are due for a refresh.
    fn send(&mut self, client: &mut Client, now: Instant) -> Result<usize> {
        let mut sent = 0;
        for dev in &mut self.devices {
            if let Some((prev, at)) = &dev.sent
                && prev[..] == dev.colors[..]
                && now.duration_since(*at) < REFRESH_EVERY
            {
                continue;
            }
            client.update_leds(dev.index, &dev.colors).with_context(|| format!("updating {}", dev.name))?;
            match &mut dev.sent {
                Some((prev, at)) => {
                    prev.copy_from_slice(&dev.colors);
                    *at = now;
                }
                None => dev.sent = Some((dev.colors.clone(), now)),
            }
            sent += 1;
        }
        Ok(sent)
    }
}

fn render_group(
    g: &mut Group,
    devices: &mut [Device],
    t: f64,
    dt: f64,
    games: &Games,
    inputs: &InputState,
    brightness: f32,
) {
    if g.error.is_some() {
        return;
    }
    let result = (|| -> Result<()> {
        g.effect.begin_frame(t, dt, games, inputs)?;
        for &d in &g.devices {
            let dev = &mut devices[d];
            g.effect.set_device_type(dev.type_name)?;
            let [gr, ggn, gb] = dev.gain;
            let color = |[r, gg, b]: [f32; 3]| {
                Color::new(to_byte(r * gr, brightness), to_byte(gg * ggn, brightness), to_byte(b * gb, brightness))
            };
            if g.effect.uniform {
                if let Some(p) = dev.positions.first() {
                    dev.colors.fill(color(g.effect.pixel(*p)?));
                }
            } else {
                for (out, p) in dev.colors.iter_mut().zip(&dev.positions) {
                    *out = color(g.effect.pixel(*p)?);
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        log!("Effect {:?} stopped after an error: {e:#}", g.effect.name);
        g.error = Some(short_error(&format!("{e:#}")));
    }
}

/// An effect's error for showing: without Lua's stack traceback, with script
/// names as `fire:12` instead of `[string "fire"]:12`, and not too long.
fn short_error(e: &str) -> String {
    let mut e = e.split("\nstack traceback").next().unwrap_or(e).trim().to_string();
    while let Some(start) = e.find("[string \"")
        && let Some(len) = e[start + 9..].find("\"]")
    {
        let name = e[start + 9..start + 9 + len].to_string();
        e.replace_range(start..start + 9 + len + 2, &name);
    }
    if e.chars().count() > 300 { e.chars().take(300).chain("...".chars()).collect() } else { e.to_string() }
}

fn to_byte(v: f32, brightness: f32) -> u8 {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    (v * brightness * 255.0 + 0.5) as u8
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Newest change among the user's effect files (and the folder itself, for deletions).
fn effects_mtime(dir: &Path) -> Option<SystemTime> {
    let files = std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.metadata().and_then(|m| m.modified()).ok());
    files.chain(mtime(dir)).max()
}

struct Connection {
    client: Client,
    controllers: Vec<Controller>,
}

fn connect(cfg: &Config) -> Result<Connection> {
    let mut client = Client::connect(cfg.openrgb.as_str(), CLIENT_NAME)?;
    let mut controllers = client.controllers()?;
    if apply_zone_sizes(cfg, &mut client, &controllers)? {
        controllers = client.controllers()?;
        // Resizing makes OpenRGB announce a device list change; it is ours, so skip it.
        std::thread::sleep(Duration::from_millis(200));
        let _ = client.poll_device_list_changed();
    }
    Ok(Connection { client, controllers })
}

/// Gives resizable zones the LED counts from the config. Returns whether anything changed.
fn apply_zone_sizes(cfg: &Config, client: &mut Client, controllers: &[Controller]) -> Result<bool> {
    let mut changed = false;
    for c in controllers {
        let Some(dc) = cfg.device_for(&c.name, &c.location) else { continue };
        for (zone_name, &size) in &dc.zones {
            let Some((zi, zone)) = c.zones.iter().enumerate().find(|(_, z)| z.name.eq_ignore_ascii_case(zone_name)) else {
                log!("{}: has no zone named {zone_name:?} (see `glowstarling devices`)", c.name);
                continue;
            };
            if zone.leds_count == size {
                continue;
            }
            if !(zone.leds_min..=zone.leds_max).contains(&size) {
                log!(
                    "{}: zone {zone_name:?} takes {} to {} LEDs, not {size}",
                    c.name,
                    zone.leds_min,
                    zone.leds_max
                );
                continue;
            }
            log!("{}: setting zone {zone_name:?} to {size} LEDs", c.name);
            client.resize_zone(c.index, zi as u32, size)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Runs the lighting loop until `control.quit` is set.
pub fn run(config_path: PathBuf, effects_dir: PathBuf, control: &Control) -> Result<()> {
    let mut engine = Engine::new(config_path, effects_dir, control)?;
    log!("Glowstarling running. Config: {}", engine.config_path.display());
    while !control.quit.load(Ordering::Relaxed) {
        let frame_start = Instant::now();
        let tick = engine.step(frame_start);
        if let Some(rest) = tick.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    log!("Glowstarling stopped.");
    Ok(())
}

/// What the last frame showed, to tell when something must be drawn again
/// (or logged, or reported) even though no effect is animated.
#[derive(Default)]
struct Shown {
    off: bool,
    white: Option<usize>,
    failed: Vec<FailedEffect>,
    /// The game whose lighting was showing, for the log.
    game: Option<&'static GameInfo>,
}

/// The running engine: one `step` per frame, each stage a method below.
struct Engine<'a> {
    control: &'a Control,
    config_path: PathBuf,
    effects_dir: PathBuf,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    fx_mtime: Option<SystemTime>,
    last_cfg_check: Instant,
    conn: Option<Connection>,
    last_connect_try: Option<Instant>,
    warned_waiting: bool,
    /// Devices and effects for the config and devices now; `None` until set up
    /// (again), which happens whenever either changes.
    scene: Option<Scene>,
    games: Games,
    inputs: Inputs,
    start: Instant,
    last_frame: Instant,
    shown: Shown,
}

impl<'a> Engine<'a> {
    fn new(config_path: PathBuf, effects_dir: PathBuf, control: &'a Control) -> Result<Self> {
        let now = Instant::now();
        Ok(Engine {
            control,
            cfg: Config::load_or_create(&config_path)?,
            cfg_mtime: mtime(&config_path),
            fx_mtime: effects_mtime(&effects_dir),
            config_path,
            effects_dir,
            last_cfg_check: now,
            conn: None,
            last_connect_try: None,
            warned_waiting: false,
            scene: None,
            games: Games::all(),
            inputs: Inputs::default(),
            start: now,
            last_frame: now,
            shown: Shown::default(),
        })
    }

    /// One turn of the loop. Returns how long until the next one.
    fn step(&mut self, now: Instant) -> Duration {
        self.reload_if_changed(now);
        self.connect_if_needed(now);
        self.watch_device_list();
        if self.control.rebuild.swap(false, Ordering::Relaxed) {
            self.scene = None;
        }
        self.set_up_scene();
        let tick = self.frame(now);
        if self.conn.is_none() {
            self.control.update(|s| s.connected = false);
        }
        self.last_frame = now;
        tick
    }

    /// Reloads the config, or the effects, when their files change.
    fn reload_if_changed(&mut self, now: Instant) {
        if now.duration_since(self.last_cfg_check) < CONFIG_CHECK_EVERY {
            return;
        }
        self.last_cfg_check = now;
        let fx = effects_mtime(&self.effects_dir);
        if fx != self.fx_mtime {
            self.fx_mtime = fx;
            log!("Your effects changed; reloading them.");
            self.scene = None;
        }
        let m = mtime(&self.config_path);
        if m == self.cfg_mtime {
            return;
        }
        self.cfg_mtime = m;
        match Config::load(&self.config_path) {
            Ok(new) => {
                let reconnect = new.openrgb != self.cfg.openrgb;
                self.cfg = new;
                self.scene = None;
                if reconnect {
                    self.conn = None;
                }
                log!("Config reloaded.");
                self.control.update(|s| s.problem = None);
            }
            Err(e) => {
                log!("Config not reloaded, it has an error: {e:#}");
                self.control.update(|s| s.problem = Some("the config file has an error (see the log)".into()));
            }
        }
    }

    /// Connects to OpenRGB when not connected, trying every few seconds.
    fn connect_if_needed(&mut self, now: Instant) {
        if self.conn.is_some() || self.last_connect_try.is_some_and(|t| now.duration_since(t) < RECONNECT_EVERY) {
            return;
        }
        self.last_connect_try = Some(now);
        match connect(&self.cfg) {
            Ok(c) => {
                log!(
                    "Connected to OpenRGB at {} (protocol {}), {} device(s).",
                    self.cfg.openrgb,
                    c.client.protocol(),
                    c.controllers.len()
                );
                let devices = c.controllers.len();
                self.control.update(|s| {
                    s.connected = true;
                    s.devices = devices;
                });
                self.conn = Some(c);
                self.scene = None;
                self.warned_waiting = false;
            }
            Err(e) => {
                if !self.warned_waiting {
                    log!("Waiting for OpenRGB at {} ({e}). Start OpenRGB and turn on its SDK server.", self.cfg.openrgb);
                    self.warned_waiting = true;
                }
                self.control.update(|s| s.connected = false);
            }
        }
    }

    /// Starts over when OpenRGB's devices change (one plugged in, for example).
    fn watch_device_list(&mut self) {
        let Some(c) = &mut self.conn else { return };
        match c.client.poll_device_list_changed() {
            Ok(true) => {
                log!("OpenRGB's device list changed; reloading devices.");
                self.conn = None;
                self.scene = None;
                self.last_connect_try = None; // right away
            }
            Ok(false) => {}
            Err(e) => self.lose_connection(&format!("{e}")),
        }
    }

    fn lose_connection(&mut self, why: &str) {
        log!("Lost the connection to OpenRGB: {why}");
        self.conn = None;
        self.scene = None;
    }

    /// Sets up devices and effects, when connected and not set up yet.
    fn set_up_scene(&mut self) {
        let (Some(c), None) = (&mut self.conn, &self.scene) else { return };
        let s = match build_scene(&self.cfg, &c.controllers, &self.effects_dir) {
            Ok(s) => s,
            Err(e) => {
                log!("Could not set up effects: {e:#}");
                self.control.update(|s| s.problem = Some(EFFECT_PROBLEM.into()));
                // Wait for the next config change instead of retrying every frame.
                self.scene = Some(Scene::empty());
                return;
            }
        };
        for g in &s.groups {
            let names: Vec<_> = g.devices.iter().map(|&d| s.devices[d].name.as_str()).collect();
            log!("  {} -> {}", g.effect.name, names.join(", "));
        }
        // Only devices Glowstarling drives are switched to software control.
        if let Err(e) = s.devices.iter().try_for_each(|d| c.client.set_custom_mode(d.index)) {
            self.lose_connection(&format!("{e}"));
            return;
        }
        *self.control.layout.lock().unwrap_or_else(|e| e.into_inner()) = s.info.clone();
        self.inputs.set_needs(s.needs, s.key_map.clone());
        let effects = s.groups.iter().map(|g| g.effect.name.clone()).collect();
        let devices = s.devices.len();
        self.control.update(|st| {
            st.effects = effects;
            st.devices = devices;
            if st.problem.as_deref() == Some(EFFECT_PROBLEM) {
                st.problem = None;
            }
        });
        self.scene = Some(s);
    }

    /// Draws and sends a frame, when connected and set up. Returns how long
    /// until the next one: a frame at the effects' rate while they animate,
    /// otherwise a slow tick that only watches for changes.
    fn frame(&mut self, now: Instant) -> Duration {
        let (mut conn, mut s) = match (self.conn.take(), self.scene.take()) {
            (Some(c), Some(s)) => (c, s),
            (c, s) => {
                (self.conn, self.scene) = (c, s);
                return IDLE_TICK;
            }
        };
        let games_changed = self.poll_games(&mut s);
        self.log_takeover(&s);

        let control = self.control;
        let away = control.locked.load(Ordering::Relaxed) || control.asleep.load(Ordering::Relaxed);
        let off = control.lights_off.load(Ordering::Relaxed) || (away && self.cfg.off_while_away);
        let animated = !off && s.animated(&self.games);
        let white = control.white_slot(now);
        let shown = &mut self.shown;
        if animated || !s.rendered_once || games_changed || off != shown.off || white != shown.white {
            let t = now.duration_since(self.start).as_secs_f64();
            let dt = now.duration_since(self.last_frame).as_secs_f64();
            if s.needs.any() {
                s.inputs.clone_from(self.inputs.update(now));
            }
            s.render(t, dt, &self.games, if off { 0.0 } else { self.cfg.brightness });
        }
        let failed = s.failed();
        if failed != shown.failed {
            control.update(|st| st.failed_effects.clone_from(&failed));
            shown.failed = failed;
        }
        if let Some(d) = white.and_then(|i| s.devices.get_mut(i)) {
            let [r, g, b] = d.gain.map(|v| to_byte(v, self.cfg.brightness));
            d.colors.fill(Color::new(r, g, b));
        }
        shown.off = off;
        shown.white = white;
        control.publish_colors(&s.devices, now);

        let fps = s.fps(&self.games, self.cfg.fps);
        match s.send(&mut conn.client, now) {
            Ok(_) => control.dark.store(off, Ordering::Relaxed),
            Err(e) => {
                log!("Lost the connection to OpenRGB: {e:#}");
                return IDLE_TICK; // conn and scene stay dropped
            }
        }
        (self.conn, self.scene) = (Some(conn), Some(s));
        if animated { Duration::from_secs_f64(1.0 / fps as f64) } else { IDLE_TICK }
    }

    /// Reads the games the scene needs, and loads the effect settings for the
    /// variant (WoW class) being played. Returns whether any game changed.
    fn poll_games(&mut self, s: &mut Scene) -> bool {
        let mut changed = false;
        for g in self.games.iter_mut() {
            if s.reads_game(g.info().id) && g.poll() {
                changed = true;
                g.log_changes();
            }
        }
        // Every frame, so a rebuilt scene picks the variant up again too.
        s.use_variants(&self.cfg, &self.effects_dir, &self.games);
        if changed {
            let playing = self
                .games
                .iter()
                .filter(|g| g.active())
                .map(|g| GameStatus { id: g.info().id, summary: g.summary(), variant: g.variant() })
                .collect();
            self.control.update(|st| st.games = playing);
        }
        changed
    }

    /// Logs when a game's lighting takes over, or hands back.
    fn log_takeover(&mut self, s: &Scene) {
        let showing = s.takeover(&self.games).map(|t| t.game);
        if showing.map(|g| g.id) == self.shown.game.map(|g| g.id) {
            return;
        }
        match (showing, self.shown.game) {
            (Some(g), _) => log!("{} is in front: {} lighting on.", g.short_name, g.short_name),
            (None, Some(g)) => {
                // Why, so a flaky read shows apart from switching windows.
                let why = self.games.get_mut(g.id).map_or_else(String::new, |g| g.why_inactive());
                log!("Left {} ({why}): back to your effect.", g.short_name);
            }
            (None, None) => {}
        }
        self.shown.game = showing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wow::{WowGame, WowState};
    use openrgb_sdk::Zone;

    /// WoW showing `state`, as the engine would read it.
    fn playing(state: WowState) -> Games {
        Games::of(vec![Box::new(WowGame::showing(state))])
    }

    fn ctrl(index: u32, name: &str, leds: u32) -> Controller {
        Controller {
            index,
            device_type: 5,
            name: name.into(),
            vendor: String::new(),
            description: String::new(),
            version: String::new(),
            serial: String::new(),
            location: String::new(),
            modes: vec![],
            active_mode: 0,
            zones: vec![Zone {
                name: "z".into(),
                zone_type: 0,
                leds_min: leds,
                leds_max: leds,
                leds_count: leds,
                start_index: 0,
                matrix: None,
            }],
            leds: vec![],
            colors: vec![Color::BLACK; leds as usize],
        }
    }

    #[test]
    fn devices_share_effect_instances_and_respect_overrides() {
        let cfg: Config = toml::from_str(
            r#"
            [effect]
            name = "static"
            [[device]]
            match = "keyboard"
            [device.effect]
            name = "rainbow_wave"
            [[device]]
            match = "ram"
            enabled = false
            "#,
        )
        .unwrap();
        let ctrls = [ctrl(0, "Logitech Keyboard", 10), ctrl(1, "Fan Hub", 8), ctrl(2, "RAM stick", 4), ctrl(3, "Strip", 6)];
        let mut s = build_scene(&cfg, &ctrls, Path::new("none")).unwrap();
        assert_eq!(s.devices.len(), 3, "disabled device is skipped");
        assert_eq!(s.groups.len(), 2, "devices on the default effect share one instance");
        assert!(!s.all_static);
        s.render(0.0, 0.0, &Games::none(), 1.0);
        let fan = s.devices.iter().find(|d| d.name == "Fan Hub").unwrap();
        assert_eq!(fan.colors[0], Color::new(255, 60, 0));
    }

    #[test]
    fn wow_takes_over_while_playing_and_hands_back() {
        let cfg: Config = toml::from_str("[effect]
name = \"static\"").unwrap();
        let mut s = build_scene(&cfg, &[ctrl(0, "Fan Hub", 4)], Path::new("none")).unwrap();
        assert!(s.takeovers.len() == 1 && s.reads_game("wow"));

        let idle = playing(WowState::default());
        assert!(!s.animated(&idle), "a static effect stays idle while not playing");
        s.render(0.0, 0.0, &idle, 1.0);
        assert_eq!(s.devices[0].colors[0], Color::new(255, 60, 0));

        let wow = playing(WowState { active: true, class_id: 9, ..WowState::default() });
        assert!(s.animated(&wow));
        s.render(0.0, 0.0, &wow, 1.0);
        assert_ne!(s.devices[0].colors[0], Color::new(255, 60, 0), "WoW colors while playing");

        s.render(0.0, 0.0, &idle, 1.0);
        assert_eq!(s.devices[0].colors[0], Color::new(255, 60, 0), "back to the picked effect");

        // Old configs say [wow]; new ones [games.wow].
        for off in ["[wow]
takeover = false", "[games.wow]
takeover = false"] {
            let off: Config = toml::from_str(&format!("[effect]
name = \"static\"
{off}")).unwrap();
            let s = build_scene(&off, &[ctrl(0, "Fan Hub", 4)], Path::new("none")).unwrap();
            assert!(s.takeovers.is_empty() && !s.reads_game("wow"), "no takeover, no screen reading");
        }
    }

    /// From a captured WoW strip through the decoder to the colors on a fan:
    /// calm glow, red combat tint, red pulse at low health, death flash, then grey.
    #[test]
    fn wow_strip_drives_combat_low_health_and_death() {
        use crate::wow::{Tracker, tests::{dec, strip_at}};
        let cfg: Config = toml::from_str("[effect]
name = \"static\"").unwrap();
        let mut fan = ctrl(0, "Fan Hub", 1);
        fan.device_type = 4; // LED strip: the ambient look, not keyboard bars
        let mut s = build_scene(&cfg, &[fan], Path::new("none")).unwrap();
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut counter = 0u8;
        // Feeds one capture (strip flags: bit 0 combat, bit 1 dead) and renders at `t`.
        let mut frame = |s: &mut Scene, flags: u8, ev: (u8, u8), health: usize, t: f64| {
            counter = counter.wrapping_add(1);
            let raw = dec(&strip_at(1.0, flags, counter, ev, health, 255)).expect("strip decodes");
            let state = tracker.update(Some(raw), start + Duration::from_secs_f64(t)).clone();
            assert!(state.active);
            s.render(t, 0.05, &playing(state), 1.0);
            let c = s.devices[0].colors[0];
            (c.r as i32, c.g as i32, c.b as i32)
        };

        // Out of combat, healthy: the mage's light blue glow.
        let calm = frame(&mut s, 0, (0, 0), 90, 0.0);
        assert!(calm.2 > calm.0 && calm.1 > calm.0, "class glow {calm:?}");

        // Combat tints toward red.
        let fight = frame(&mut s, 1, (0, 0), 90, 0.4);
        assert!(fight.0 * calm.2 > calm.0 * fight.2, "combat {fight:?} redder than {calm:?}");

        // Low health: a red pulse that clearly dominates at its peak.
        let peak = (0..40)
            .map(|i| frame(&mut s, 1, (0, 0), 10, 1.0 + i as f64 * 0.05))
            .max_by_key(|c| c.0 - c.1.max(c.2))
            .unwrap();
        assert!(peak.0 > 2 * peak.1.max(peak.2), "low-health pulse {peak:?}");

        // Low health stays clearly red even at the pulse's dimmest.
        let trough = (0..40)
            .map(|i| frame(&mut s, 1, (0, 0), 10, 3.0 + i as f64 * 0.05))
            .min_by_key(|c| c.0)
            .unwrap();
        assert!(trough.0 > 3 * trough.1.max(trough.2), "low-health trough {trough:?}");

        // Death: the event flashes dark red, then the lights settle on grey.
        let flash = frame(&mut s, 2, (2, 1), 0, 5.1);
        assert!(flash.0 > 2 * flash.1.max(flash.2), "death flash {flash:?}");
        let grey = frame(&mut s, 2, (2, 1), 0, 11.0);
        assert!(grey.0 == grey.1 && grey.1 == grey.2 && grey.0 > 0, "dead and grey {grey:?}");
    }

    /// A cast half done: the left of the setup charged brighter, the right still
    /// the calm class glow; then the spell's burst.
    #[test]
    fn wow_casting_charges_up_and_bursts() {
        use crate::wow::{Tracker, tests::{dec, strip_full}};
        let mut left = ctrl(0, "Left strip", 1);
        left.device_type = 4;
        let mut right = ctrl(1, "Right strip", 1);
        right.device_type = 4;
        let cfg: Config = toml::from_str(
            r#"
            [effect]
            name = "static"
            [[device]]
            match = "Left"
            x = 0.0
            y = 0.0
            width = 0.1
            height = 0.1
            [[device]]
            match = "Right"
            x = 0.9
            y = 0.0
            width = 0.1
            height = 0.1
            "#,
        )
        .unwrap();
        let mut s = build_scene(&cfg, &[left, right], Path::new("none")).unwrap();
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut feed = |s: &mut Scene, counter: u8, ev: (u8, u8), cast: usize, t: f64| {
            let raw = dec(&strip_full(1.0, 0b100, counter, ev, 90, 255, Some(cast), (0, 0))).unwrap();
            let state = tracker.update(Some(raw), start + Duration::from_secs_f64(t)).clone();
            s.render(t, 0.05, &playing(state), 1.0);
            s.devices.iter().map(|d| {
                let c = d.colors[0];
                (c.r as i32, c.g as i32, c.b as i32)
            }).collect::<Vec<_>>()
        };
        let c = feed(&mut s, 1, (0, 0), 50, 0.0);
        let (l, r) = (c[0], c[1]);
        assert!(l.0 + l.1 + l.2 > 3 * (r.0 + r.1 + r.2) / 2, "charged side {l:?} brighter than {r:?}");
        assert!(l.2 > l.0, "charged in the mage's class color {l:?}");
        assert!(r.2 > r.0, "uncharged side keeps the mage glow {r:?}");

        // The cast lands: a burst, which is gone a second later.
        feed(&mut s, 2, (4, 1), 0, 0.5);
        let burst = feed(&mut s, 3, (4, 1), 0, 0.9);
        let after = feed(&mut s, 4, (4, 1), 0, 2.0);
        assert!(burst.iter().zip(&after).any(|(b, a)| b.0 + b.1 + b.2 > a.0 + a.1 + a.2 + 60), "burst {burst:?} vs after {after:?}");
    }

    /// Spell kinds look different: an Immolate cast burns orange-red, Drain Life
    /// streams green and red, and a Corruption going off pulls violet in.
    #[test]
    fn wow_spell_styles_have_their_own_looks() {
        use crate::wow::{Tracker, tests::{dec, strip_full}};
        let cfg: Config = toml::from_str("[effect]
name = \"static\"").unwrap();
        let mut strips: Vec<Controller> = (0..8).map(|i| ctrl(i, "Strip", 1)).collect();
        for c in &mut strips {
            c.device_type = 4;
        }
        // Spread the strips over the canvas.
        let mut s = build_scene(&cfg, &strips, Path::new("none")).unwrap();
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut counter = 0u8;
        let mut frame = |s: &mut Scene, flags: u8, ev: (u8, u8), cast: usize, spells: (u8, u8), t: f64| {
            counter = counter.wrapping_add(1);
            let raw = dec(&strip_full(1.0, flags, counter, ev, 90, 64, Some(cast), spells)).unwrap();
            let state = tracker.update(Some(raw), start + Duration::from_secs_f64(t)).clone();
            s.render(t, 0.05, &playing(state), 1.0);
            s.devices.iter().map(|d| {
                let c = d.colors[0];
                (c.r as i32, c.g as i32, c.b as i32)
            }).collect::<Vec<_>>()
        };
        // Immolate (fire), even just started: every LED orange-red, no purple.
        for progress in [5, 80] {
            for c in frame(&mut s, 0b100, (0, 0), progress, (1, 0), 0.0) {
                assert!(c.0 > c.1 && c.0 > 5 * c.2, "fire at {progress}%: {c:?}");
            }
        }
        // Drain Life (drain, channeled): green waves streaming, never the class color.
        let drain: Vec<_> = (0..20).map(|i| frame(&mut s, 0b1000, (0, 0), 50, (3, 0), 0.5 + i as f64 * 0.04)[0]).collect();
        assert!(drain.iter().all(|c| c.1 > 2 * c.0.max(c.2)), "drain {drain:?}");
        assert!(drain.iter().map(|c| c.1).max().unwrap() > 2 * drain.iter().map(|c| c.1).min().unwrap(), "drain waves {drain:?}");
        // Corruption (shadow) goes off: violet shows somewhere as the ring pulls in.
        let shadow: Vec<_> = (0..12).map(|i| frame(&mut s, 0, (4, 1), 0, (0, 2), 1.0 + i as f64 * 0.05)[0]).collect();
        let calm = frame(&mut s, 0, (4, 1), 0, (0, 2), 3.0)[0];
        assert!(shadow.iter().any(|c| c.0 > calm.0 + 30 && c.2 >= calm.2), "shadow {shadow:?} vs {calm:?}");

        // Lightning Bolt (lightning): blue, with white arcs at times.
        let bolt: Vec<_> = (0..30).map(|i| frame(&mut s, 0b100, (0, 0), 70, (11, 0), 4.0 + i as f64 * 0.03)[0]).collect();
        assert!(bolt.iter().all(|c| c.2 > c.0 && c.2 >= c.1), "lightning {bolt:?}");
        // Riptide (water): teal-blue, never the class color.
        let tide = frame(&mut s, 0b100, (0, 0), 70, (14, 0), 6.0)[0];
        assert!(tide.2 > tide.0 && tide.1 > tide.0, "water {tide:?}");
        // Mortal Strike (physical) goes off: a slash brightens the setup for a moment, then it's gone.
        let slash: Vec<_> = (0..8).map(|i| frame(&mut s, 0, (4, 2), 0, (0, 10), 7.0 + i as f64 * 0.04)[0]).collect();
        let after = frame(&mut s, 0, (4, 2), 0, (0, 10), 9.0)[0];
        assert!(slash.iter().any(|c| c.0 + c.1 + c.2 > after.0 + after.1 + after.2 + 60), "slash {slash:?} vs {after:?}");
    }

    /// A ready check blinks yellow; a proc sparkles somewhere on the setup.
    #[test]
    fn wow_ready_check_and_procs_show() {
        use crate::wow::{Tracker, tests::{dec, strip_at}};
        let cfg: Config = toml::from_str("[effect]
name = \"static\"").unwrap();
        let mut strips: Vec<Controller> = (0..8).map(|i| ctrl(i, "Strip", 4)).collect();
        for c in &mut strips {
            c.device_type = 4;
        }
        let mut s = build_scene(&cfg, &strips, Path::new("none")).unwrap();
        let mut tracker = Tracker::default();
        let start = Instant::now();
        let mut counter = 0u8;
        let mut frame = |s: &mut Scene, ev: (u8, u8), t: f64| {
            counter = counter.wrapping_add(1);
            let raw = dec(&strip_at(1.0, 0, counter, ev, 90, 255)).unwrap();
            let state = tracker.update(Some(raw), start + Duration::from_secs_f64(t)).clone();
            s.render(t, 0.05, &playing(state), 1.0);
            s.devices.iter().flat_map(|d| d.colors.clone()).collect::<Vec<_>>()
        };
        frame(&mut s, (0, 0), 0.0);
        let check = frame(&mut s, (7, 1), 0.1);
        assert!(check.iter().all(|c| c.r > 200 && c.g > 170 && c.b < 90), "ready check yellow {:?}", check[0]);
        let calm = frame(&mut s, (7, 1), 4.0);
        let sparks = frame(&mut s, (5, 2), 4.1);
        let brighter = sparks.iter().zip(&calm).filter(|(a, b)| a.r as i32 + a.g as i32 > b.r as i32 + b.g as i32 + 150).count();
        assert!(brighter > 0, "some LEDs sparkle for a proc");
    }

    /// A keyboard with an underglow zone (like a Razer BlackWidow) still splits
    /// its keys into health (top rows) and power (bottom rows), even when OpenRGB
    /// doesn't call it a keyboard.
    #[test]
    fn wow_bars_use_the_key_rows() {
        use openrgb_sdk::{Led, Matrix, Zone};
        let (w, h) = (22u32, 6u32);
        let keys = w * h;
        let mut kb = ctrl(0, "Razer BlackWidow", keys + 10);
        kb.device_type = 13; // not reported as a keyboard
        kb.zones = vec![
            Zone {
                name: "Keyboard".into(),
                zone_type: 2,
                leds_min: keys,
                leds_max: keys,
                leds_count: keys,
                start_index: 0,
                matrix: Some(Matrix { height: h, width: w, map: (0..keys).collect() }),
            },
            Zone { name: "Underglow".into(), zone_type: 1, leds_min: 10, leds_max: 10, leds_count: 10, start_index: keys, matrix: None },
        ];
        kb.leds = (0..keys + 10).map(|i| Led { name: if i < keys { format!("Key: {i}") } else { format!("Underglow {i}") }, value: 0 }).collect();
        let cfg: Config = toml::from_str("[effect]
name = \"static\"").unwrap();
        let mut s = build_scene(&cfg, &[kb], Path::new("none")).unwrap();
        // A mage at full health and half mana.
        let state = WowState { active: true, class_id: 8, health: 1.0, power: 0.5, ..WowState::default() };
        s.render(0.0, 0.05, &playing(state), 1.0);
        let c = &s.devices[0].colors;
        let at = |row: u32, col: u32| c[(row * w + col) as usize];
        let top = at(0, 20);
        assert!(top.g > 200 && top.r < 60, "top row: full health, green {top:?}");
        let mana = at(5, 2);
        assert!(mana.b > 200 && mana.g < 150, "bottom row, left: mana blue {mana:?}");
        let empty = at(5, 20);
        assert!(empty.b < 120, "bottom row, right: mana not that far {empty:?}");
    }

    /// A class with its own settings gets them once it is played.
    #[test]
    fn wow_uses_class_settings() {
        let cfg: Config = toml::from_str(
            "[effect]
name = \"static\"
[wow.params]
ambient = 0.8
[wow.class.warlock]
ambient = 0.2",
        )
        .unwrap();
        let mut fan = ctrl(0, "Fan", 1);
        fan.device_type = 4;
        let mut s = build_scene(&cfg, &[fan], Path::new("none")).unwrap();
        let glow = |s: &mut Scene, class_id: u8| {
            let games = playing(WowState { active: true, class_id, health: 1.0, ..WowState::default() });
            s.use_variants(&cfg, Path::new("none"), &games);
            s.render(0.0, 0.05, &games, 1.0);
            let c = s.devices[0].colors[0];
            c.r as u32 + c.g as u32 + c.b as u32
        };
        let mage = glow(&mut s, 8);
        let warlock = glow(&mut s, 9);
        assert!(warlock * 2 < mage, "warlock dimmer ({warlock}) than mage ({mage})");
        assert_eq!(s.takeovers[0].variant, "warlock");
    }

    #[test]
    fn an_effect_that_fails_while_running_is_reported() {
        let dir = std::env::temp_dir().join(format!("glowstarling-crash-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Runs once, then fails on the second frame.
        let code = "effect = { name = \"Crash\" }\nlocal n = 0\nfunction frame() n = n + 1 end\n\
                    function pixel()\n  if n > 1 then error(\"boom\") end\n  return 1, 0, 0\nend\n";
        std::fs::write(dir.join("crash.lua"), code).unwrap();
        let cfg: Config = toml::from_str("[effect]\nname = \"crash\"").unwrap();
        let mut s = build_scene(&cfg, &[ctrl(0, "Fan Hub", 4)], &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        s.render(0.0, 0.0, &Games::none(), 1.0);
        assert!(s.failed().is_empty());
        assert_eq!(s.devices[0].colors[0], Color::new(255, 0, 0));
        s.render(0.1, 0.1, &Games::none(), 1.0);
        let failed = s.failed();
        assert_eq!(failed.len(), 1);
        assert_eq!((failed[0].id.as_str(), failed[0].name.as_str()), ("crash", "Crash"));
        assert!(failed[0].error.contains("crash:5") && failed[0].error.contains("boom"), "{}", failed[0].error);
        assert!(!failed[0].error.contains("stack traceback"));
        // It isn't run again: the lights keep the last colors.
        s.render(0.2, 0.1, &Games::none(), 1.0);
        assert_eq!(s.failed(), failed);
        assert_eq!(s.devices[0].colors[0], Color::new(255, 0, 0));
    }

    #[test]
    fn effect_errors_are_shortened() {
        assert_eq!(short_error("[string \"fire\"]:3: oops\nstack traceback:\n\t[C]: in ?"), "fire:3: oops");
        assert_eq!(short_error("[string \"unclosed"), "[string \"unclosed");
        let long = "x".repeat(500);
        assert_eq!(short_error(&long).chars().count(), 303);
    }

    /// A folder of its own for each test, removed when it ends.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!("glowstarling-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("effects")).unwrap();
            TempDir(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Writes `text` to `path`, a minute later than `t` as far as the engine can tell.
    fn write_later(path: &Path, text: &str, t: SystemTime) {
        std::fs::write(path, text).unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(t + Duration::from_secs(60)).unwrap();
    }

    #[test]
    fn config_and_effect_changes_are_picked_up() {
        let dir = TempDir::new("reload-test");
        let config = dir.0.join("config.toml");
        let control = Control::default();
        let mut e = Engine::new(config.clone(), dir.0.join("effects"), &control).unwrap();
        let start = e.last_cfg_check;
        let later = |n: u32| start + CONFIG_CHECK_EVERY * n;
        let t0 = mtime(&config).unwrap();

        // A new config is loaded, and the effects are set up again with it.
        e.scene = Some(Scene::empty());
        write_later(&config, "fps = 12\n", t0);
        let check = later(1);
        e.reload_if_changed(check - Duration::from_millis(1));
        assert!(e.scene.is_some() && e.cfg.fps != 12, "not checked again so soon");
        e.reload_if_changed(check);
        assert_eq!(e.cfg.fps, 12);
        assert!(e.scene.is_none());

        // A broken one is kept out, and said so.
        e.scene = Some(Scene::empty());
        write_later(&config, "fps = [oops", t0 + Duration::from_secs(60));
        e.reload_if_changed(later(2));
        assert_eq!(e.cfg.fps, 12);
        assert!(e.scene.is_some());
        assert!(control.status().problem.is_some_and(|p| p.contains("config file")));
        // Fixed again: loaded, and the problem goes away.
        write_later(&config, "fps = 20\n", t0 + Duration::from_secs(120));
        e.reload_if_changed(later(3));
        assert_eq!((e.cfg.fps, control.status().problem), (20, None));

        // A changed effect file sets the effects up again.
        e.scene = Some(Scene::empty());
        write_later(&dir.0.join("effects").join("mine.lua"), "-- mine", t0 + Duration::from_secs(180));
        e.reload_if_changed(later(4));
        assert!(e.scene.is_none());
        // Nothing changed: nothing happens.
        e.scene = Some(Scene::empty());
        e.reload_if_changed(later(5));
        assert!(e.scene.is_some());
    }

    #[test]
    fn waits_for_openrgb_and_retries_now_and_then() {
        let dir = TempDir::new("connect-test");
        let config = dir.0.join("config.toml");
        // An address nothing listens on.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::fs::write(&config, format!("openrgb = \"127.0.0.1:{port}\"\n")).unwrap();
        let control = Control::default();
        control.update(|s| s.connected = true);
        let mut e = Engine::new(config, dir.0.join("effects"), &control).unwrap();

        let now = Instant::now();
        let tick = e.step(now);
        assert!(e.conn.is_none() && e.scene.is_none());
        assert!(!control.status().connected);
        assert!(e.warned_waiting, "said once in the log");
        assert_eq!(tick, IDLE_TICK, "no frames without OpenRGB");
        // Not tried again right away, then tried again.
        e.connect_if_needed(now + RECONNECT_EVERY / 2);
        assert_eq!(e.last_connect_try, Some(now));
        e.connect_if_needed(now + RECONNECT_EVERY);
        assert_eq!(e.last_connect_try, Some(now + RECONNECT_EVERY));
    }

    #[test]
    fn unknown_effect_is_a_clear_error() {
        let cfg: Config = toml::from_str("[effect]\nname = \"nope\"").unwrap();
        let err = build_scene(&cfg, &[ctrl(0, "x", 1)], Path::new("none")).err().unwrap();
        assert!(format!("{err:#}").contains("available effects"));
    }
}

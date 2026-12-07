//! The lighting loop: render effects onto LED positions and push changes to OpenRGB.
//!
//! Resource rules:
//! - Animated effects run at the configured fps; nothing else wakes the loop.
//! - When every effect is static and the WoW bridge isn't needed, colors are sent
//!   once and the loop only wakes twice a second to check for config/device changes.
//! - A device is sent when its colors change, and otherwise refreshed once a
//!   second: some controllers (Corsair, for example) fall back to their built-in
//!   effect when updates stop, and other programs may overwrite the colors.

use crate::config::{Config, EffectRef};
use crate::effects::{self, Effect};
use crate::layout::{LedPos, Rect, led_positions};
use crate::wow::{Bridge, WowState};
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
    pub status: Mutex<Status>,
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
}

#[derive(Default)]
struct Preview {
    wanted_until: Option<Instant>,
    colors: Vec<Vec<[u8; 3]>>,
}

/// How long the engine keeps copying colors after the settings page last asked.
const PREVIEW_FOR: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub devices: usize,
    /// Effect names in use, the default effect first.
    pub effects: Vec<String>,
    /// Set while reading WoW: e.g. "warlock, in combat".
    pub wow: Option<String>,
    /// The last problem worth showing, cleared when things work again.
    pub problem: Option<String>,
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
    colors: Vec<Color>,
    /// Colors last sent and when.
    sent: Option<(Vec<Color>, Instant)>,
}

struct Group {
    effect: Effect,
    devices: Vec<usize>,
    failed: bool,
}

struct Scene {
    devices: Vec<Device>,
    groups: Vec<Group>,
    /// The WoW effect on every device, used instead of `groups` while you play.
    game: Option<Group>,
    all_static: bool,
    /// Some effect in `groups` reads the game state itself.
    groups_read_wow: bool,
    needs_wow: bool,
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
            type_name: c.type_name(),
            rect,
            positions: led_positions(c, rect),
            colors: vec![Color::BLACK; n],
            sent: None,
        });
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
        });
    }

    let mut built = Vec::with_capacity(groups.len());
    let mut groups_read_wow = false;
    let mut all_wow = true;
    for (eref, members) in groups {
        let src = effects::find(effects_dir, &eref.name)?;
        groups_read_wow |= src.code.contains("wow.");
        all_wow &= eref.name == GAME_EFFECT;
        let effect = Effect::load(&src, &eref.params)?;
        built.push(Group { effect, devices: members, failed: false });
    }

    let game = if cfg.wow.enabled && cfg.wow.takeover && !all_wow && !devices.is_empty() {
        let src = effects::find(effects_dir, GAME_EFFECT)?;
        let effect = Effect::load(&src, &cfg.wow.params)?;
        Some(Group { effect, devices: (0..devices.len()).collect(), failed: false })
    } else {
        None
    };

    let all_static = built.iter().all(|g| g.effect.is_static);
    let groups_read_wow = groups_read_wow && cfg.wow.enabled;
    let needs_wow = groups_read_wow || game.is_some();
    Ok(Scene { devices, groups: built, game, all_static, groups_read_wow, needs_wow, rendered_once: false, info })
}

/// The effect that takes over while World of Warcraft is in front.
const GAME_EFFECT: &str = "wow";

impl Scene {
    /// Whether the WoW effect is showing instead of the normal effects.
    fn game_on(&self, wow: &WowState) -> bool {
        wow.active && self.game.as_ref().is_some_and(|g| !g.failed)
    }

    /// Whether colors change from frame to frame right now.
    fn animated(&self, wow: &WowState) -> bool {
        !self.all_static || self.groups_read_wow || self.game_on(wow)
    }

    fn render(&mut self, t: f64, dt: f64, wow: &WowState, brightness: f32) {
        if self.game_on(wow) {
            if let Some(g) = &mut self.game {
                render_group(g, &mut self.devices, t, dt, wow, brightness);
            }
        } else {
            for g in &mut self.groups {
                render_group(g, &mut self.devices, t, dt, wow, brightness);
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

fn render_group(g: &mut Group, devices: &mut [Device], t: f64, dt: f64, wow: &WowState, brightness: f32) {
    if g.failed {
        return;
    }
    let result = (|| -> Result<()> {
        g.effect.begin_frame(t, dt, wow)?;
        for &d in &g.devices {
            let dev = &mut devices[d];
            g.effect.set_device_type(dev.type_name)?;
            for (out, p) in dev.colors.iter_mut().zip(&dev.positions) {
                let [r, gg, b] = g.effect.pixel(*p)?;
                *out = Color::new(to_byte(r, brightness), to_byte(gg, brightness), to_byte(b, brightness));
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        log!("Effect {:?} stopped after an error: {e:#}", g.effect.name);
        g.failed = true;
    }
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
    let mut cfg = Config::load_or_create(&config_path)?;
    let mut was_off = false;
    let mut game_was_on = false;
    let mut wow_flags: Option<(bool, bool)> = None;
    let mut wow_casting: Option<u8> = None;
    let mut cfg_mtime = mtime(&config_path);
    let mut fx_mtime = effects_mtime(&effects_dir);
    let mut last_cfg_check = Instant::now();

    let mut conn: Option<Connection> = None;
    let mut scene: Option<Scene> = None;
    let mut bridge = Bridge::new();
    let mut wow = WowState::default();
    let mut warned_waiting = false;
    let mut last_connect_try: Option<Instant> = None;

    let start = Instant::now();
    let mut last_frame = start;

    log!("Glowstarling running. Config: {}", config_path.display());
    while !control.quit.load(Ordering::Relaxed) {
        let frame_start = Instant::now();

        // Reload the config when the file changes.
        if frame_start.duration_since(last_cfg_check) >= CONFIG_CHECK_EVERY {
            last_cfg_check = frame_start;
            let fx = effects_mtime(&effects_dir);
            if fx != fx_mtime {
                fx_mtime = fx;
                log!("Your effects changed; reloading them.");
                scene = None;
            }
            let m = mtime(&config_path);
            if m != cfg_mtime {
                cfg_mtime = m;
                match Config::load(&config_path) {
                    Ok(new) => {
                        let reconnect = new.openrgb != cfg.openrgb;
                        cfg = new;
                        scene = None;
                        if reconnect {
                            conn = None;
                        }
                        log!("Config reloaded.");
                        control.update(|s| s.problem = None);
                    }
                    Err(e) => {
                        log!("Config not reloaded, it has an error: {e:#}");
                        control.update(|s| s.problem = Some("the config file has an error (see the log)".into()));
                    }
                }
            }
        }

        // (Re)connect to OpenRGB.
        if conn.is_none() && last_connect_try.is_none_or(|t| frame_start.duration_since(t) >= RECONNECT_EVERY) {
            last_connect_try = Some(frame_start);
            match connect(&cfg) {
                Ok(c) => {
                    log!(
                        "Connected to OpenRGB at {} (protocol {}), {} device(s).",
                        cfg.openrgb,
                        c.client.protocol(),
                        c.controllers.len()
                    );
                    let devices = c.controllers.len();
                    control.update(|s| {
                        s.connected = true;
                        s.devices = devices;
                    });
                    conn = Some(c);
                    scene = None;
                    warned_waiting = false;
                }
                Err(e) => {
                    if !warned_waiting {
                        log!(
                            "Waiting for OpenRGB at {} ({e}). Start OpenRGB and turn on its SDK server.",
                            cfg.openrgb
                        );
                        warned_waiting = true;
                    }
                    control.update(|s| s.connected = false);
                }
            }
        }

        if let Some(c) = &mut conn {
            match c.client.poll_device_list_changed() {
                Ok(true) => {
                    log!("OpenRGB's device list changed; reloading devices.");
                    conn = None;
                    scene = None;
                    last_connect_try = None;
                }
                Ok(false) => {}
                Err(e) => {
                    log!("Lost the connection to OpenRGB: {e}");
                    conn = None;
                    scene = None;
                }
            }
        }

        if control.rebuild.swap(false, Ordering::Relaxed) {
            scene = None;
        }

        if let (Some(c), None) = (&mut conn, &scene) {
            match build_scene(&cfg, &c.controllers, &effects_dir) {
                Ok(s) => {
                    for g in &s.groups {
                        let names: Vec<_> = g.devices.iter().map(|&d| s.devices[d].name.as_str()).collect();
                        log!("  {} -> {}", g.effect.name, names.join(", "));
                    }
                    // Only devices Glowstarling drives are switched to software control.
                    if let Err(e) = s.devices.iter().try_for_each(|d| c.client.set_custom_mode(d.index)) {
                        log!("Lost the connection to OpenRGB: {e}");
                        conn = None;
                    } else {
                        *control.layout.lock().unwrap_or_else(|e| e.into_inner()) = s.info.clone();
                        let effects = s.groups.iter().map(|g| g.effect.name.clone()).collect();
                        let devices = s.devices.len();
                        control.update(|st| {
                            st.effects = effects;
                            st.devices = devices;
                            if st.problem.as_deref() == Some(EFFECT_PROBLEM) {
                                st.problem = None;
                            }
                        });
                        scene = Some(s);
                    }
                }
                Err(e) => {
                    log!("Could not set up effects: {e:#}");
                    control.update(|s| s.problem = Some(EFFECT_PROBLEM.into()));
                    // Wait for the next config change instead of retrying every frame.
                    scene = Some(Scene {
                        devices: vec![],
                        groups: vec![],
                        game: None,
                        all_static: true,
                        groups_read_wow: false,
                        needs_wow: false,
                        rendered_once: true,
                        info: vec![],
                    });
                }
            }
        }

        let mut idle = true;
        if let (Some(c), Some(s)) = (&mut conn, &mut scene) {
            let mut wow_changed = false;
            if s.needs_wow {
                let next = bridge.poll();
                wow_changed = *next != wow;
                wow = next.clone();
                if wow_changed {
                    let summary = wow.active.then(|| wow.summary());
                    control.update(|st| st.wow = summary);
                    if s.game.is_some() && wow.active != game_was_on {
                        game_was_on = wow.active;
                        if game_was_on {
                            log!("WoW is in front: WoW lighting on.");
                        } else {
                            // Why, so a flaky read shows apart from switching windows.
                            let why = match bridge.diagnose() {
                                "reading the addon" => "the addon's strip stopped changing",
                                other => other,
                            };
                            log!("Left WoW ({why}): back to your effect.");
                        }
                    }
                    // State changes, so the log shows what the game reports.
                    let now = wow.active.then_some((wow.in_combat, wow.dead));
                    if now != wow_flags {
                        if let Some((combat, dead)) = now {
                            let was = wow_flags.unwrap_or((false, false));
                            if combat != was.0 {
                                log!("WoW: {}", if combat { "in combat." } else { "out of combat." });
                            }
                            if dead != was.1 {
                                log!("WoW: {}", if dead { "dead." } else { "alive." });
                            }
                        }
                        wow_flags = now;
                    }
                    // Each new cast, with the kind of spell the addon told.
                    let casting = (wow.active && (wow.casting || wow.channeling)).then_some(wow.spell);
                    if casting != wow_casting {
                        if let Some(style) = casting {
                            match crate::wow::spell_style_name(style) {
                                Some(name) => log!("WoW: casting a {name} spell."),
                                None => log!("WoW: casting a spell without its own look (class color)."),
                            }
                        }
                        wow_casting = casting;
                    }
                }
            }
            let off = control.lights_off.load(Ordering::Relaxed);
            let animated = !off && s.animated(&wow);
            if animated || !s.rendered_once || wow_changed || off != was_off {
                let t = frame_start.duration_since(start).as_secs_f64();
                let dt = frame_start.duration_since(last_frame).as_secs_f64();
                s.render(t, dt, &wow, if off { 0.0 } else { cfg.brightness });
            }
            was_off = off;
            control.publish_colors(&s.devices, frame_start);
            idle = !animated;
            if let Err(e) = s.send(&mut c.client, frame_start) {
                log!("Lost the connection to OpenRGB: {e:#}");
                conn = None;
                scene = None;
            }
        }
        if conn.is_none() {
            control.update(|s| s.connected = false);
        }
        last_frame = frame_start;

        let tick = if idle || conn.is_none() { IDLE_TICK } else { Duration::from_secs_f64(1.0 / cfg.fps as f64) };
        if let Some(rest) = tick.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    log!("Glowstarling stopped.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openrgb_sdk::Zone;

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
        s.render(0.0, 0.0, &WowState::default(), 1.0);
        let fan = s.devices.iter().find(|d| d.name == "Fan Hub").unwrap();
        assert_eq!(fan.colors[0], Color::new(255, 60, 0));
    }

    #[test]
    fn wow_takes_over_while_playing_and_hands_back() {
        let cfg: Config = toml::from_str("[effect]\nname = \"static\"").unwrap();
        let mut s = build_scene(&cfg, &[ctrl(0, "Fan Hub", 4)], Path::new("none")).unwrap();
        assert!(s.game.is_some() && s.needs_wow);

        let idle = WowState::default();
        assert!(!s.animated(&idle), "a static effect stays idle while not playing");
        s.render(0.0, 0.0, &idle, 1.0);
        assert_eq!(s.devices[0].colors[0], Color::new(255, 60, 0));

        let playing = WowState { active: true, class_id: 9, ..WowState::default() };
        assert!(s.animated(&playing));
        s.render(0.0, 0.0, &playing, 1.0);
        assert_ne!(s.devices[0].colors[0], Color::new(255, 60, 0), "WoW colors while playing");

        s.render(0.0, 0.0, &idle, 1.0);
        assert_eq!(s.devices[0].colors[0], Color::new(255, 60, 0), "back to the picked effect");

        let off: Config = toml::from_str("[effect]\nname = \"static\"\n[wow]\ntakeover = false").unwrap();
        let s = build_scene(&off, &[ctrl(0, "Fan Hub", 4)], Path::new("none")).unwrap();
        assert!(s.game.is_none() && !s.needs_wow, "no takeover, no screen reading");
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
            s.render(t, 0.05, &state, 1.0);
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
            s.render(t, 0.05, &state, 1.0);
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
            s.render(t, 0.05, &state, 1.0);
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

    #[test]
    fn unknown_effect_is_a_clear_error() {
        let cfg: Config = toml::from_str("[effect]\nname = \"nope\"").unwrap();
        let err = build_scene(&cfg, &[ctrl(0, "x", 1)], Path::new("none")).err().unwrap();
        assert!(format!("{err:#}").contains("available effects"));
    }
}

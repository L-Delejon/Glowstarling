//! User configuration, stored as TOML in `%APPDATA%\Glowstarling\config.toml`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Address of the OpenRGB SDK server.
    pub openrgb: String,
    /// Start OpenRGB (with its server on) when it isn't running (tray app only).
    pub start_openrgb: bool,
    /// Where OpenRGB.exe is, if not in the usual place.
    pub openrgb_exe: Option<String>,
    /// Frames per second for animated effects. Static effects are sent once.
    pub fps: u32,
    /// Global brightness, 0.0 to 1.0.
    pub brightness: f32,
    /// Turn the lights off while the PC is locked or asleep (tray app only).
    pub off_while_away: bool,
    /// Ask GitHub once a day whether a newer Glowstarling is out (tray app only).
    pub check_for_updates: bool,
    /// Effect used by every device that does not pick its own.
    pub effect: EffectRef,
    /// Per-device placement on the canvas and effect overrides.
    #[serde(rename = "device")]
    pub devices: Vec<DeviceConfig>,
    pub wow: WowConfig,
    /// Name of the profile in use; empty for the settings above.
    pub active_profile: String,
    /// Named sets of effect and brightness to switch between.
    #[serde(rename = "profile")]
    pub profiles: Vec<Profile>,
}

/// A named effect and brightness, picked from the tray menu or the settings page.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub brightness: Option<f32>,
    pub effect: Option<EffectRef>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            openrgb: format!("127.0.0.1:{}", openrgb_sdk::DEFAULT_PORT),
            start_openrgb: true,
            openrgb_exe: None,
            fps: 30,
            brightness: 1.0,
            off_while_away: true,
            check_for_updates: true,
            effect: EffectRef { name: "rainbow_wave".into(), params: toml::Table::new() },
            devices: Vec::new(),
            wow: WowConfig::default(),
            active_profile: String::new(),
            profiles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EffectRef {
    pub name: String,
    #[serde(default)]
    pub params: toml::Table,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    /// Case-insensitive part of the device name as shown by `glowstarling devices`.
    #[serde(rename = "match")]
    pub name_match: String,
    /// Part of the device's location in OpenRGB, to tell identical devices apart
    /// (two RAM sticks, for example).
    pub location: Option<String>,
    /// `match` is the whole name, not a part of it. The settings page sets this,
    /// so placing "Mouse" doesn't also move "Mouse X".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Position and size on the canvas, as fractions (0.0 to 1.0).
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub effect: Option<EffectRef>,
    /// This device's brightness on top of the overall brightness, 0.0 to 1.0.
    pub brightness: Option<f32>,
    /// Color balance: how much red, green and blue this device gets, 0.0 to 1.0
    /// each. LEDs differ between brands; if white looks blue, lower `blue`.
    pub red: Option<f32>,
    pub green: Option<f32>,
    pub blue: Option<f32>,
    /// LED counts for resizable zones (fan ports, ARGB headers), by zone name.
    /// Glowstarling sets these in OpenRGB every time it connects.
    #[serde(default)]
    pub zones: std::collections::BTreeMap<String, u32>,
}

fn yes() -> bool {
    true
}

impl DeviceConfig {
    /// What each of red, green and blue is multiplied by on this device.
    pub fn gain(&self) -> [f32; 3] {
        let b = self.brightness.unwrap_or(1.0).clamp(0.0, 1.0);
        let c = |v: Option<f32>| v.unwrap_or(1.0).clamp(0.0, 1.0) * b;
        [c(self.red), c(self.green), c(self.blue)]
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct WowConfig {
    /// Read game state from the Glowstarling WoW addon while the game is in front.
    pub enabled: bool,
    /// Switch every device to the WoW effect while you play, whatever effect is
    /// picked for the rest of the time.
    pub takeover: bool,
    /// Settings for the WoW effect used while playing (see wow.lua).
    pub params: toml::Table,
    /// Settings for one class only, on top of `params`: `[wow.class.warlock]`.
    #[serde(rename = "class")]
    pub classes: std::collections::BTreeMap<String, toml::Table>,
}

impl WowConfig {
    /// The WoW effect's settings for `class` (as `WowState::class_name` gives it).
    pub fn params_for(&self, class: &str) -> toml::Table {
        let mut p = self.params.clone();
        if let Some(own) = self.classes.get(class) {
            p.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        p
    }
}

impl Default for WowConfig {
    fn default() -> Self {
        WowConfig { enabled: true, takeover: true, params: toml::Table::new(), classes: Default::default() }
    }
}

impl Config {
    /// The first `[[device]]` entry whose `match` is part of `name` (all of it,
    /// with `exact = true`), and whose `location`, if set, is part of `location`;
    /// case ignored.
    pub fn device_for(&self, name: &str, location: &str) -> Option<&DeviceConfig> {
        let (name, location) = (name.to_lowercase(), location.to_lowercase());
        self.devices.iter().find(|d| {
            let wanted = d.name_match.to_lowercase();
            !wanted.is_empty()
                && if d.exact { name == wanted } else { name.contains(&wanted) }
                && d.location.as_ref().is_none_or(|l| location.contains(&l.to_lowercase()))
        })
    }

    /// The profile in use, if `active_profile` names one.
    pub fn profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| !self.active_profile.is_empty() && p.name == self.active_profile)
    }

    /// Puts the active profile's effect and brightness in place of the main ones.
    fn apply_profile(&mut self) {
        if let Some(p) = self.profile().cloned() {
            if let Some(b) = p.brightness {
                self.brightness = b;
            }
            if let Some(e) = p.effect {
                self.effect = e;
            }
        }
    }

    /// The config as written, with the active profile's settings in effect.
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config = toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        cfg.apply_profile();
        cfg.fps = cfg.fps.clamp(1, 144);
        cfg.brightness = cfg.brightness.clamp(0.0, 1.0);
        Ok(cfg)
    }

    /// Loads the config, writing the commented default first if none exists.
    pub fn load_or_create(path: &Path) -> Result<Config> {
        if !path.exists() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(path, DEFAULT_CONFIG).with_context(|| format!("writing {}", path.display()))?;
            println!("Created a default config at {}", path.display());
        }
        Config::load(path)
    }
}

/// `%APPDATA%\Glowstarling`, where the config and user effects live.
pub fn app_dir() -> PathBuf {
    appdata().join("Glowstarling")
}

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Glowstarling used to be called RGBForge: moves its settings folder (config,
/// effects, log) over the first time. Returns what happened, for the log.
pub fn move_old_app_dir() -> Option<String> {
    let (old, new) = (appdata().join("RGBForge"), app_dir());
    if new.exists() || !old.is_dir() {
        return None;
    }
    Some(match std::fs::rename(&old, &new) {
        Ok(()) => {
            let _ = std::fs::rename(new.join("rgbforge.log"), new.join("glowstarling.log"));
            format!("Moved your settings from {} to {}.", old.display(), new.display())
        }
        Err(e) => format!("Could not move your settings from {} ({e}); starting fresh.", old.display()),
    })
}

pub fn default_config_path() -> PathBuf {
    app_dir().join("config.toml")
}

pub fn user_effects_dir() -> PathBuf {
    app_dir().join("effects")
}

pub const DEFAULT_CONFIG: &str = r##"# Glowstarling configuration. Changes are picked up automatically while Glowstarling runs.

# OpenRGB SDK server (in OpenRGB: SDK Server tab -> Start Server).
openrgb = "127.0.0.1:6742"

# Start OpenRGB, with its server on, when it isn't running. Windows asks first,
# because OpenRGB needs administrator rights. If OpenRGB isn't in
# C:\Program Files\OpenRGB, say where it is:
start_openrgb = true
# openrgb_exe = 'D:\Tools\OpenRGB\OpenRGB.exe'

# Frames per second for animated effects. 30 looks smooth and keeps CPU use low.
fps = 30

# Overall brightness, 0.0 to 1.0.
brightness = 1.0

# Turn the lights off while the PC is locked or asleep.
off_while_away = true

# Ask GitHub once a day whether a newer Glowstarling is out (only the version
# number is compared; nothing is downloaded).
check_for_updates = true

# Profiles: named sets of effect and brightness, picked from the tray menu or the
# settings page (which can also save the current look as one). While a profile is
# in use, changes to the effect and brightness go to that profile.
#
# active_profile = "Work"
#
# [[profile]]
# name = "Work"
# brightness = 0.3
# [profile.effect]
# name = "static"
# [profile.effect.params]
# color = "#ffffff"

# Effect for every device that doesn't choose its own (see `glowstarling effects`).
[effect]
name = "rainbow_wave"
[effect.params]
speed = 1.0

# World of Warcraft integration (needs the Glowstarling addon: `glowstarling install-addon`).
# While WoW is in front, every device switches to the WoW effect; when you leave
# the game, the effect above comes back. Set takeover = false to turn that off.
[wow]
enabled = true
takeover = true
#
# Settings for the WoW look (see the settings page), for every class or one:
# [wow.params]
# ambient = 0.8
# [wow.class.warlock]
# ambient = 0.5

# Place devices on the canvas and pick per-device effects. Names come from
# `glowstarling devices`; `match` only needs part of the name. Positions and sizes are
# fractions of the canvas (0.0 to 1.0). Devices not listed are stacked automatically.
#
# [[device]]
# match = "keyboard"
# x = 0.0
# y = 0.4
# width = 1.0
# height = 0.3
# [device.effect]
# name = "wow"
#
# Fan ports and ARGB headers start with 0 LEDs in OpenRGB. Give each one its LED
# count (zone names come from `glowstarling devices`):
#
# [[device]]
# match = "Commander Core"
# [device.zones]
# "Corsair Fan Header 1" = 8
#
# Dim one device, or fix its color balance (LEDs differ between brands; if white
# looks blue, lower blue). All four run from 0.0 to 1.0:
#
# [[device]]
# match = "Vengeance"
# brightness = 0.6
# red = 1.0
# green = 0.9
# blue = 0.75
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_text_matches_default_struct() {
        let parsed: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        let mut expected = Config::default();
        expected.effect.params.insert("speed".into(), toml::Value::Float(1.0));
        assert_eq!(parsed, expected);
    }

    #[test]
    fn device_entries_parse() {
        let cfg: Config = toml::from_str(
            r#"
            [[device]]
            match = "G815"
            x = 0.1
            [device.effect]
            name = "wow"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.devices[0].name_match, "G815");
        assert!(cfg.devices[0].enabled);
        assert_eq!(cfg.devices[0].effect.as_ref().unwrap().name, "wow");
    }
}

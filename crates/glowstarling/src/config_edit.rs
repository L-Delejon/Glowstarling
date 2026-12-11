//! Small changes to the config file that keep its comments and layout, used by
//! the tray menu and the settings page. The running engine picks them up on its own.

use crate::layout::Rect;
use anyhow::{Context, Result};
use std::path::Path;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

/// One edit at a time: the settings page can send several at once.
static EDIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn edit(path: &Path, change: impl FnOnce(&mut DocumentMut)) -> Result<()> {
    let _guard = EDIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut doc: DocumentMut = text.parse().with_context(|| format!("in {}", path.display()))?;
    change(&mut doc);
    write_whole(path, &doc.to_string())
}

/// Writes through a temporary file and a rename, so the running engine, the tray
/// menu and the settings page never read a half-written config.
fn write_whole(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// Where effect and brightness changes go: the active profile's entry, or the
/// top of the config when no profile is in use.
fn look(doc: &mut DocumentMut) -> &mut Table {
    let active = doc.get("active_profile").and_then(Item::as_str).unwrap_or_default().to_string();
    let index = (!active.is_empty())
        .then(|| doc.get("profile")?.as_array_of_tables()?.iter().position(|t| profile_name(t) == Some(&active)))
        .flatten();
    match index {
        Some(i) => doc["profile"].as_array_of_tables_mut().and_then(|l| l.get_mut(i)).expect("found above"),
        None => doc.as_table_mut(),
    }
}

fn profile_name(t: &Table) -> Option<&str> {
    t.get("name").and_then(Item::as_str)
}

/// The `[effect]` table of `t`, made if missing.
fn effect_table(t: &mut Table) -> &mut Table {
    if !t.get("effect").is_some_and(Item::is_table) {
        t["effect"] = Item::Table(Table::new());
    }
    t["effect"].as_table_mut().expect("made above")
}

/// Picks the effect for every device that doesn't choose its own.
/// The previous effect's settings are dropped: they rarely fit another effect.
pub fn set_effect(path: &Path, name: &str) -> Result<()> {
    edit(path, |doc| {
        let effect = effect_table(look(doc));
        effect["name"] = value(name);
        effect.remove("params");
    })
}

/// Replaces the settings of the effect for every device.
pub fn set_effect_params(path: &Path, params: &toml::Table) -> Result<()> {
    edit(path, |doc| {
        effect_table(look(doc))["params"] = Item::Table(to_table(params));
    })
}

/// Switches to the profile called `name`, or back to the main settings with `None`.
pub fn use_profile(path: &Path, name: Option<&str>) -> Result<()> {
    edit(path, |doc| match name {
        Some(n) => doc["active_profile"] = value(n),
        None => {
            doc.remove("active_profile");
        }
    })
}

/// Saves the look in use now (effect, its settings, brightness) as the profile
/// `name`, replacing one of that name, and switches to it.
pub fn save_profile(path: &Path, name: &str) -> Result<()> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "give the profile a name");
    let cfg = crate::config::Config::load(path)?;
    edit(path, |doc| {
        let mut t = Table::new();
        t["name"] = value(name);
        t["brightness"] = value((cfg.brightness as f64 * 100.0).round() / 100.0);
        let mut effect = Table::new();
        effect["name"] = value(cfg.effect.name.as_str());
        if !cfg.effect.params.is_empty() {
            effect["params"] = Item::Table(to_table(&cfg.effect.params));
        }
        t["effect"] = Item::Table(effect);
        if !doc.get("profile").is_some_and(Item::is_array_of_tables) {
            doc.insert("profile", Item::ArrayOfTables(ArrayOfTables::new()));
        }
        if let Some(list) = doc["profile"].as_array_of_tables_mut() {
            let found = list.iter().position(|p| profile_name(p) == Some(name));
            match found {
                Some(i) => *list.get_mut(i).expect("found above") = t,
                None => list.push(t),
            }
        }
        doc["active_profile"] = value(name);
    })
}

/// Deletes the profile called `name`; if it was in use, the main settings come back.
pub fn delete_profile(path: &Path, name: &str) -> Result<()> {
    edit(path, |doc| {
        if let Some(list) = doc.get_mut("profile").and_then(Item::as_array_of_tables_mut) {
            list.retain(|p| profile_name(p) != Some(name));
            if list.is_empty() {
                doc.remove("profile");
            }
        }
        if doc.get("active_profile").and_then(Item::as_str) == Some(name) {
            doc.remove("active_profile");
        }
    })
}

/// The `[games.<id>]` table, made if missing. An old top-level `[wow]` table
/// moves there first, comments and all.
fn game_table<'a>(doc: &'a mut DocumentMut, id: &str) -> &'a mut Table {
    if !doc.get("games").is_some_and(Item::is_table) {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["games"] = Item::Table(t);
    }
    let legacy = (id == "wow").then(|| doc.remove("wow")).flatten();
    let games = doc["games"].as_table_mut().expect("made above");
    if let Some(Item::Table(old)) = legacy
        && !games.contains_key(id)
    {
        games.insert(id, Item::Table(old));
    }
    if !games.get(id).is_some_and(Item::is_table) {
        games[id] = Item::Table(Table::new());
    }
    games[id].as_table_mut().expect("made above")
}

fn known_game(id: &str) -> Result<&'static crate::games::GameInfo> {
    crate::games::info(id).with_context(|| format!("unknown game {id:?}"))
}

/// Turns reading game `id`, or its taking over the lights, on or off; `None`
/// leaves a setting as it is.
pub fn set_game(path: &Path, id: &str, enabled: Option<bool>, takeover: Option<bool>) -> Result<()> {
    known_game(id)?;
    edit(path, |doc| {
        let game = game_table(doc, id);
        if let Some(e) = enabled {
            game["enabled"] = value(e);
        }
        if let Some(t) = takeover {
            game["takeover"] = value(t);
        }
    })
}

/// Replaces the settings of game `id`'s effect for every variant (`variant`
/// `None`), or the ones a variant (a WoW class) has of its own; empty settings
/// remove a variant's own.
pub fn set_game_params(path: &Path, id: &str, variant: Option<&str>, params: &toml::Table) -> Result<()> {
    let info = known_game(id)?;
    let key = match variant {
        None => None,
        Some(v) => {
            let variants = info.variants.as_ref().with_context(|| format!("{} has no {v:?}", info.name))?;
            anyhow::ensure!(variants.list.contains(&v), "unknown {} {v:?}", variants.label.to_lowercase());
            Some((variants.key, v))
        }
    };
    edit(path, |doc| {
        let game = game_table(doc, id);
        match key {
            None => game["params"] = Item::Table(to_table(params)),
            Some((key, v)) => {
                if !game.get(key).is_some_and(Item::is_table) {
                    let mut t = Table::new();
                    t.set_implicit(true);
                    game[key] = Item::Table(t);
                }
                let Some(own) = game[key].as_table_mut() else { return };
                if params.is_empty() {
                    own.remove(v);
                } else {
                    own[v] = Item::Table(to_table(params));
                }
            }
        }
    })
}

/// A change to one device, as the settings page sends it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct DeviceEdit {
    /// The device's name in OpenRGB.
    pub name: String,
    /// Set for devices that share their name with another one.
    pub location: Option<String>,
    /// The config entry that applies now (its `match` and `location`), if any.
    pub config_match: Option<String>,
    pub config_location: Option<String>,
    pub rect: Option<Rect>,
    pub enabled: Option<bool>,
    /// The device's own brightness, 0.0 to 1.0.
    #[serde(default)]
    pub brightness: Option<f32>,
    /// Red, green and blue balance, 0.0 to 1.0 each.
    #[serde(default)]
    pub balance: Option<[f32; 3]>,
}

/// Places, sizes, enables or disables a device. Changes the entry that applies to it,
/// or adds one; a device that needs its location gets its own entry first in line.
pub fn set_device(path: &Path, d: &DeviceEdit) -> Result<()> {
    set_devices(path, std::slice::from_ref(d))
}

/// Several device changes in one write.
pub fn set_devices(path: &Path, edits: &[DeviceEdit]) -> Result<()> {
    edit(path, |doc| {
        if !doc.get("device").is_some_and(Item::is_array_of_tables) {
            doc.insert("device", Item::ArrayOfTables(ArrayOfTables::new()));
        }
        let Some(list) = doc["device"].as_array_of_tables_mut() else { return };
        for d in edits {
            apply_device(list, d);
        }
    })
}

fn apply_device(list: &mut ArrayOfTables, d: &DeviceEdit) {
    {

        let wanted_location = d.location.as_deref().or(d.config_location.as_deref());
        let found = d.config_match.as_ref().and_then(|m| {
            list.iter().position(|t| {
                t.get("match").and_then(Item::as_str) == Some(m.as_str())
                    && t.get("location").and_then(Item::as_str) == d.config_location.as_deref()
            })
        });
        // A shared entry (no location) must not move both of two identical devices.
        let shared = d.location.is_some() && d.config_location.is_none();
        let index = match found {
            Some(i) if !shared => i,
            _ => {
                let mut t = Table::new();
                t["match"] = value(d.name.as_str());
                // The whole name: another device whose name contains this one stays put.
                t["exact"] = value(true);
                if let Some(l) = wanted_location {
                    t["location"] = value(l);
                }
                let mut tables: Vec<Table> = list.iter().cloned().collect();
                // First in line, so it wins over broader entries.
                tables.insert(0, t);
                *list = tables.into_iter().collect();
                0
            }
        };
        let Some(entry) = list.get_mut(index) else { return };
        if let Some(r) = d.rect {
            let round = |v: f32| ((v.clamp(-1.0, 2.0) as f64) * 1000.0).round() / 1000.0;
            entry["x"] = value(round(r.x));
            entry["y"] = value(round(r.y));
            entry["width"] = value(round(r.w.max(0.01)));
            entry["height"] = value(round(r.h.max(0.01)));
        }
        if let Some(e) = d.enabled {
            entry["enabled"] = value(e);
        }
        let level = |v: f32| (v.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0;
        if let Some(b) = d.brightness {
            entry["brightness"] = value(level(b));
        }
        if let Some(rgb) = d.balance {
            for (key, v) in ["red", "green", "blue"].into_iter().zip(rgb) {
                entry[key] = value(level(v));
            }
        }
    }
}

fn to_table(params: &toml::Table) -> Table {
    let mut t = Table::new();
    for (k, v) in params {
        let item = match v {
            toml::Value::String(s) => value(s.as_str()),
            toml::Value::Integer(i) => value(*i),
            toml::Value::Float(f) => value(*f),
            toml::Value::Boolean(b) => value(*b),
            _ => continue,
        };
        t[k.as_str()] = item;
    }
    t
}

/// Sets a yes/no setting at the top of the config, such as `off_while_away`.
pub fn set_flag(path: &Path, key: &str, on: bool) -> Result<()> {
    edit(path, |doc| doc[key] = value(on))
}

pub fn set_brightness(path: &Path, brightness: f32) -> Result<()> {
    // Round so the file shows 0.75, not 0.75000001.
    let b = (brightness.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0;
    edit(path, |doc| look(doc)["brightness"] = value(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, DEFAULT_CONFIG};

    #[test]
    fn edits_keep_comments_and_parse() {
        let dir = std::env::temp_dir().join(format!("glowstarling-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();

        set_effect(&path, "wow").unwrap();
        set_brightness(&path, 0.5).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# Overall brightness"), "comments survive");
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.effect.name, "wow");
        assert!(cfg.effect.params.is_empty(), "old effect settings are dropped");
        assert_eq!(cfg.brightness, 0.5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn profiles_take_their_own_changes() {
        let dir = std::env::temp_dir().join(format!("glowstarling-edit3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();

        set_brightness(&path, 0.8).unwrap();
        save_profile(&path, "Work").unwrap();
        // Changes now go to the profile; the main settings keep theirs.
        set_effect(&path, "static").unwrap();
        set_brightness(&path, 0.3).unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!((cfg.effect.name.as_str(), cfg.brightness), ("static", 0.3));

        use_profile(&path, None).unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!((cfg.effect.name.as_str(), cfg.brightness), ("rainbow_wave", 0.8));

        use_profile(&path, Some("Work")).unwrap();
        assert_eq!(Config::load(&path).unwrap().effect.name, "static");
        delete_profile(&path, "Work").unwrap();
        let cfg = Config::load(&path).unwrap();
        assert!(cfg.profiles.is_empty() && cfg.active_profile.is_empty());
        assert_eq!(cfg.effect.name, "rainbow_wave");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn devices_params_and_game_edits() {
        let dir = std::env::temp_dir().join(format!("glowstarling-edit2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            "[effect]\nname = \"static\"\n\n# fans\n[[device]]\nmatch = \"Commander\"\n[device.zones]\n\"Fan 1\" = 8\n\n[[device]]\nmatch = \"Vengeance\"\nenabled = true\n",
        )
        .unwrap();

        let mut params = toml::Table::new();
        params.insert("color".into(), toml::Value::String("#00ff00".into()));
        set_effect_params(&path, &params).unwrap();
        // An old [wow] section moves to [games.wow] with its settings.
        std::fs::write(&path, std::fs::read_to_string(&path).unwrap() + "
# my wow
[wow]
enabled = true
").unwrap();
        set_game(&path, "wow", None, Some(false)).unwrap();
        let mut dim = toml::Table::new();
        dim.insert("ambient".into(), toml::Value::Float(0.3));
        set_game_params(&path, "wow", Some("warlock"), &dim).unwrap();
        set_game_params(&path, "wow", Some("mage"), &dim).unwrap();
        set_game_params(&path, "wow", Some("mage"), &toml::Table::new()).unwrap();
        assert!(set_game_params(&path, "wow", Some("x]
[evil"), &dim).is_err());
        assert!(set_game(&path, "nope", Some(true), None).is_err());

        // The fan entry keeps its zones when moved.
        let rect = Rect { x: 0.25, y: 0.5, w: 0.2, h: 0.3 };
        let fan = DeviceEdit {
            name: "Corsair Commander Core".into(),
            location: None,
            config_match: Some("Commander".into()),
            config_location: None,
            rect: Some(rect),
            enabled: None,
            brightness: Some(0.5),
            balance: Some([1.0, 0.9, 0.754]),
        };
        set_device(&path, &fan).unwrap();
        // One of two identical RAM sticks gets its own entry, ahead of the shared one.
        let ram = DeviceEdit {
            name: "Corsair Vengeance".into(),
            location: Some("address 0x59".into()),
            config_match: Some("Vengeance".into()),
            config_location: None,
            rect: None,
            enabled: Some(false),
            brightness: None,
            balance: None,
        };
        set_device(&path, &ram).unwrap();
        // A new device gets an entry too.
        let kb = DeviceEdit {
            name: "Apex Pro".into(),
            location: None,
            config_match: None,
            config_location: None,
            rect: Some(rect),
            enabled: None,
            brightness: None,
            balance: None,
        };
        set_device(&path, &kb).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# fans"), "comments survive:\n{text}");
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.effect.params["color"].as_str(), Some("#00ff00"));
        let wow = cfg.game("wow");
        let info = &crate::wow::INFO;
        assert!(!wow.takeover && wow.enabled);
        assert!(!text.contains("
[wow]") && text.contains("[games.wow]"), "moved:
{text}");
        assert_eq!(wow.params_for(info, "warlock")["ambient"].as_float(), Some(0.3));
        assert!(!wow.has_own(info, "mage"), "emptied class removed");
        let fan = cfg.device_for("Corsair Commander Core", "").unwrap();
        assert_eq!((fan.x, fan.width), (Some(0.25), Some(0.2)));
        assert_eq!(fan.zones["Fan 1"], 8);
        assert_eq!((fan.brightness, fan.blue), (Some(0.5), Some(0.75)));
        assert_eq!(fan.gain(), [0.5, 0.45, 0.375]);
        assert!(!cfg.device_for("Corsair Vengeance", "I2C, address 0x59").unwrap().enabled);
        assert!(cfg.device_for("Corsair Vengeance", "I2C, address 0x5B").unwrap().enabled, "the other stick:\n{text}");
        assert_eq!(cfg.device_for("Apex Pro", "").unwrap().y, Some(0.5));
        assert!(cfg.device_for("Apex Pro TKL", "").is_none(), "a longer name is another device:
{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

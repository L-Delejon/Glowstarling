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

/// Picks the effect for every device that doesn't choose its own.
/// The previous effect's settings are dropped: they rarely fit another effect.
pub fn set_effect(path: &Path, name: &str) -> Result<()> {
    edit(path, |doc| {
        if !doc.get("effect").is_some_and(Item::is_table) {
            doc["effect"] = Item::Table(Table::new());
        }
        let effect = &mut doc["effect"];
        effect["name"] = value(name);
        if let Some(t) = effect.as_table_mut() {
            t.remove("params");
        }
    })
}

/// Replaces the settings of the effect for every device.
pub fn set_effect_params(path: &Path, params: &toml::Table) -> Result<()> {
    edit(path, |doc| {
        if !doc.get("effect").is_some_and(Item::is_table) {
            doc["effect"] = Item::Table(Table::new());
        }
        doc["effect"]["params"] = Item::Table(to_table(params));
    })
}

/// Settings for World of Warcraft; `None` leaves a setting as it is.
pub fn set_wow(path: &Path, enabled: Option<bool>, takeover: Option<bool>) -> Result<()> {
    edit(path, |doc| {
        if !doc.get("wow").is_some_and(Item::is_table) {
            doc["wow"] = Item::Table(Table::new());
        }
        if let Some(e) = enabled {
            doc["wow"]["enabled"] = value(e);
        }
        if let Some(t) = takeover {
            doc["wow"]["takeover"] = value(t);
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

pub fn set_brightness(path: &Path, brightness: f32) -> Result<()> {
    // Round so the file shows 0.75, not 0.75000001.
    let b = (brightness.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0;
    edit(path, |doc| doc["brightness"] = value(b))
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
    fn devices_params_and_wow_edits() {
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
        set_wow(&path, None, Some(false)).unwrap();

        // The fan entry keeps its zones when moved.
        let rect = Rect { x: 0.25, y: 0.5, w: 0.2, h: 0.3 };
        let fan = DeviceEdit {
            name: "Corsair Commander Core".into(),
            location: None,
            config_match: Some("Commander".into()),
            config_location: None,
            rect: Some(rect),
            enabled: None,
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
        };
        set_device(&path, &kb).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# fans"), "comments survive:\n{text}");
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.effect.params["color"].as_str(), Some("#00ff00"));
        assert!(!cfg.wow.takeover);
        let fan = cfg.device_for("Corsair Commander Core", "").unwrap();
        assert_eq!((fan.x, fan.width), (Some(0.25), Some(0.2)));
        assert_eq!(fan.zones["Fan 1"], 8);
        assert!(!cfg.device_for("Corsair Vengeance", "I2C, address 0x59").unwrap().enabled);
        assert!(cfg.device_for("Corsair Vengeance", "I2C, address 0x5B").unwrap().enabled, "the other stick:\n{text}");
        assert_eq!(cfg.device_for("Apex Pro", "").unwrap().y, Some(0.5));
        assert!(cfg.device_for("Apex Pro TKL", "").is_none(), "a longer name is another device:
{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

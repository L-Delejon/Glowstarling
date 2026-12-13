//! Lua effects.
//!
//! An effect is a Lua script that defines:
//!
//! ```lua
//! effect = { name = "My Effect", static = false, params = { speed = 1.0 } }
//! -- Optional: uniform = true when every LED shows the same color (pixel() is
//! -- then asked once per device), fps = 15 for slow effects that need fewer frames.
//! function frame(t, dt) end              -- optional, once per frame
//! function pixel(x, y, lx, ly, zx, zy)   -- required, once per LED
//!   return r, g, b                       -- 0.0 to 1.0
//! end
//! ```
//!
//! `x, y` are the LED's position on the whole canvas, `lx, ly` its position inside
//! its own device, `zx, zy` inside its own zone (a keyboard's key grid, say); all
//! run from 0.0 to 1.0. Scripts get a sandbox with only
//! the `math`, `string` and `table` libraries, plus the helpers in `prelude.lua`,
//! the `params` table, `device_type`, and the `wow` table. Effects that use them
//! also get `screen.color(x, y)`, `audio` (`level`, `bass`, `mid`, `treble`,
//! `bands[1..16]`) and `keys.hits` (recent key presses: `x`, `y`, `age`); see
//! `inputs.rs`.

use crate::inputs::{InputState, Needs};
use crate::layout::LedPos;
use crate::games::{self, Games};
use anyhow::{Context, Result, anyhow, bail};
use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The longest an effect may take to load, or to draw one frame, before it is
/// stopped: a script stuck in a loop must not freeze the lights or the app.
const TIME_LIMIT: Duration = Duration::from_secs(1);

const PRELUDE: &str = include_str!("../effects/prelude.lua");

const BUILTIN: &[(&str, &str)] = &[
    ("static", include_str!("../effects/static.lua")),
    ("breathing", include_str!("../effects/breathing.lua")),
    ("rainbow_wave", include_str!("../effects/rainbow_wave.lua")),
    ("spectrum_cycle", include_str!("../effects/spectrum_cycle.lua")),
    ("color_wave", include_str!("../effects/color_wave.lua")),
    ("screen_ambience", include_str!("../effects/screen_ambience.lua")),
    ("audio_visualizer", include_str!("../effects/audio_visualizer.lua")),
    ("typing_ripple", include_str!("../effects/typing_ripple.lua")),
    ("starry_night", include_str!("../effects/starry_night.lua")),
    ("fire", include_str!("../effects/fire.lua")),
    ("digital_rain", include_str!("../effects/digital_rain.lua")),
    ("visor", include_str!("../effects/visor.lua")),
    ("comet", include_str!("../effects/comet.lua")),
    ("marquee", include_str!("../effects/marquee.lua")),
    ("lightning", include_str!("../effects/lightning.lua")),
    ("super_saiyan", include_str!("../effects/super_saiyan.lua")),
    ("shadow_rise", include_str!("../effects/shadow_rise.lua")),
    ("hollow_purple", include_str!("../effects/hollow_purple.lua")),
    ("water_to_sun", include_str!("../effects/water_to_sun.lua")),
    ("drums_of_liberation", include_str!("../effects/drums_of_liberation.lua")),
    ("one_for_all", include_str!("../effects/one_for_all.lua")),
    ("sharingan", include_str!("../effects/sharingan.lua")),
    ("field_of_flowers", include_str!("../effects/field_of_flowers.lua")),
    ("mind_reader", include_str!("../effects/mind_reader.lua")),
    ("invincible_star", include_str!("../effects/invincible_star.lua")),
    ("frost_and_chaos", include_str!("../effects/frost_and_chaos.lua")),
    ("silk_threads", include_str!("../effects/silk_threads.lua")),
    ("aurora", include_str!("../effects/aurora.lua")),
    ("police", include_str!("../effects/police.lua")),
    ("spiral", include_str!("../effects/spiral.lua")),
    ("wow", include_str!("../effects/wow.lua")),
];

#[derive(Debug, Clone)]
pub struct EffectSource {
    pub id: String,
    pub code: String,
    pub builtin: bool,
}

/// Whether `id` names a built-in effect (one a user effect may replace).
pub fn is_builtin(id: &str) -> bool {
    BUILTIN.iter().any(|(b, _)| *b == id)
}

/// Built-in effects followed by user effects from `dir`; a user effect with the
/// same id replaces the built-in one.
pub fn available(dir: &Path) -> Vec<EffectSource> {
    let mut list: Vec<EffectSource> = BUILTIN
        .iter()
        .map(|(id, code)| EffectSource { id: id.to_string(), code: code.to_string(), builtin: true })
        .collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lua")))
            .collect();
        paths.sort();
        for path in paths {
            let (Some(id), Ok(code)) = (path.file_stem().and_then(|s| s.to_str()), std::fs::read_to_string(&path))
            else {
                continue;
            };
            let src = EffectSource { id: id.to_string(), code, builtin: false };
            match list.iter_mut().find(|e| e.id == src.id) {
                Some(existing) => *existing = src,
                None => list.push(src),
            }
        }
    }
    list
}

pub fn find(dir: &Path, id: &str) -> Result<EffectSource> {
    let all = available(dir);
    all.iter().find(|e| e.id == id).cloned().ok_or_else(|| {
        let names: Vec<_> = all.iter().map(|e| e.id.as_str()).collect();
        anyhow!("unknown effect {id:?}; available effects: {}", names.join(", "))
    })
}

pub struct Effect {
    lua: Lua,
    frame: Option<Function>,
    pixel: Function,
    /// One Lua table per game (`wow`), and whether the effect reads it.
    games: Vec<(&'static str, Table, bool)>,
    audio: Table,
    keys: Table,
    /// The screen colors `screen.color` reads.
    screen: Rc<RefCell<InputState>>,
    /// Inputs the effect reads.
    pub needs: Needs,
    /// When the script running now must stop by.
    deadline: Rc<Cell<Instant>>,
    pub id: String,
    pub name: String,
    pub is_static: bool,
    /// Every LED shows the same color: `pixel` is asked once per device.
    pub uniform: bool,
    /// Frames per second the effect needs, if fewer than the configured rate.
    pub fps: Option<u32>,
    /// The settings the effect offers, with their default values.
    pub defaults: toml::Table,
}

impl Effect {
    pub fn load(src: &EffectSource, params: &toml::Table) -> Result<Effect> {
        let lua = Lua::new_with(StdLib::MATH | StdLib::STRING | StdLib::TABLE, LuaOptions::default())
            .map_err(|e| anyhow!("starting Lua: {e}"))?;
        let ctx = |what: &str| format!("effect {:?}: {what}", src.id);

        let deadline = Rc::new(Cell::new(Instant::now() + TIME_LIMIT));
        let limit = deadline.clone();
        let triggers = HookTriggers { every_nth_instruction: Some(10_000), ..HookTriggers::new() };
        lua.set_hook(triggers, move |_, _| {
            if Instant::now() > limit.get() {
                return Err(mlua::Error::RuntimeError(format!(
                    "took longer than {} s (stuck in a loop?)",
                    TIME_LIMIT.as_secs()
                )));
            }
            Ok(VmState::Continue)
        })
        .map_err(lua_err)?;

        lua.load(PRELUDE).set_name("prelude").exec().map_err(|e| anyhow!("{}: {e}", ctx("prelude")))?;
        let mut game_tables = Vec::with_capacity(games::ALL.len());
        for g in games::ALL {
            let t = lua.create_table().map_err(lua_err)?;
            lua.globals().set(g.lua_name, &t).map_err(lua_err)?;
            game_tables.push((g.id, t, src.code.contains(&format!("{}.", g.lua_name))));
        }
        let screen = Rc::new(RefCell::new(InputState::default()));
        let screen_table = lua.create_table().map_err(lua_err)?;
        let grid = screen.clone();
        let color = lua
            .create_function(move |_, (x, y): (f32, f32)| {
                let [r, g, b] = grid.borrow().screen_color(x, y);
                Ok((r, g, b))
            })
            .map_err(lua_err)?;
        screen_table.set("color", color).map_err(lua_err)?;
        lua.globals().set("screen", screen_table).map_err(lua_err)?;
        let audio = lua.create_table().map_err(lua_err)?;
        let bands = lua.create_table().map_err(lua_err)?;
        for i in 1..=crate::inputs::BANDS {
            bands.set(i, 0.0).map_err(lua_err)?;
        }
        audio.set("bands", bands).map_err(lua_err)?;
        for k in ["level", "bass", "mid", "treble"] {
            audio.set(k, 0.0).map_err(lua_err)?;
        }
        lua.globals().set("audio", &audio).map_err(lua_err)?;
        let keys = lua.create_table().map_err(lua_err)?;
        keys.set("hits", lua.create_table().map_err(lua_err)?).map_err(lua_err)?;
        lua.globals().set("keys", &keys).map_err(lua_err)?;
        lua.globals().set("device_type", "").map_err(lua_err)?;
        lua.load(&src.code).set_name(src.id.as_str()).exec().map_err(|e| anyhow!("{}: {e}", ctx("loading")))?;

        let globals = lua.globals();
        let meta: Option<Table> = globals.get("effect").map_err(lua_err)?;
        let (name, is_static, defaults) = match &meta {
            Some(m) => (
                m.get::<Option<String>>("name").map_err(lua_err)?.unwrap_or_else(|| src.id.clone()),
                m.get::<Option<bool>>("static").map_err(lua_err)?.unwrap_or(false),
                m.get::<Option<Table>>("params").map_err(lua_err)?,
            ),
            None => (src.id.clone(), false, None),
        };
        let (uniform, fps) = match &meta {
            Some(m) => (
                m.get::<Option<bool>>("uniform").map_err(lua_err)?.unwrap_or(false),
                m.get::<Option<u32>>("fps").map_err(lua_err)?.map(|f| f.clamp(1, 144)),
            ),
            None => (false, None),
        };

        let merged = lua.create_table().map_err(lua_err)?;
        let mut default_values = toml::Table::new();
        if let Some(defaults) = &defaults {
            for pair in defaults.pairs::<Value, Value>() {
                let (k, v) = pair.map_err(lua_err)?;
                if let (Value::String(key), Some(tv)) = (&k, lua_to_toml(&v)) {
                    default_values.insert(key.to_string_lossy().to_string(), tv);
                }
                merged.set(k, v).map_err(lua_err)?;
            }
        }
        for (key, value) in params {
            let known = defaults.as_ref().map(|d| d.contains_key(key.as_str()).unwrap_or(false)).unwrap_or(false);
            if !known {
                log!("Warning: effect {:?} has no parameter {key:?}; it is ignored", src.id);
                continue;
            }
            merged.set(key.as_str(), toml_to_lua(&lua, value)?).map_err(lua_err)?;
        }
        globals.set("params", merged).map_err(lua_err)?;

        let pixel: Function = globals
            .get::<Option<Function>>("pixel")
            .map_err(lua_err)?
            .with_context(|| ctx("it does not define pixel(x, y, lx, ly)"))?;
        let frame: Option<Function> = globals.get("frame").map_err(lua_err)?;

        Ok(Effect {
            lua,
            frame,
            pixel,
            games: game_tables,
            audio,
            keys,
            screen,
            needs: Needs::of(&src.code),
            deadline,
            id: src.id.clone(),
            name,
            is_static,
            uniform,
            fps,
            defaults: default_values,
        })
    }

    /// Runs once per frame, before any `pixel` calls. The frame's time limit
    /// covers those calls too.
    pub fn begin_frame(&self, t: f64, dt: f64, games: &Games, inputs: &InputState) -> Result<()> {
        self.deadline.set(Instant::now() + TIME_LIMIT);
        for (id, table, reads) in &self.games {
            if let (true, Some(g)) = (*reads, games.get(id)) {
                g.write_lua(table).map_err(lua_err)?;
            }
        }
        self.update_inputs(inputs).map_err(lua_err)?;
        if let Some(f) = &self.frame {
            f.call::<()>((t, dt)).map_err(|e| anyhow!("effect {:?} frame(): {e}", self.id))?;
        }
        Ok(())
    }

    /// Ids of the games this effect reads (`wow.health`...).
    pub fn reads_games(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.games.iter().filter(|g| g.2).map(|g| g.0)
    }

    pub fn set_device_type(&self, type_name: &str) -> Result<()> {
        self.lua.globals().set("device_type", type_name).map_err(lua_err)
    }

    pub fn pixel(&self, p: LedPos) -> Result<[f32; 3]> {
        let (r, g, b) = self
            .pixel
            .call::<(Option<f32>, Option<f32>, Option<f32>)>((p.x, p.y, p.lx, p.ly, p.zx, p.zy))
            .map_err(|e| anyhow!("effect {:?} pixel(): {e}", self.id))?;
        Ok([r.unwrap_or(0.0), g.unwrap_or(0.0), b.unwrap_or(0.0)])
    }

    fn update_inputs(&self, inputs: &InputState) -> mlua::Result<()> {
        if self.needs.screen {
            self.screen.borrow_mut().screen.clone_from(&inputs.screen);
        }
        if self.needs.audio {
            let a = &inputs.audio;
            self.audio.set("level", a.level)?;
            self.audio.set("bass", a.bass)?;
            self.audio.set("mid", a.mid)?;
            self.audio.set("treble", a.treble)?;
            let bands: Table = self.audio.get("bands")?;
            for (i, v) in a.bands.iter().enumerate() {
                bands.raw_set(i + 1, *v)?;
            }
        }
        if self.needs.keys {
            let hits = self.lua.create_table()?;
            for (i, h) in inputs.hits.iter().enumerate() {
                let t = self.lua.create_table()?;
                t.raw_set("x", h.x)?;
                t.raw_set("y", h.y)?;
                t.raw_set("age", h.age)?;
                hits.raw_set(i + 1, t)?;
            }
            self.keys.set("hits", hits)?;
        }
        Ok(())
    }
}

fn lua_err(e: mlua::Error) -> anyhow::Error {
    anyhow!("{e}")
}

/// Simple Lua values as TOML, for showing effect settings. Tables and functions are skipped.
fn lua_to_toml(v: &Value) -> Option<toml::Value> {
    match v {
        Value::Boolean(b) => Some(toml::Value::Boolean(*b)),
        Value::Integer(i) => Some(toml::Value::Integer(*i)),
        Value::Number(n) => Some(toml::Value::Float(*n)),
        Value::String(s) => Some(toml::Value::String(s.to_string_lossy().to_string())),
        _ => None,
    }
}

fn toml_to_lua(lua: &Lua, v: &toml::Value) -> Result<Value> {
    Ok(match v {
        toml::Value::String(s) => Value::String(lua.create_string(s).map_err(lua_err)?),
        toml::Value::Integer(i) => Value::Integer(*i),
        toml::Value::Float(f) => Value::Number(*f),
        toml::Value::Boolean(b) => Value::Boolean(*b),
        other => bail!("unsupported effect parameter value {other}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The addon's spell lists, run outside the game: spells get the kinds the
    /// lights are made for, and the ids agree with the app's.
    #[test]
    fn wow_addon_sorts_spells_by_kind() {
        let lua = Lua::new();
        lua.load(include_str!("../../../wow-addon/Glowstarling/Spells.lua")).set_name("Spells.lua").exec().unwrap();
        let spells: Table = lua.globals().get("GlowstarlingSpells").unwrap();
        let kind: mlua::Function = spells.get("kind").unwrap();
        let of = |name: &str, class: &str| kind.call::<Option<String>>((name, class)).unwrap();
        let cases = [
            ("Immolate", "WARLOCK", Some("fire")),
            ("Drain Life", "WARLOCK", Some("drain")),
            ("Curse of Agony", "WARLOCK", Some("shadow")),
            ("Bane of Havoc", "WARLOCK", Some("shadow")),
            ("Death Coil", "WARLOCK", Some("shadow")),
            ("Summon Felhunter", "WARLOCK", Some("fel")),
            ("Moonfire", "DRUID", Some("arcane")),
            ("Starfire", "DRUID", Some("arcane")),
            ("Rip", "DRUID", Some("blood")),
            ("Healing Touch", "DRUID", Some("nature")),
            ("Fireball", "MAGE", Some("fire")),
            ("Frostbolt", "MAGE", Some("frost")),
            ("Frostfire Bolt", "MAGE", Some("fire")),
            ("Mortal Strike", "WARRIOR", Some("physical")),
            ("Thunder Clap", "WARRIOR", Some("lightning")),
            ("Victory Rush", "WARRIOR", Some("blood")),
            ("Lightning Bolt", "SHAMAN", Some("lightning")),
            ("Riptide", "SHAMAN", Some("water")),
            ("Healing Wave", "SHAMAN", Some("water")),
            ("Deadly Poison", "ROGUE", Some("plague")),
            ("Shank", "ROGUE", Some("physical")),
            ("Mind Flay", "PRIEST", Some("shadow")),
            ("Penance", "PRIEST", Some("holy")),
            ("Flash of Light", "PALADIN", Some("holy")),
            ("Holy Strike", "PALADIN", Some("holy")),
            ("Aimed Shot", "HUNTER", Some("physical")),
            ("Serpent Sting", "HUNTER", Some("plague")),
            ("Arcane Shot", "HUNTER", Some("arcane")),
            // Repeating attacks never light up, not even with the class default.
            ("Auto Shot", "HUNTER", None),
            ("Shoot", "WARLOCK", None),
            // Not listed: words decide, a word's start only.
            ("Brand New Icebolt", "MAGE", Some("frost")),
            ("Seal of Something New", "PALADIN", Some("holy")),
            ("Blessing of Kings", "PRIEST", Some("holy")),
            ("Some Strange Spell", "WARRIOR", Some("physical")),
            ("Some Strange Spell", "WARLOCK", None),
            ("Hearthstone", "WARLOCK", None),
        ];
        for (name, class, want) in cases {
            assert_eq!(of(name, class).as_deref(), want, "{name} for a {class}");
        }
        // Only the class default: the addon skips these out of combat.
        let guess = |name: &str, class: &str| kind.call::<(Option<String>, Option<bool>)>((name, class)).unwrap();
        assert_eq!(guess("Hearthstone", "WARRIOR"), (Some("physical".into()), Some(true)));
        assert_eq!(guess("Mortal Strike", "WARRIOR"), (Some("physical".into()), None));
        let ignored: mlua::Function = spells.get("ignored").unwrap();
        assert!(ignored.call::<bool>("Auto Shot").unwrap() && !ignored.call::<bool>("Aimed Shot").unwrap());
        // Every kind the addon sends is one the app knows, under the same id.
        let styles: Table = spells.get("STYLES").unwrap();
        for pair in styles.pairs::<String, u8>() {
            let (name, id) = pair.unwrap();
            assert_eq!(crate::wow::spell_style_name(id), Some(name.as_str()), "style id {id}");
        }
    }

    #[test]
    fn effects_stuck_in_a_loop_are_stopped() {
        let src = |code: &str| EffectSource { id: "stuck".into(), code: code.into(), builtin: false };
        let err = Effect::load(&src("while true do end"), &toml::Table::new()).err().unwrap();
        assert!(format!("{err:#}").contains("took longer"), "{err:#}");
        let fx = Effect::load(&src("function pixel() while true do end end"), &toml::Table::new()).unwrap();
        fx.begin_frame(0.0, 0.0, &Games::none(), &Default::default()).unwrap();
        let p = LedPos::default();
        assert!(fx.pixel(p).is_err());
    }

    #[test]
    fn wow_addon_compiles() {
        let lua = Lua::new();
        lua.load(include_str!("../../../wow-addon/Glowstarling/Glowstarling.lua"))
            .set_name("Glowstarling.lua")
            .into_function()
            .expect("the WoW addon has a syntax error");
    }

    fn pos(x: f32) -> LedPos {
        LedPos { x, y: 0.5, lx: x, ly: 0.5, zx: x, zy: 0.5 }
    }

    #[test]
    fn every_builtin_effect_loads_and_renders() {
        use crate::wow::{WowGame, WowState};
        let dir = Path::new("does-not-exist");
        for src in available(dir) {
            let fx = Effect::load(&src, &toml::Table::new()).unwrap();
            for active in [false, true] {
                let wow = WowState { active, health: 0.2, ..WowState::default() };
                let games = Games::of(vec![Box::new(WowGame::showing(wow))]);
                fx.begin_frame(1.5, 0.033, &games, &Default::default()).unwrap();
                for dt in ["keyboard", "led strip"] {
                    fx.set_device_type(dt).unwrap();
                    for i in 0..10 {
                        let c = fx.pixel(pos(i as f32 / 10.0)).unwrap();
                        assert!(c.iter().all(|v| v.is_finite()), "{} gave {c:?}", src.id);
                    }
                }
            }
        }
    }

    /// The screen, the sound and key presses reach the effects that read them.
    #[test]
    fn input_effects_follow_their_inputs() {
        use crate::inputs::{GRID_H, GRID_W, Hit, InputState};
        let load = |id: &str| Effect::load(&find(Path::new("none"), id).unwrap(), &toml::Table::new()).unwrap();
        let at = |x: f32, y: f32| LedPos { x, y, lx: 0.5, ly: 0.5, ..Default::default() };
        let calm = Games::none();

        let screen = load("screen_ambience");
        assert!(screen.needs.screen && !screen.needs.audio);
        let red = InputState { screen: vec![[0.8, 0.1, 0.1]; GRID_W * GRID_H], ..Default::default() };
        screen.begin_frame(0.0, 0.0, &calm, &red).unwrap();
        let c = screen.pixel(at(0.3, 0.3)).unwrap();
        assert!(c[0] > 0.7 && c[1] < 0.1, "screen red {c:?}");

        let audio = load("audio_visualizer");
        assert!(audio.needs.audio);
        let mut loud_bass = InputState::default();
        loud_bass.audio.bands[0] = 1.0;
        loud_bass.audio.bands[1] = 1.0;
        audio.begin_frame(0.0, 0.0, &calm, &loud_bass).unwrap();
        let low = audio.pixel(at(0.0, 0.5)).unwrap();
        let high = audio.pixel(at(1.0, 0.5)).unwrap();
        assert!(low.iter().sum::<f32>() > 4.0 * high.iter().sum::<f32>(), "bass side {low:?} vs {high:?}");

        let ripple = load("typing_ripple");
        assert!(ripple.needs.keys);
        let typed = InputState { hits: vec![Hit { x: 0.5, y: 0.5, age: 0.5 }], ..Default::default() };
        ripple.begin_frame(0.0, 0.0, &calm, &typed).unwrap();
        // The ring is 0.3 canvas heights out after half a second.
        let on_ring = ripple.pixel(at(0.5, 0.8)).unwrap();
        let far = ripple.pixel(at(0.0, 0.0)).unwrap();
        assert!(on_ring[2] > far[2] + 0.3, "ring {on_ring:?} vs {far:?}");
    }

    #[test]
    fn config_params_override_defaults() {
        let src = find(Path::new("none"), "static").unwrap();
        let mut params = toml::Table::new();
        params.insert("color".into(), toml::Value::String("#00ff00".into()));
        let fx = Effect::load(&src, &params).unwrap();
        assert!(fx.is_static);
        fx.begin_frame(0.0, 0.0, &Games::none(), &Default::default()).unwrap();
        let [r, g, b] = fx.pixel(pos(0.5)).unwrap();
        assert!(r < 0.01 && g > 0.99 && b < 0.01);
    }

    #[test]
    fn sandbox_has_no_io_or_os() {
        let src = EffectSource {
            id: "evil".into(),
            code: "function pixel() return (io == nil and os == nil) and 1 or 0, \
                   (require == nil and dofile == nil) and 1 or 0, \
                   (loadfile == nil and load == nil) and 1 or 0 end"
                .into(),
            builtin: false,
        };
        let fx = Effect::load(&src, &toml::Table::new()).unwrap();
        assert_eq!(fx.pixel(pos(0.0)).unwrap(), [1.0, 1.0, 1.0]);
    }
}

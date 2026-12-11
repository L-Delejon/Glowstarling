//! World of Warcraft bridge.
//!
//! The Glowstarling addon draws a small 100x12-pixel strip in the bottom-right corner
//! of the game window. We read only that strip, and only while WoW is the
//! foreground window. Nothing touches the game process.
//!
//! The strip is drawn mirrored (turned 180 degrees), so that its corner sits in
//! the window's corner whatever its size; we turn the captured corner back before
//! decoding. Layout as decoded (physical pixels, keep in sync with
//! `wow-addon/Glowstarling/Glowstarling.lua`):
//!
//! | rows | content                                                                 |
//! |------|-------------------------------------------------------------------------|
//! | 0-1  | 50 bits, each a 2 px wide dark (0) or light (1) block, MSB first:       |
//! |      | sync 0xB2, flags, class id, power type, frame counter,                  |
//! |      | event id (4 bits), event sequence (4 bits), end bits 1 0                |
//! | 2-3  | health bar, 100 px: light fill on black                                 |
//! | 4-5  | power bar                                                               |
//! | 6-7  | target health bar                                                       |
//! | 8-9  | cast or channel progress bar                                            |
//! | 10-11| 16 more bits: marker 1001, style of the spell being cast (4 bits), style |
//! |      | of the last spell that went off (4 bits), spell sequence (4 bits): it    |
//! |      | steps each time a spell goes off; see `SPELL_STYLES`                    |
//!
//! "Light" is dark grey by default so the strip hardly shows (`/glowstarling bright`
//! in game makes it white). Two levels, black and not-black, survive the game's
//! gamma and brightness settings, which shift exact color values. Bars are drawn
//! by the game's own status bars, so they keep working where the game only lets
//! addons display (not read) health values.
//!
//! The addon aims for one strip unit per screen pixel, but the reader does not rely
//! on it: the sync byte starts with one light bit then a dark bit, so the width of
//! the first light run gives the actual scale (up to `MAX_SCALE`).

use super::{Game, GameInfo, Variants};
use std::time::{Duration, Instant};

pub const STRIP_W: usize = 100;
pub const STRIP_H: usize = 12;
const MAX_SCALE: usize = 4;
/// Screen area captured: room for the strip at up to `MAX_SCALE` pixels per unit.
pub const CAPTURE_W: usize = STRIP_W * MAX_SCALE;
pub const CAPTURE_H: usize = STRIP_H * MAX_SCALE;
const ROW: usize = 2;
const BIT_W: usize = 2;
const BITS: usize = 50;
const BAR_W: usize = 100;
const SYNC: u8 = 0xB2;
/// Darkest a light block can look: the addon draws dark grey (64 of 255), and
/// gamma or brightness settings may darken it further.
const LIGHT_MIN: u32 = 24;
const CAST_FLASH_LIFETIME: Duration = Duration::from_secs(1);
const STALE_AFTER: Duration = Duration::from_secs(2);
const EVENT_LIFETIME: Duration = Duration::from_secs(5);
/// A level-up, death, alert or ready check shows this long before a proc may replace it.
const BIG_EVENT_SHOWS_FOR: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WowEvent {
    LevelUp,
    Death,
    Alert,
    /// A spell went off: sent this way only by addons before 0.4, which had no
    /// spell sequence. Kept apart from the other events so frequent casts don't cut
    /// a level-up or death effect short.
    Cast,
    /// A proc: Clearcasting, Nightfall and the like (addon 0.5 and later).
    Proc,
    /// One of your long buffs (Arcane Intellect, Mark of the Wild, ...) wore off.
    BuffFaded,
    /// The group leader started a ready check.
    ReadyCheck,
}

impl WowEvent {
    fn from_id(id: u8) -> Option<WowEvent> {
        match id {
            1 => Some(WowEvent::LevelUp),
            2 => Some(WowEvent::Death),
            3 => Some(WowEvent::Alert),
            4 => Some(WowEvent::Cast),
            5 => Some(WowEvent::Proc),
            6 => Some(WowEvent::BuffFaded),
            7 => Some(WowEvent::ReadyCheck),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            WowEvent::LevelUp => "level_up",
            WowEvent::Death => "death",
            WowEvent::Alert => "alert",
            WowEvent::Cast => "cast",
            WowEvent::Proc => "proc",
            WowEvent::BuffFaded => "buff_faded",
            WowEvent::ReadyCheck => "ready_check",
        }
    }

    /// Frequent, small events: they don't replace a big one still showing.
    fn minor(self) -> bool {
        matches!(self, WowEvent::Proc | WowEvent::BuffFaded)
    }
}

/// What effects see. `active` is false when WoW is not in front or the addon is missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WowState {
    pub active: bool,
    pub health: f32,
    pub power: f32,
    pub target_health: f32,
    pub in_combat: bool,
    pub dead: bool,
    pub casting: bool,
    pub channeling: bool,
    pub has_target: bool,
    pub target_hostile: bool,
    pub resting: bool,
    pub mounted: bool,
    pub class_id: u8,
    pub power_type: u8,
    /// Cast or channel progress, 0..1 (0 when not casting).
    pub cast: f32,
    /// Style of the spell being cast or channeled (see `SPELL_STYLES`), 0 if none.
    pub spell: u8,
    /// Style of the last spell that went off, 0 if unknown.
    pub landed: u8,
    /// Most recent event other than a cast, and seconds since it happened.
    pub event: Option<(WowEvent, f32)>,
    /// Seconds since the last spell went off, for about a second after.
    pub cast_flash: Option<f32>,
}

/// Classes by class id (1 is warrior), as effects and the config name them.
pub const CLASS_NAMES: [&str; 13] = [
    "warrior", "paladin", "hunter", "rogue", "priest", "death_knight", "shaman", "mage", "warlock", "monk", "druid",
    "demon_hunter", "evoker",
];

/// Class colors for lights, by class id: WoW's own class colors, made vivid enough
/// for LEDs (the game's warlock lavender, for one, looks washed out on a fan).
const CLASS_COLORS: [[f32; 3]; 13] = [
    [1.00, 0.45, 0.10],
    [1.00, 0.25, 0.60],
    [0.40, 1.00, 0.10],
    [1.00, 0.90, 0.00],
    [0.85, 0.90, 1.00],
    [1.00, 0.00, 0.10],
    [0.00, 0.35, 1.00],
    [0.10, 0.70, 1.00],
    [0.50, 0.00, 1.00],
    [0.00, 1.00, 0.45],
    [1.00, 0.35, 0.00],
    [0.60, 0.00, 1.00],
    [0.10, 0.80, 0.55],
];

/// Kinds of spells, sorted by the addon from spell names, so effects can give
/// each its own look. Ids match `STYLES` in the addon.
pub const SPELL_STYLES: [&str; 15] = [
    "", "fire", "shadow", "drain", "fel", "chaos", "frost", "arcane", "nature", "holy", "physical", "lightning", "blood",
    "plague", "water",
];

/// Name of a spell style id, `None` for none or unknown.
pub fn spell_style_name(id: u8) -> Option<&'static str> {
    SPELL_STYLES.get(id as usize).copied().filter(|s| !s.is_empty())
}

impl WowState {
    /// Short description for the tray tooltip, e.g. "warlock, in combat".
    pub fn summary(&self) -> String {
        let state = if self.dead {
            "dead"
        } else if self.in_combat {
            "in combat"
        } else if self.mounted {
            "mounted"
        } else if self.resting {
            "resting"
        } else {
            "out of combat"
        };
        format!("{}, {state}", self.class_name())
    }

    pub fn class_name(&self) -> &'static str {
        CLASS_NAMES.get((self.class_id as usize).wrapping_sub(1)).copied().unwrap_or("unknown")
    }

    pub fn class_color(&self) -> [f32; 3] {
        CLASS_COLORS.get((self.class_id as usize).wrapping_sub(1)).copied().unwrap_or([0.2, 0.4, 1.0])
    }

    pub fn power_color(&self) -> [f32; 3] {
        match self.power_type {
            1 => [1.0, 0.0, 0.0],          // rage
            2 => [1.0, 0.5, 0.25],         // focus
            3 => [1.0, 1.0, 0.0],          // energy
            6 => [0.0, 0.82, 1.0],         // runic power
            8 => [0.3, 0.52, 0.9],         // astral power
            11 => [0.0, 0.5, 1.0],         // maelstrom
            13 => [0.4, 0.0, 0.8],         // insanity
            17 => [0.79, 0.26, 0.99],      // fury
            18 => [1.0, 0.61, 0.0],        // pain
            _ => [0.0, 0.44, 1.0],         // mana and everything else
        }
    }
}

/// Values decoded from one capture of the strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Raw {
    pub flags: u8,
    pub class_id: u8,
    pub power_type: u8,
    pub counter: u8,
    pub event_id: u8,
    pub event_seq: u8,
    pub health: f32,
    pub power: f32,
    pub target_health: f32,
    pub cast: f32,
    pub spell: u8,
    pub landed: u8,
    /// Steps each time a spell goes off; `None` from addons before 0.4.
    pub spell_seq: Option<u8>,
}

/// Screen pixels per strip unit, read from the top row of bits. `lit(x)` tells
/// whether pixel column `x` of that row is white.
///
/// The sync byte 1011_0010 starts with light runs ending after bits 1, 4 and 7,
/// and bit 48 (always light) ends after bit 49 before dark bit 49. Each step
/// refines the estimate over a longer distance, so it stays accurate at the far
/// end of the strip.
fn measure_scale(lit: impl Fn(usize) -> bool) -> Option<f32> {
    // End (exclusive) of the n-th white run, counting from 1.
    let mut x = 0;
    let mut ends = [0usize; 3];
    for end in &mut ends {
        while !lit(x) {
            x += 1;
            if x > CAPTURE_W {
                return None;
            }
        }
        while lit(x) {
            x += 1;
            if x > CAPTURE_W {
                return None;
            }
        }
        *end = x;
    }
    let unit = |bits: usize| (bits * BIT_W) as f32;
    let rough = ends[2] as f32 / unit(7);
    if rough < 0.75 || (ends[0] as f32 / rough - unit(1)).abs() > 1.0 || (ends[1] as f32 / rough - unit(4)).abs() > 1.0 {
        return None; // not the sync pattern
    }
    // The light-to-dark edge closest to the end of bit 48.
    let end = unit(49);
    let lo = ((end - 1.5) * rough) as usize;
    let hi = ((end + 1.5) * rough) as usize;
    let edge = (lo..=hi).filter(|&x| lit(x) && !lit(x + 1)).min_by_key(|&x| (x as f32 + 1.0 - end * rough).abs() as u32)?;
    Some((edge + 1) as f32 / end)
}

/// Decodes a top-down BGRA capture whose top-left pixel is the strip's corner.
/// `None` if the sync pattern is absent.
pub fn decode(bgra: &[u8], width: usize, height: usize) -> Option<Raw> {
    if width == 0 || bgra.len() < width * height * 4 {
        return None;
    }
    let lit = |x: usize, y: usize| {
        let i = (y * width + x) * 4;
        bgra[i] as u32 + bgra[i + 1] as u32 + bgra[i + 2] as u32 >= 3 * LIGHT_MIN
    };

    let scale = measure_scale(|x| x < width && lit(x, 1.min(height - 1)))?;
    if (STRIP_W as f32 * scale) as usize > width || (STRIP_H as f32 * scale) as usize > height {
        return None;
    }
    // Samples the pixel under the strip unit coordinate (ux, uy).
    let at = |ux: f32, uy: f32| lit((ux * scale) as usize, (uy * scale) as usize);

    let mut bits = [false; BITS];
    for (i, b) in bits.iter_mut().enumerate() {
        *b = at((i * BIT_W) as f32 + BIT_W as f32 / 2.0, ROW as f32 / 2.0);
    }
    let field = |start: usize, len: usize| bits[start..start + len].iter().fold(0u8, |v, &b| (v << 1) | b as u8);

    if field(0, 8) != SYNC || !bits[48] || bits[49] {
        return None;
    }
    // Row 5: more bits behind a 1001 marker.
    let row5: Vec<bool> = (0..16).map(|i| at((i * BIT_W) as f32 + BIT_W as f32 / 2.0, (5 * ROW) as f32 + ROW as f32 / 2.0)).collect();
    let field5 = |start: usize| row5[start..start + 4].iter().fold(0u8, |v, &b| (v << 1) | b as u8);
    let (spell, landed, spell_seq) =
        if field5(0) == 0b1001 { (field5(4), field5(8), Some(field5(12))) } else { (0, 0, None) };
    let bar = |n: usize| {
        let uy = (n * ROW) as f32 + ROW as f32 / 2.0;
        (0..BAR_W).filter(|&x| at(x as f32 + 0.5, uy)).count() as f32 / BAR_W as f32
    };
    Some(Raw {
        flags: field(8, 8),
        class_id: field(16, 8),
        power_type: field(24, 8),
        counter: field(32, 8),
        event_id: field(40, 4),
        event_seq: field(44, 4),
        health: bar(1),
        power: bar(2),
        target_health: bar(3),
        cast: bar(4),
        spell,
        landed,
        spell_seq,
    })
}

/// Turns successive captures into a `WowState`: liveness, and new events.
#[derive(Default)]
pub struct Tracker {
    last_counter: Option<(u8, Instant)>,
    last_event_seq: Option<u8>,
    last_spell_seq: Option<u8>,
    event: Option<(WowEvent, Instant)>,
    cast_flash: Option<Instant>,
    state: WowState,
}

impl Tracker {
    pub fn update(&mut self, raw: Option<Raw>, now: Instant) -> &WowState {
        let Some(raw) = raw else {
            self.state.active = false;
            self.last_counter = None;
            // What happened while we weren't looking is old news: start over
            // from the next sequence numbers seen.
            self.last_event_seq = None;
            self.last_spell_seq = None;
            return self.finish(now);
        };

        // A frozen counter means a loading screen or a hidden addon frame.
        match self.last_counter {
            Some((c, _)) if c == raw.counter => {}
            _ => self.last_counter = Some((raw.counter, now)),
        }
        let alive = self.last_counter.is_some_and(|(_, since)| now.duration_since(since) < STALE_AFTER);

        // The first sequence number seen is a baseline, not a new event.
        if let Some(prev) = self.last_event_seq
            && prev != raw.event_seq
                && let Some(ev) = WowEvent::from_id(raw.event_id) {
                    let big_one_showing = self
                        .event
                        .is_some_and(|(e, at)| !e.minor() && now.duration_since(at) < BIG_EVENT_SHOWS_FOR);
                    if ev == WowEvent::Cast {
                        self.cast_flash = Some(now);
                    } else if !(ev.minor() && big_one_showing) {
                        self.event = Some((ev, now));
                    }
                }
        self.last_event_seq = Some(raw.event_seq);
        if let (Some(prev), Some(seq)) = (self.last_spell_seq, raw.spell_seq)
            && prev != seq
        {
            self.cast_flash = Some(now);
        }
        self.last_spell_seq = raw.spell_seq;

        let f = |bit: u8| raw.flags & (1 << bit) != 0;
        self.state = WowState {
            active: alive,
            health: raw.health,
            power: raw.power,
            target_health: raw.target_health,
            in_combat: f(0),
            dead: f(1),
            casting: f(2),
            channeling: f(3),
            has_target: f(4),
            target_hostile: f(5),
            resting: f(6),
            mounted: f(7),
            class_id: raw.class_id,
            power_type: raw.power_type,
            cast: raw.cast,
            spell: raw.spell,
            landed: raw.landed,
            event: None,      // filled in by finish()
            cast_flash: None, // likewise
        };
        self.finish(now)
    }

    fn finish(&mut self, now: Instant) -> &WowState {
        self.state.event = match self.event {
            Some((ev, at)) if now.duration_since(at) < EVENT_LIFETIME => {
                Some((ev, now.duration_since(at).as_secs_f32()))
            }
            _ => {
                self.event = None;
                None
            }
        };
        self.state.cast_flash = match self.cast_flash {
            Some(at) if now.duration_since(at) < CAST_FLASH_LIFETIME => Some(now.duration_since(at).as_secs_f32()),
            _ => {
                self.cast_flash = None;
                None
            }
        };
        &self.state
    }
}

/// Reads the strip from the screen while WoW is the foreground window.
pub struct Bridge {
    tracker: Tracker,
    #[cfg(windows)]
    capture: Option<win::Capture>,
}

impl Default for Bridge {
    fn default() -> Self {
        Bridge::new()
    }
}

impl Bridge {
    pub fn new() -> Bridge {
        Bridge {
            tracker: Tracker::default(),
            #[cfg(windows)]
            capture: None,
        }
    }

    pub fn poll(&mut self) -> &WowState {
        let raw = self.read();
        self.tracker.update(raw, Instant::now())
    }

    /// Why the bridge is inactive, for `glowstarling wow-status`.
    pub fn diagnose(&mut self) -> &'static str {
        #[cfg(windows)]
        {
            match win::foreground_wow_corner(CAPTURE_W, CAPTURE_H) {
                Err(win::NotReady::NotRunning) => "WoW is not running",
                Err(win::NotReady::NotInFront) => "WoW is not the window in front",
                Ok(_) if self.read().is_none() => {
                    "WoW is in front but the Glowstarling addon strip is not visible (type /reload in WoW?)"
                }
                Ok(_) => "reading the addon",
            }
        }
        #[cfg(not(windows))]
        {
            "the WoW bridge only works on Windows"
        }
    }

    /// Saves the capture area at WoW's bottom-right corner as a .bmp (as captured,
    /// so the strip shows mirrored), for troubleshooting.
    /// Returns the screen position captured, or `None` if WoW isn't in front.
    #[cfg(windows)]
    pub fn dump_corner(&mut self, path: &std::path::Path) -> std::io::Result<Option<(i32, i32)>> {
        const W: usize = CAPTURE_W;
        const H: usize = CAPTURE_H;
        let Ok((x, y)) = win::foreground_wow_corner(W, H) else { return Ok(None) };
        let Some(mut cap) = win::Capture::new(W, H) else { return Ok(None) };
        let Some(px) = cap.grab(x, y) else { return Ok(None) };
        std::fs::write(path, bmp(px, W, H))?;
        Ok(Some((x, y)))
    }

    #[cfg(not(windows))]
    pub fn dump_corner(&mut self, _path: &std::path::Path) -> std::io::Result<Option<(i32, i32)>> {
        Ok(None)
    }

    #[cfg(windows)]
    fn read(&mut self) -> Option<Raw> {
        let (x, y) = win::foreground_wow_corner(CAPTURE_W, CAPTURE_H).ok()?;
        if self.capture.is_none() {
            self.capture = win::Capture::new(CAPTURE_W, CAPTURE_H);
        }
        let pixels = self.capture.as_mut()?.grab(x, y)?;
        decode(&turned(pixels), CAPTURE_W, CAPTURE_H)
    }

    #[cfg(not(windows))]
    fn read(&mut self) -> Option<Raw> {
        None
    }
}

/// World of Warcraft as a game integration.
pub static INFO: GameInfo = GameInfo {
    id: "wow",
    name: "World of Warcraft",
    short_name: "WoW",
    lua_name: "wow",
    effect: "wow",
    variants: Some(Variants { key: "class", label: "Class", plural: "classes", list: &CLASS_NAMES }),
    needs: "Needs the Glowstarling addon in WoW",
};

/// Reads WoW through its addon's strip, and tells effects what it sees.
pub struct WowGame {
    /// `None` in tests: the state is set by hand.
    bridge: Option<Bridge>,
    state: WowState,
    /// What was last logged: (in combat, dead), and the kind of spell being cast.
    logged_flags: Option<(bool, bool)>,
    logged_cast: Option<u8>,
}

impl WowGame {
    pub fn new() -> WowGame {
        WowGame { bridge: Some(Bridge::new()), state: WowState::default(), logged_flags: None, logged_cast: None }
    }

    /// A game that always shows `state`, for tests.
    pub fn showing(state: WowState) -> WowGame {
        WowGame { bridge: None, state, logged_flags: None, logged_cast: None }
    }
}

impl Default for WowGame {
    fn default() -> Self {
        WowGame::new()
    }
}

impl Game for WowGame {
    fn info(&self) -> &'static GameInfo {
        &INFO
    }

    fn poll(&mut self) -> bool {
        let Some(bridge) = &mut self.bridge else { return false };
        let next = bridge.poll();
        if *next == self.state {
            return false;
        }
        self.state = next.clone();
        true
    }

    fn active(&self) -> bool {
        self.state.active
    }

    fn summary(&self) -> String {
        self.state.summary()
    }

    fn variant(&self) -> Option<&'static str> {
        self.state.active.then(|| self.state.class_name())
    }

    fn why_inactive(&mut self) -> String {
        match self.bridge.as_mut().map(Bridge::diagnose) {
            Some("reading the addon") => "the addon's strip stopped changing".into(),
            Some(why) => why.into(),
            None => "not reading the game".into(),
        }
    }

    fn write_lua(&self, w: &mlua::Table) -> mlua::Result<()> {
        let s = &self.state;
        w.set("active", s.active)?;
        w.set("health", s.health)?;
        w.set("power", s.power)?;
        w.set("target_health", s.target_health)?;
        w.set("in_combat", s.in_combat)?;
        w.set("dead", s.dead)?;
        w.set("casting", s.casting)?;
        w.set("channeling", s.channeling)?;
        w.set("has_target", s.has_target)?;
        w.set("target_hostile", s.target_hostile)?;
        w.set("resting", s.resting)?;
        w.set("mounted", s.mounted)?;
        w.set("class", s.class_name())?;
        let [r, g, b] = s.class_color();
        w.set("class_r", r)?;
        w.set("class_g", g)?;
        w.set("class_b", b)?;
        w.set("cast", s.cast)?;
        // Cast color: the class color; `spell` below tells the kind of spell.
        w.set("cast_r", r)?;
        w.set("cast_g", g)?;
        w.set("cast_b", b)?;
        w.set("cast_age", s.cast_flash)?;
        w.set("spell", spell_style_name(s.spell))?;
        w.set("landed", spell_style_name(s.landed))?;
        let [r, g, b] = s.power_color();
        w.set("power_r", r)?;
        w.set("power_g", g)?;
        w.set("power_b", b)?;
        match s.event {
            Some((ev, age)) => {
                w.set("event", ev.name())?;
                w.set("event_age", age)?;
            }
            None => {
                w.set("event", mlua::Value::Nil)?;
                w.set("event_age", mlua::Value::Nil)?;
            }
        }
        Ok(())
    }

    fn log_changes(&mut self) {
        let s = &self.state;
        // State changes, so the log shows what the game reports.
        let now = s.active.then_some((s.in_combat, s.dead));
        if now != self.logged_flags {
            if let Some((combat, dead)) = now {
                let was = self.logged_flags.unwrap_or((false, false));
                if combat != was.0 {
                    log!("WoW: {}", if combat { "in combat." } else { "out of combat." });
                }
                if dead != was.1 {
                    log!("WoW: {}", if dead { "dead." } else { "alive." });
                }
            }
            self.logged_flags = now;
        }
        // Each new cast, with the kind of spell the addon told.
        let casting = (s.active && (s.casting || s.channeling)).then_some(s.spell);
        if casting != self.logged_cast {
            if let Some(style) = casting {
                match spell_style_name(style) {
                    Some(name) => log!("WoW: casting a {name} spell."),
                    None => log!("WoW: casting a spell without its own look (class color)."),
                }
            }
            self.logged_cast = casting;
        }
    }
}

/// BGRA pixels turned 180 degrees: the corner strip drawn mirrored reads upright.
#[cfg_attr(not(windows), allow(dead_code))]
fn turned(bgra: &[u8]) -> Vec<u8> {
    bgra.as_chunks::<4>().0.iter().rev().flatten().copied().collect()
}

/// Encodes top-down BGRA pixels as a 32-bit .bmp file.
#[cfg_attr(not(windows), allow(dead_code))]
fn bmp(bgra: &[u8], w: usize, h: usize) -> Vec<u8> {
    let data = w * h * 4;
    let mut out = Vec::with_capacity(54 + data);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + data) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes()); // top-down
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]); // BI_RGB, sizes, resolution, palette
    out.extend_from_slice(&bgra[..data]);
    out
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
        SelectObject,
    };
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetClientRect, GetForegroundWindow, IsIconic};

    pub enum NotReady {
        NotRunning,
        NotInFront,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// WoW's main window, found by its window class: current clients use
    /// "waApplication Window", older ones "GxWindowClass". The title alone would
    /// also match, say, a browser tab named "World of Warcraft".
    fn find_wow() -> HWND {
        let title = wide("World of Warcraft");
        for class in ["waApplication Window", "GxWindowClass"] {
            let hwnd = unsafe { FindWindowW(wide(class).as_ptr(), title.as_ptr()) };
            if !hwnd.is_null() {
                return hwnd;
            }
        }
        std::ptr::null_mut()
    }

    /// Screen position of the `w` x `h` area in the bottom-right corner of WoW's
    /// drawing area, if WoW is the foreground window.
    pub fn foreground_wow_corner(w: usize, h: usize) -> Result<(i32, i32), NotReady> {
        let hwnd = find_wow();
        if hwnd.is_null() {
            return Err(NotReady::NotRunning);
        }
        unsafe {
            if GetForegroundWindow() != hwnd || IsIconic(hwnd) != 0 {
                return Err(NotReady::NotInFront);
            }
            let mut rect: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut rect) == 0 {
                return Err(NotReady::NotInFront);
            }
            let mut p = POINT { x: rect.right - w as i32, y: rect.bottom - h as i32 };
            if ClientToScreen(hwnd, &mut p) == 0 {
                return Err(NotReady::NotInFront);
            }
            Ok((p.x, p.y))
        }
    }

    /// A small reusable screen grabber (one GDI bitmap, allocated once).
    pub struct Capture {
        screen: HDC,
        mem: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
        bits: *mut u8,
        w: usize,
        h: usize,
    }

    impl Capture {
        pub fn new(w: usize, h: usize) -> Option<Capture> {
            unsafe {
                let screen = GetDC(null_mut());
                if screen.is_null() {
                    return None;
                }
                let mem = CreateCompatibleDC(screen);
                if mem.is_null() {
                    ReleaseDC(null_mut(), screen);
                    return None;
                }
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits: *mut c_void = null_mut();
                let bitmap = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(mem);
                    ReleaseDC(null_mut(), screen);
                    return None;
                }
                let previous = SelectObject(mem, bitmap);
                Some(Capture { screen, mem, bitmap, previous, bits: bits.cast(), w, h })
            }
        }

        /// Copies the screen area at (x, y); returns BGRA pixels, top row first.
        pub fn grab(&mut self, x: i32, y: i32) -> Option<&[u8]> {
            unsafe {
                if BitBlt(self.mem, 0, 0, self.w as i32, self.h as i32, self.screen, x, y, SRCCOPY) == 0 {
                    return None;
                }
                GdiFlush();
                Some(std::slice::from_raw_parts(self.bits, self.w * self.h * 4))
            }
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.mem, self.previous);
                DeleteObject(self.bitmap);
                DeleteDC(self.mem);
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Renders the strip as a screen capture would show it: `scale` screen pixels
    /// per strip unit, with white dimmed to `white` (like a gamma change).
    pub(crate) fn strip_at(scale: f32, flags: u8, counter: u8, ev: (u8, u8), health: usize, white: u8) -> Vec<u8> {
        strip_full(scale, flags, counter, ev, health, white, None, (0, 0))
    }

    /// A strip whose spell sequence (row 5) is `spell_seq`.
    pub(crate) fn strip_spell_seq(counter: u8, ev: (u8, u8), spell_seq: u8) -> Vec<u8> {
        strip_more(1.0, 0, counter, ev, 50, 255, None, [0b1001, 0, 0, spell_seq])
    }

    /// Like `strip_at`, with the cast bar filled `cast` units out of 100.
    #[allow(clippy::too_many_arguments)] // a test helper mirroring the strip fields
    pub(crate) fn strip_full(
        scale: f32,
        flags: u8,
        counter: u8,
        ev: (u8, u8),
        health: usize,
        white: u8,
        cast: Option<usize>,
        spells: (u8, u8),
    ) -> Vec<u8> {
        strip_more(scale, flags, counter, ev, health, white, cast, [0b1001, spells.0, spells.1, 0])
    }

    #[allow(clippy::too_many_arguments)]
    fn strip_more(
        scale: f32,
        flags: u8,
        counter: u8,
        ev: (u8, u8),
        health: usize,
        white: u8,
        cast: Option<usize>,
        fields5: [u8; 4],
    ) -> Vec<u8> {
        let mut more = Vec::new();
        for v in fields5 {
            for i in (0..4).rev() {
                more.push(v >> i & 1 == 1);
            }
        }
        let mut bits = Vec::new();
        for (v, len) in [(SYNC, 8), (flags, 8), (8, 8), (0, 8), (counter, 8), (ev.0, 4), (ev.1, 4), (2, 2)] {
            for i in (0..len).rev() {
                bits.push(v >> i & 1 == 1);
            }
        }
        let mut buf = vec![12u8; CAPTURE_W * CAPTURE_H * 4]; // near-black background
        for py in 0..CAPTURE_H {
            for px in 0..CAPTURE_W {
                let (ux, uy) = ((px as f32 / scale) as usize, (py as f32 / scale) as usize);
                let on = if uy < ROW {
                    ux < BITS * BIT_W && bits[ux / BIT_W]
                } else if uy < 2 * ROW {
                    ux < health
                } else if (4 * ROW..5 * ROW).contains(&uy) {
                    ux < cast.unwrap_or(0)
                } else if (5 * ROW..6 * ROW).contains(&uy) {
                    ux / BIT_W < more.len() && more[ux / BIT_W]
                } else {
                    false
                };
                if on {
                    let i = (py * CAPTURE_W + px) * 4;
                    buf[i..i + 3].copy_from_slice(&[white, white, white]);
                }
            }
        }
        buf
    }

    fn strip(flags: u8, counter: u8, ev: (u8, u8), health: usize) -> Vec<u8> {
        strip_at(1.0, flags, counter, ev, health, 255)
    }

    pub(crate) fn dec(buf: &[u8]) -> Option<Raw> {
        decode(buf, CAPTURE_W, CAPTURE_H)
    }

    #[test]
    fn survives_gamma_shift() {
        let raw = dec(&strip_at(1.0, 0b1010_0101, 200, (3, 15), 30, 190)).unwrap();
        assert_eq!((raw.flags, raw.counter, raw.event_id, raw.event_seq), (0b1010_0101, 200, 3, 15));
        assert!((raw.health - 0.30).abs() < 1e-6);
    }

    #[test]
    fn decodes_flags_class_and_health() {
        let raw = dec(&strip(0b0000_0001, 7, (0, 0), 42)).unwrap();
        assert_eq!(raw.flags, 1);
        assert_eq!(raw.class_id, 8);
        assert!((raw.health - 0.42).abs() < 1e-6);
        assert_eq!(raw.power, 0.0);
    }

    #[test]
    fn reads_strip_drawn_at_any_scale() {
        // 2160 / 768: an unscaled strip on a 4K screen, as seen on a real setup.
        for scale in [1.0, 1.5, 2.0, 2160.0 / 768.0, 4.0] {
            let raw = dec(&strip_at(scale, 0b0110_1001, 77, (2, 9), 64, 255))
                .unwrap_or_else(|| panic!("no strip found at scale {scale}"));
            assert_eq!((raw.flags, raw.class_id, raw.counter, raw.event_id, raw.event_seq), (0b0110_1001, 8, 77, 2, 9));
            assert!((raw.health - 0.64).abs() <= 0.011, "scale {scale}: health {}", raw.health);
        }
    }

    #[test]
    fn missing_markers_mean_no_addon() {
        assert!(dec(&vec![0u8; CAPTURE_W * CAPTURE_H * 4]).is_none());
        assert!(dec(&vec![255u8; CAPTURE_W * CAPTURE_H * 4]).is_none(), "an all-white corner is not a strip");
    }

    #[test]
    fn events_fire_on_sequence_change_only() {
        let mut t = Tracker::default();
        let start = Instant::now();
        let s = t.update(dec(&strip(0, 1, (1, 5), 50)), start);
        assert!(s.active);
        assert_eq!(s.event, None, "the first sequence seen is only a baseline");
        let s = t.update(dec(&strip(0, 2, (1, 6), 50)), start + Duration::from_millis(100));
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::LevelUp));
        let s = t.update(dec(&strip(0, 3, (1, 6), 50)), start + Duration::from_secs(6));
        assert_eq!(s.event, None, "events expire");
    }

    #[test]
    fn reads_cast_progress() {
        for scale in [1.0, 2160.0 / 768.0] {
            let raw = dec(&strip_full(scale, 0b100, 5, (0, 0), 80, 255, Some(40), (0, 0))).unwrap();
            assert!((raw.cast - 0.40).abs() <= 0.011, "scale {scale}: cast {}", raw.cast);
        }
    }

    #[test]
    fn reads_spell_styles() {
        for scale in [1.0, 2160.0 / 768.0] {
            let raw = dec(&strip_full(scale, 0b100, 5, (0, 0), 80, 64, Some(30), (1, 3))).unwrap();
            assert_eq!((raw.spell, raw.landed), (1, 3), "scale {scale}");
        }
        assert_eq!((spell_style_name(1), spell_style_name(3), spell_style_name(0)), (Some("fire"), Some("drain"), None));
    }

    #[test]
    fn reads_the_dim_strip_even_darkened() {
        for white in [64, 40] {
            let raw = dec(&strip_at(2.0, 0b1010_0101, 200, (3, 15), 30, white)).unwrap();
            assert_eq!((raw.flags, raw.counter, raw.event_id, raw.event_seq), (0b1010_0101, 200, 3, 15));
            assert!((raw.health - 0.30).abs() <= 0.011);
        }
    }

    #[test]
    fn reads_the_mirrored_corner_strip() {
        let upright = strip_full(1.5, 0b11, 42, (2, 3), 55, 64, Some(20), (0, 0));
        let as_captured = turned(&upright); // what the addon draws in the corner
        let raw = dec(&turned(&as_captured)).unwrap();
        assert_eq!((raw.flags, raw.counter), (0b11, 42));
        assert!((raw.cast - 0.20).abs() <= 0.011);
    }

    #[test]
    fn casts_flash_without_cutting_other_events_short() {
        let mut t = Tracker::default();
        let start = Instant::now();
        t.update(dec(&strip(0, 1, (0, 0), 50)), start);
        let s = t.update(dec(&strip(0, 2, (1, 1), 50)), start + Duration::from_millis(100));
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::LevelUp));
        let s = t.update(dec(&strip(0, 3, (4, 2), 50)), start + Duration::from_millis(200));
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::LevelUp), "the level-up keeps playing");
        assert!(s.cast_flash.is_some_and(|age| age < 0.01));
        let s = t.update(dec(&strip(0, 4, (4, 2), 50)), start + Duration::from_millis(1300));
        assert_eq!(s.cast_flash, None, "the flash is over after a second");
    }

    #[test]
    fn spells_flash_on_their_own_sequence() {
        let mut t = Tracker::default();
        let start = Instant::now();
        assert_eq!(t.update(dec(&strip_spell_seq(1, (0, 0), 3)), start).cast_flash, None, "a baseline");
        // A spell and a level-up in the same frame: both show.
        let s = t.update(dec(&strip_spell_seq(2, (1, 1), 4)), start + Duration::from_millis(50));
        assert!(s.cast_flash.is_some());
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::LevelUp));
    }

    #[test]
    fn events_while_away_are_not_replayed() {
        let mut t = Tracker::default();
        let start = Instant::now();
        t.update(dec(&strip_spell_seq(1, (3, 1), 1)), start);
        t.update(None, start + Duration::from_secs(1)); // WoW in the background
        // Back in WoW: a boss warning and a spell happened meanwhile.
        let s = t.update(dec(&strip_spell_seq(2, (3, 2), 2)), start + Duration::from_secs(10));
        assert_eq!((s.event, s.cast_flash), (None, None));
    }

    #[test]
    fn procs_dont_cut_a_level_up_short() {
        let mut t = Tracker::default();
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        t.update(dec(&strip(0, 1, (0, 0), 50)), at(0.0));
        t.update(dec(&strip(0, 2, (1, 1), 50)), at(0.1)); // level up
        let s = t.update(dec(&strip(0, 3, (5, 2), 50)), at(0.5)).clone(); // proc
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::LevelUp));
        let s = t.update(dec(&strip(0, 4, (5, 3), 50)), at(3.5)).clone(); // later proc
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::Proc));
        let s = t.update(dec(&strip(0, 5, (7, 4), 50)), at(3.6)).clone(); // ready check
        assert_eq!(s.event.map(|e| e.0), Some(WowEvent::ReadyCheck));
    }

    #[test]
    fn frozen_counter_goes_inactive() {
        let mut t = Tracker::default();
        let start = Instant::now();
        assert!(t.update(dec(&strip(0, 9, (0, 0), 50)), start).active);
        let later = start + Duration::from_secs(3);
        assert!(!t.update(dec(&strip(0, 9, (0, 0), 50)), later).active);
    }
}

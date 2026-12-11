//! Game integrations: lighting that follows what happens in a game.
//!
//! Every game is the same to the rest of Glowstarling. A game:
//! - reads its state somehow (WoW: a strip its addon draws on screen),
//! - hands that state to effects as a Lua table named after it (`wow.health`),
//! - has an effect of its own that takes over every device while you play
//!   (unless you turn that off), and
//! - may keep its look per variant, such as a WoW class.
//!
//! Its settings live in the config under `[games.<id>]` (see [`GameConfig`]), and
//! the settings page, the tray and the engine pick it up from [`ALL`].
//!
//! # Adding a game
//!
//! 1. Write a module here with a [`GameInfo`] and a type implementing [`Game`]
//!    (see `wow.rs`).
//! 2. Add an effect for it in `effects/` (named like `GameInfo::effect`) and list
//!    it in `effects::BUILTIN`.
//! 3. Add it to [`ALL`] and [`Games::all`].

pub mod wow;

use std::collections::BTreeMap;

/// What a game integration is: everything the engine, the config and the settings
/// page need to know without knowing the game.
#[derive(Debug)]
pub struct GameInfo {
    /// Config key (`[games.<id>]`) and id in the settings page. Lowercase.
    pub id: &'static str,
    pub name: &'static str,
    /// Shorter name, for the tray tooltip and the log.
    pub short_name: &'static str,
    /// The Lua table effects read the game from (`wow.health`).
    pub lua_name: &'static str,
    /// The effect that takes over while you play.
    pub effect: &'static str,
    /// What the game's look can be set per, if anything (WoW: class).
    pub variants: Option<Variants>,
    /// What the game needs for the lighting to work, shown in the settings page.
    pub needs: &'static str,
}

#[derive(Debug)]
pub struct Variants {
    /// Config key under the game: `[games.wow.class.warlock]`.
    pub key: &'static str,
    /// For people: "Class", and "classes".
    pub label: &'static str,
    pub plural: &'static str,
    /// Every variant, as `Game::variant` names them.
    pub list: &'static [&'static str],
}

/// A game integration at work, owned by the engine.
pub trait Game {
    fn info(&self) -> &'static GameInfo;
    /// Reads the game. Returns whether what effects see changed.
    fn poll(&mut self) -> bool;
    /// The game is in front and being read.
    fn active(&self) -> bool;
    /// What is going on, for the tray tooltip and settings page: "warlock, in combat".
    fn summary(&self) -> String;
    /// The variant being played (a WoW class), while active.
    fn variant(&self) -> Option<&'static str> {
        None
    }
    /// Why the game isn't read, for the log: "WoW is not the window in front".
    fn why_inactive(&mut self) -> String;
    /// Puts the state into the game's Lua table for an effect.
    fn write_lua(&self, table: &mlua::Table) -> mlua::Result<()>;
    /// Logs what changed that is worth knowing (combat, death...). Called after
    /// `poll` returned true.
    fn log_changes(&mut self) {}
}

/// Every game Glowstarling knows.
pub const ALL: &[&GameInfo] = &[&wow::INFO];

pub fn info(id: &str) -> Option<&'static GameInfo> {
    ALL.iter().copied().find(|g| g.id == id)
}

/// The games, as the engine runs them.
pub struct Games(Vec<Box<dyn Game>>);

impl Games {
    /// Every game in [`ALL`], reading the real thing.
    pub fn all() -> Games {
        Games(vec![Box::new(wow::WowGame::new())])
    }

    /// Particular games, for tests.
    pub fn of(games: Vec<Box<dyn Game>>) -> Games {
        Games(games)
    }

    pub fn none() -> Games {
        Games(Vec::new())
    }

    pub fn get(&self, id: &str) -> Option<&dyn Game> {
        self.0.iter().find(|g| g.info().id == id).map(|g| g.as_ref())
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut (dyn Game + 'static)> {
        self.0.iter_mut().find(|g| g.info().id == id).map(|g| g.as_mut())
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn Game> {
        self.0.iter().map(|g| g.as_ref())
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn Game>> {
        self.0.iter_mut()
    }

    pub fn active(&self, id: &str) -> bool {
        self.get(id).is_some_and(|g| g.active())
    }
}

/// A game's settings: `[games.<id>]` in the config.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub struct GameConfig {
    /// Read the game while it is in front.
    pub enabled: bool,
    /// Switch every device to the game's effect while you play.
    pub takeover: bool,
    /// Settings for the game's effect.
    pub params: toml::Table,
    /// Settings per variant, on top of `params`, under the game's variant key:
    /// `[games.wow.class.warlock]`.
    #[serde(flatten)]
    pub variants: BTreeMap<String, BTreeMap<String, toml::Table>>,
}

impl Default for GameConfig {
    fn default() -> Self {
        GameConfig { enabled: true, takeover: true, params: toml::Table::new(), variants: BTreeMap::new() }
    }
}

impl GameConfig {
    /// The variant settings of `game`, by variant: `{"warlock": {...}}`.
    pub fn own(&self, game: &GameInfo) -> Option<&BTreeMap<String, toml::Table>> {
        game.variants.as_ref().and_then(|v| self.variants.get(v.key))
    }

    /// Whether `variant` has settings of its own.
    pub fn has_own(&self, game: &GameInfo, variant: &str) -> bool {
        self.own(game).is_some_and(|o| o.contains_key(variant))
    }

    /// The game effect's settings for `variant` (`""`: for every variant).
    pub fn params_for(&self, game: &GameInfo, variant: &str) -> toml::Table {
        let mut p = self.params.clone();
        if let Some(own) = self.own(game).and_then(|o| o.get(variant)) {
            p.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_game_is_listed_once_with_its_effect() {
        let games = Games::all();
        assert_eq!(games.iter().count(), ALL.len());
        for (i, g) in ALL.iter().enumerate() {
            assert!(info(g.id).is_some_and(|f| std::ptr::eq(f, *g)));
            assert!(ALL[..i].iter().all(|o| o.id != g.id && o.lua_name != g.lua_name), "{} listed twice", g.id);
            assert!(games.get(g.id).is_some(), "{} not in Games::all", g.id);
            assert!(crate::effects::find(std::path::Path::new("none"), g.effect).is_ok(), "{} has no effect", g.id);
            assert!(g.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
        }
    }

    #[test]
    fn variant_settings_go_on_top() {
        let cfg: GameConfig = toml::from_str("[params]\na = 1\nb = 2\n[class.mage]\nb = 3").unwrap();
        assert_eq!(cfg.params_for(&wow::INFO, "mage")["b"].as_integer(), Some(3));
        assert_eq!(cfg.params_for(&wow::INFO, "mage")["a"].as_integer(), Some(1));
        assert_eq!(cfg.params_for(&wow::INFO, "warlock")["b"].as_integer(), Some(2));
        assert!(cfg.has_own(&wow::INFO, "mage") && !cfg.has_own(&wow::INFO, "warlock"));
    }
}

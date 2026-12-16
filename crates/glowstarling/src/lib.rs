//! Glowstarling: a lightweight lighting engine for OpenRGB devices.
//! Used by the `glowstarling` command line, the `glowstarling-tray` app and the
//! setup program.

#[macro_use]
pub mod log;
pub mod config;
pub mod config_edit;
pub mod effects;
pub mod engine;
pub mod game_stats;
pub mod games;
pub mod generator;
pub mod inputs;
pub mod install;
pub mod keyboard_screen;
pub mod layout;
pub mod settings;
pub mod system;
pub mod update;
pub use games::wow;

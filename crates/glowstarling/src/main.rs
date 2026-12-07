use anyhow::{Context, Result, bail};
use glowstarling::{config, effects, engine, system, wow};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "glowstarling", version, about = "Lightweight RGB lighting engine for OpenRGB devices")]
struct Cli {
    /// Config file (default: %APPDATA%\Glowstarling\config.toml)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Folder with your own .lua effects (default: %APPDATA%\Glowstarling\effects)
    #[arg(long, global = true)]
    effects_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the lighting engine in this window (the tray app does this for you)
    Run {
        /// Also serve the settings page and print its address
        #[arg(long)]
        settings: bool,
    },
    /// List the devices OpenRGB can control
    Devices,
    /// List available effects and their parameters
    Effects,
    /// Show what Glowstarling reads from World of Warcraft, live
    WowStatus,
    /// Start the Glowstarling tray app when you sign in to Windows (on/off)
    Autostart {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Copy the Glowstarling addon into WoW Forever's AddOns folder
    InstallAddon {
        /// World of Warcraft folder (default: C:\Program Files (x86)\World of Warcraft)
        #[arg(long)]
        wow_dir: Option<PathBuf>,
    },
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    system::make_dpi_aware();
    let cli = Cli::parse();
    let config_path = cli.config.unwrap_or_else(config::default_config_path);
    let effects_dir = cli.effects_dir.unwrap_or_else(config::user_effects_dir);

    match cli.command.unwrap_or(Command::Run { settings: false }) {
        Command::Run { settings } => {
            let Some(_lock) = system::InstanceLock::acquire() else {
                bail!("Glowstarling is already running (check the tray icon). Quit it first.");
            };
            let moved = config::move_old_app_dir();
            glowstarling::log::to_file(&config::app_dir().join("glowstarling.log"))?;
            if let Some(m) = moved {
                glowstarling::log!("{m}");
            }
            let control = std::sync::Arc::new(engine::Control::default());
            if settings {
                let server =
                    glowstarling::settings::Server::start(control.clone(), config_path.clone(), effects_dir.clone())?;
                println!("Settings page: {}", server.url());
            }
            engine::run(config_path, effects_dir, &control)
        }
        Command::Autostart { state } => autostart(state == "on"),
        Command::Devices => list_devices(&config_path),
        Command::Effects => list_effects(&effects_dir),
        Command::WowStatus => wow_status(),
        Command::InstallAddon { wow_dir } => install_addon(
            &wow_dir.unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\World of Warcraft")),
        ),
    }
}

fn list_devices(config_path: &Path) -> Result<()> {
    let cfg = if config_path.exists() { config::Config::load(config_path)? } else { config::Config::default() };
    let mut client = openrgb_sdk::Client::connect(cfg.openrgb.as_str(), "Glowstarling")
        .with_context(|| format!("could not reach OpenRGB at {}. Start OpenRGB and turn on its SDK server", cfg.openrgb))?;
    let controllers = client.controllers()?;
    if controllers.is_empty() {
        println!("OpenRGB is running but found no devices. Check OpenRGB's own window for detection problems.");
    }
    for c in controllers {
        println!("{}  [{}]  {} LEDs  at {}", c.name, c.type_name(), c.colors.len(), c.location);
        for z in &c.zones {
            let shape = match &z.matrix {
                Some(m) => format!("matrix {}x{}", m.width, m.height),
                None => "linear".into(),
            };
            let note = if z.leds_count == 0 && z.leds_max > 0 { "  (size not set: add it under [device.zones] in the config)" } else { "" };
            println!("    zone {:?}: {} LEDs, {shape}{note}", z.name, z.leds_count);
        }
    }
    Ok(())
}

fn list_effects(effects_dir: &Path) -> Result<()> {
    for src in effects::available(effects_dir) {
        let fx = effects::Effect::load(&src, &toml::Table::new());
        let origin = if src.builtin { "built-in" } else { "yours" };
        match fx {
            Ok(fx) => {
                let kind = if fx.is_static { ", static" } else { "" };
                println!("{:<16} {} ({origin}{kind})", src.id, fx.name);
            }
            Err(e) => println!("{:<16} (broken: {e:#})", src.id),
        }
    }
    println!("\nAdd your own: put .lua files in {}", effects_dir.display());
    Ok(())
}

fn wow_status() -> Result<()> {
    let mut bridge = wow::Bridge::new();
    println!("Reading World of Warcraft twice a second. Press Ctrl+C to stop.");
    let mut dumped = false;
    loop {
        let s = bridge.poll().clone();
        if s.active {
            let mut flags = Vec::new();
            for (on, name) in [
                (s.in_combat, "combat"),
                (s.dead, "dead"),
                (s.casting, "casting"),
                (s.channeling, "channeling"),
                (s.has_target, "target"),
                (s.target_hostile, "hostile"),
                (s.resting, "resting"),
                (s.mounted, "mounted"),
            ] {
                if on {
                    flags.push(name);
                }
            }
            let event = s.event.map(|(e, age)| format!("  event: {} {age:.1}s ago", e.name())).unwrap_or_default();
            println!(
                "{:<12} health {:>3.0}%  power {:>3.0}%  target {:>3.0}%  [{}]{event}",
                s.class_name(),
                s.health * 100.0,
                s.power * 100.0,
                s.target_health * 100.0,
                flags.join(", ")
            );
        } else {
            let why = bridge.diagnose();
            println!("inactive: {why}");
            if why.contains("not visible") && !dumped {
                let path = config::app_dir().join("wow-corner.bmp");
                if let Ok(Some((x, y))) = bridge.dump_corner(&path) {
                    println!("  saved what Glowstarling sees at screen position {x},{y} to {}", path.display());
                    dumped = true;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

const ADDON_FILES: &[(&str, &str)] = &[
    ("Glowstarling.toc", include_str!("../../../wow-addon/Glowstarling/Glowstarling.toc")),
    ("Spells.lua", include_str!("../../../wow-addon/Glowstarling/Spells.lua")),
    ("Glowstarling.lua", include_str!("../../../wow-addon/Glowstarling/Glowstarling.lua")),
];

/// The addon is made for WoW Forever, which lives in `_forever_`.
fn install_addon(wow_dir: &Path) -> Result<()> {
    let addons = wow_dir.join("_forever_").join("Interface").join("AddOns");
    if !addons.parent().is_some_and(Path::is_dir) {
        bail!("no WoW Forever in {}; pass your WoW folder with --wow-dir", wow_dir.display());
    }
    let target = addons.join("Glowstarling");
    // The addon used to be called RGBForge; two strips in the corner would clash.
    let old = addons.join("RGBForge");
    if old.is_dir() {
        std::fs::remove_dir_all(&old).with_context(|| format!("removing the old addon {}", old.display()))?;
        println!("Removed the old RGBForge addon.");
    }
    std::fs::create_dir_all(&target).with_context(|| format!("creating {}", target.display()))?;
    for (file, text) in ADDON_FILES {
        std::fs::write(target.join(file), text).with_context(|| format!("writing into {}", target.display()))?;
    }
    println!("Installed: {}", target.display());
    println!("Restart WoW or type /reload, and make sure Glowstarling is enabled in the AddOns list.");
    Ok(())
}

fn autostart(on: bool) -> Result<()> {
    if !on {
        system::set_autostart(None)?;
        println!("Glowstarling will no longer start with Windows.");
        return Ok(());
    }
    let tray = std::env::current_exe()?.with_file_name("glowstarling-tray.exe");
    if !tray.exists() {
        bail!("{} is missing; build or install the tray app next to glowstarling.exe", tray.display());
    }
    system::set_autostart(Some(&tray))?;
    println!("Glowstarling will start in the tray when you sign in: {}", tray.display());
    Ok(())
}
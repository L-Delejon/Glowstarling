//! Glowstarling's installer: one program that holds the others and installs them
//! for the current user (no administrator rights needed). Run it again to update.
//!
//! `--quiet`: install without asking; the WoW addon goes in if WoW Forever is found.
//! `--update`: what the tray app runs to update itself: install without asking,
//! update the WoW addon only where it is already, say so if it fails, and start
//! the new tray app, which tells you it was updated.
//!
//! Build it with scripts/build-installer.ps1, which sets GLOWSTARLING_BIN_DIR to
//! the folder with the release builds it holds.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The Glowstarling installer is for Windows.");
}

#[cfg(windows)]
fn main() {
    setup::main();
}

#[cfg(windows)]
mod setup {
    use glowstarling::config::{self, Config};
    use glowstarling::install::{self, Installed};
    use glowstarling::system::{self, wide};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW,
    };

    const CLI: &[u8] = include_bytes!(concat!(env!("GLOWSTARLING_BIN_DIR"), "/glowstarling.exe"));
    const TRAY: &[u8] = include_bytes!(concat!(env!("GLOWSTARLING_BIN_DIR"), "/glowstarling-tray.exe"));
    const TITLE: &str = "Glowstarling setup";
    const OPENRGB_SITE: &str = "https://openrgb.org";

    fn ask(text: &str, flags: u32) -> i32 {
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(TITLE).as_ptr(), flags) }
    }

    pub fn main() {
        system::make_dpi_aware();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let update = args.iter().any(|a| a == "--update");
        let quiet = update || args.iter().any(|a| a == "--quiet" || a.eq_ignore_ascii_case("/S"));
        let dir = install::install_dir();
        let updating = dir.join(install::TRAY_EXE).exists();

        if !quiet {
            let question = if updating {
                format!("Update Glowstarling to version {}?\n\nYour settings and effects stay as they are.", install::VERSION)
            } else {
                format!(
                    "Install Glowstarling {}?\n\nGlowstarling lights your PC's RGB devices (keyboard, fans, RAM, strips) \
                     through OpenRGB, with effects and World of Warcraft integration.\n\nIt installs for you only, in \
                     {}, and starts with Windows. No administrator rights needed.",
                    install::VERSION,
                    dir.display()
                )
            };
            if ask(&question, MB_YESNO | MB_ICONQUESTION) != IDYES {
                return;
            }
        }

        // The WoW addon, if WoW Forever is installed.
        let wow_dir = install::find_wow_dir().filter(|w| {
            if update {
                return install::addon_installed(w);
            }
            quiet
                || ask(
                    &format!(
                        "World of Warcraft Forever is installed in {}.\n\nAlso install the Glowstarling addon, so your \
                         lights follow your character (health, combat, spells)?",
                        w.display()
                    ),
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
        });

        let installed = match install::install(CLI, TRAY, wow_dir.as_deref()) {
            Ok(i) => i,
            Err(e) => {
                if update {
                    ask(&format!("Glowstarling could not be updated:\n\n{e:#}"), MB_OK | MB_ICONERROR);
                    // Whatever is installed, running again beats no lights at all.
                    system::open(&dir.join(install::TRAY_EXE));
                } else if !quiet {
                    ask(&format!("Glowstarling could not be installed:\n\n{e:#}"), MB_OK | MB_ICONERROR);
                }
                std::process::exit(1);
            }
        };
        let tray = installed.dir.join(install::TRAY_EXE);
        if update {
            system::open_with(&tray, "--updated");
        } else {
            system::open(&tray);
        }
        if !quiet {
            finished(&installed);
        }
    }

    fn finished(installed: &Installed) {
        let mut text = String::from("Glowstarling is installed and running.\n\nLook for its color-wheel icon by the clock (it may be behind the ^ arrow) and click it for settings and your layout.");
        if let Some(addon) = &installed.addon {
            text.push_str(&format!(
                "\n\nThe WoW addon is in {}. Restart WoW to load it; /gls in game shows its commands.",
                addon.display()
            ));
        }
        let addr = Config::load(&config::default_config_path()).map(|c| c.openrgb).unwrap_or_else(|_| Config::default().openrgb);
        if install::openrgb_reachable(&addr) {
            ask(&text, MB_OK | MB_ICONINFORMATION);
            return;
        }
        text.push_str(
            "\n\nOne more step: OpenRGB isn't answering. Glowstarling controls your devices through OpenRGB, so:\n\
             1. Install OpenRGB from openrgb.org and start it.\n\
             2. In OpenRGB, open the SDK Server tab and click Start Server.\n\
             3. In OpenRGB's Settings, turn on starting the server (and OpenRGB) with Windows.\n\n\
             Glowstarling connects by itself once OpenRGB is running. Open openrgb.org now?",
        );
        if ask(&text, MB_YESNO | MB_ICONWARNING) == IDYES {
            system::open_url(OPENRGB_SITE);
        }
    }
}

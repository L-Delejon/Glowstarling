//! Updates: checks for a new release once a day, then announces it or installs it.

use glowstarling::config::Config;
use glowstarling::{install, log};
use std::path::PathBuf;
use std::sync::Arc;
use crate::app::App;
use crate::icon::balloon;


/// Checks for a newer release now and then once a day, on a thread of its own.
pub(crate) fn start_update_checks(config_path: PathBuf) -> Arc<std::sync::Mutex<Option<glowstarling::update::Update>>> {
    let found = Arc::new(std::sync::Mutex::new(None));
    let out = found.clone();
    let _ = std::thread::Builder::new().name("updates".into()).spawn(move || {
        // Give sign-in a moment: the network may not be up yet.
        std::thread::sleep(std::time::Duration::from_secs(30));
        loop {
            if Config::load(&config_path).map(|c| c.check_for_updates).unwrap_or(true) {
                match glowstarling::update::check(install::VERSION) {
                    Ok(Some(u)) => {
                        log!("Glowstarling {} is out (you have {}).", u.version, install::VERSION);
                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(u);
                    }
                    Ok(None) => {}
                    Err(e) => log!("Update check: {e:#}"),
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(24 * 60 * 60));
        }
    });
    found
}

/// Installs a newly found version when `auto_update` is on; otherwise, or if
/// that can't be done, shows one notification per new version. Also shows the
/// updater's own notifications.
pub(crate) fn announce_update(app: &mut App) {
    auto_update(app);
    if !app.icon_added {
        return;
    }
    let note = app.update_note.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((title, text)) = note {
        balloon(app, &title, &text);
        return;
    }
    let Some(u) = app.update.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    if app.update_shown.as_deref() == Some(&u.version) {
        return;
    }
    app.update_shown = Some(u.version.clone());
    let text = if can_update_itself(&u) {
        "Click here to update now. Your settings and effects stay as they are."
    } else {
        "Click here to see what's new and download the setup."
    };
    balloon(app, &format!("Glowstarling {} is out", u.version), text);
}

/// Starts installing a newly found version, once per version, if this copy
/// can update itself and `auto_update` is on.
fn auto_update(app: &mut App) {
    let Some(u) = app.update.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    if app.auto_tried.as_deref() == Some(&u.version) {
        return;
    }
    app.auto_tried = Some(u.version.clone());
    if !can_update_itself(&u) || !Config::load(&app.config_path).map(|c| c.auto_update).unwrap_or(true) {
        return;
    }
    log!("Installing Glowstarling {} automatically.", u.version);
    // Its progress, or why it failed, is what's shown, not "is out".
    app.update_shown = Some(u.version.clone());
    start_update(app, u);
}

/// Whether this copy can update itself to `u`: the release has a checkable
/// installer, and this is the installed copy (not a build run from elsewhere).
pub(crate) fn can_update_itself(u: &glowstarling::update::Update) -> bool {
    let installed = install::install_dir().join(install::TRAY_EXE);
    let this = std::env::current_exe().ok();
    u.installer.is_some()
        && this.is_some_and(|t| t.to_string_lossy().eq_ignore_ascii_case(&installed.to_string_lossy()))
}

/// Downloads and checks the update on a thread of its own, then runs its
/// installer, which closes this app, installs and starts the new version.
pub(crate) fn start_update(app: &App, u: glowstarling::update::Update) {
    use std::sync::atomic::Ordering;
    let Some(installer) = u.installer.clone() else { return };
    if app.updating.swap(true, Ordering::SeqCst) {
        return; // already on it
    }
    let (updating, note, found) = (app.updating.clone(), app.update_note.clone(), app.update.clone());
    *note.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((format!("Updating to Glowstarling {}", u.version), "Downloading the update...".to_string()));
    let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
        log!("Updating to Glowstarling {}: downloading {}.", u.version, installer.url);
        let dir = std::env::temp_dir().join("Glowstarling-update");
        let run = glowstarling::update::download(&installer, &dir).and_then(|path| {
            log!("Update downloaded and checked; installing.");
            std::process::Command::new(&path).arg("--update").spawn().map_err(anyhow::Error::from)
        });
        if let Err(e) = run {
            log!("Update failed: {e:#}");
            // The next click opens the release page instead.
            if let Some(f) = found.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                f.installer = None;
            }
            *note.lock().unwrap_or_else(|e| e.into_inner()) = Some((
                "Glowstarling couldn't update".to_string(),
                format!("{e:#}. Click to download it from the release page."),
            ));
            updating.store(false, Ordering::SeqCst);
        }
    });
}

//! The settings page: a tiny web server on 127.0.0.1 that the tray app shows in
//! its settings window (or the browser, without WebView2). It only runs while the
//! tray app does, and only answers requests that carry its random token, so other
//! web pages can't change your settings.

use crate::config::{self, Config};
use crate::config_edit::{self, DeviceEdit};
use crate::effects;
use crate::generator;
use crate::engine::Control;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const PAGE: &str = include_str!("settings.html");
const MAX_BODY: usize = 256 * 1024;

pub struct Server {
    pub port: u16,
    token: String,
}

impl Server {
    /// Starts the server on a free local port.
    pub fn start(control: Arc<Control>, config_path: PathBuf, effects_dir: PathBuf) -> Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0").context("starting the settings page")?;
        let port = listener.local_addr()?.port();
        let token = random_token();
        let ctx = Arc::new(Context_ { control, config_path, effects_dir, port, token: token.clone() });
        std::thread::Builder::new().name("settings".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let ctx = ctx.clone();
                // One short thread per request keeps a slow browser from blocking others.
                let _ = std::thread::Builder::new().name("settings-request".into()).spawn(move || {
                    if let Err(e) = handle(&ctx, stream) {
                        log!("Settings page request failed: {e:#}");
                    }
                });
            }
        })?;
        log!("Settings page ready on port {port}.");
        Ok(Server { port, token })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/#{}", self.port, self.token)
    }
}

struct Context_ {
    control: Arc<Control>,
    config_path: PathBuf,
    effects_dir: PathBuf,
    port: u16,
    token: String,
}

fn random_token() -> String {
    // RandomState is seeded from the operating system's random source.
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i ^ std::process::id() as u64);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &TcpStream) -> Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else { bail!("bad request line") };
    let (method, path) = (method.to_string(), path.to_string());
    let mut headers = Vec::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if headers.len() > 64 {
            bail!("too many headers");
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let mut req = Request { method, path, headers, body: Vec::new() };
    let len: usize = req.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        bail!("request too large");
    }
    req.body = vec![0; len];
    reader.read_exact(&mut req.body)?;
    Ok(req)
}

fn respond(mut stream: &TcpStream, status: &str, content_type: &str, body: &[u8]) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    Ok(())
}

fn handle(ctx: &Context_, stream: TcpStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let req = read_request(&stream)?;

    // Only our own address: stops other sites from reaching us through DNS tricks.
    let host_ok = req.header("host").is_some_and(|h| h == format!("127.0.0.1:{}", ctx.port));
    if !host_ok {
        return respond(&stream, "403 Forbidden", "text/plain", b"forbidden");
    }
    if req.method == "GET" && req.path == "/" {
        return respond(&stream, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes());
    }
    // The page reads the token from its address and sends it in a header, which
    // other web pages can't do without asking first (and we never allow that).
    if req.header("x-token") != Some(ctx.token.as_str()) {
        return respond(&stream, "403 Forbidden", "text/plain", b"forbidden");
    }
    let result = api(ctx, &req);
    match result {
        Ok(v) => respond(&stream, "200 OK", "application/json", v.to_string().as_bytes()),
        Err(e) => {
            let body = json!({ "error": format!("{e:#}") });
            respond(&stream, "400 Bad Request", "application/json", body.to_string().as_bytes())
        }
    }
}

fn api(ctx: &Context_, req: &Request) -> Result<Value> {
    let body = || -> Result<Value> { serde_json::from_slice(&req.body).context("reading the request") };
    let path = &ctx.config_path;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/state") => state(ctx),
        ("GET", "/api/colors") => Ok(json!(ctx.control.preview())),
        ("POST", "/api/effect") => {
            let b = body()?;
            let name = b["name"].as_str().context("no effect name")?;
            effects::find(&ctx.effects_dir, name)?;
            config_edit::set_effect(path, name)?;
            ctx.control.lights_off.store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({}))
        }
        ("POST", "/api/params") => {
            let params: toml::Table = serde_json::from_value(body()?).context("reading the settings")?;
            config_edit::set_effect_params(path, &params)?;
            Ok(json!({}))
        }
        ("POST", "/api/brightness") => {
            let v = body()?["value"].as_f64().context("no brightness")?;
            config_edit::set_brightness(path, v as f32)?;
            Ok(json!({}))
        }
        ("POST", "/api/game") => {
            let b = body()?;
            let id = b["id"].as_str().context("no game")?;
            config_edit::set_game(path, id, b["enabled"].as_bool(), b["takeover"].as_bool())?;
            Ok(json!({}))
        }
        ("POST", "/api/game_params") => {
            let b = body()?;
            let id = b["id"].as_str().context("no game")?;
            let variant = b["variant"].as_str().filter(|v| !v.is_empty());
            let params: toml::Table =
                serde_json::from_value(b["params"].clone()).context("reading the game's settings")?;
            config_edit::set_game_params(path, id, variant, &params)?;
            Ok(json!({}))
        }
        ("POST", "/api/devices") => {
            let edits: Vec<DeviceEdit> = serde_json::from_value(body()?).context("reading the device changes")?;
            config_edit::set_devices(path, &edits)?;
            Ok(json!({}))
        }
        ("POST", "/api/test_white") => {
            let slot = body()?["slot"].as_u64().context("no device")?;
            ctx.control.test_white(slot as usize);
            Ok(json!({}))
        }
        ("POST", "/api/profile") => {
            let b = body()?;
            let name = b["name"].as_str().map(str::to_string);
            match b["action"].as_str().unwrap_or("use") {
                "use" => config_edit::use_profile(path, name.as_deref().filter(|n| !n.is_empty()))?,
                "save" => config_edit::save_profile(path, name.as_deref().context("no profile name")?)?,
                "delete" => config_edit::delete_profile(path, name.as_deref().context("no profile name")?)?,
                other => bail!("unknown profile action {other:?}"),
            }
            ctx.control.lights_off.store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({}))
        }
        ("POST", "/api/generate") => {
            // A new random effect, written to `generated.lua` (each Generate
            // replaces it) and shown at once.
            let b = body()?;
            let mut recipe: generator::Recipe = serde_json::from_value(b).context("reading the recipe")?;
            if recipe.seed == 0 {
                recipe.seed = random_seed();
            }
            let name = generator::name_for(&recipe);
            let code = generator::generate(&recipe, &name)?;
            std::fs::create_dir_all(&ctx.effects_dir)?;
            std::fs::write(ctx.effects_dir.join(format!("{GENERATED}.lua")), code)?;
            config_edit::set_effect(path, GENERATED)?;
            ctx.control.lights_off.store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({ "name": name, "seed": recipe.seed }))
        }
        ("POST", "/api/keep_generated") => {
            // Keep the generated effect under its own name, so the next Generate
            // doesn't replace it.
            let b = body()?;
            let recipe: generator::Recipe = serde_json::from_value(b["recipe"].clone()).context("reading the recipe")?;
            let name = b["name"].as_str().unwrap_or_default();
            let code = generator::generate(&recipe, name)?;
            let id = free_effect_id(&ctx.effects_dir, &effect_id_from(name));
            std::fs::write(ctx.effects_dir.join(format!("{id}.lua")), code)?;
            config_edit::set_effect(path, &id)?;
            let _ = std::fs::remove_file(ctx.effects_dir.join(format!("{GENERATED}.lua")));
            Ok(json!({ "id": id }))
        }
        ("POST", "/api/delete_effect") => {
            let id = body()?["id"].as_str().context("no effect")?.to_string();
            delete_effect(ctx, &id)?;
            Ok(json!({}))
        }
        ("POST", "/api/restart_effects") => {
            // Loads the effects again, so one that stopped after an error runs again.
            ctx.control.rebuild.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({}))
        }
        ("POST", "/api/lights") => {
            let off = !body()?["on"].as_bool().unwrap_or(true);
            ctx.control.lights_off.store(off, std::sync::atomic::Ordering::Relaxed);
            Ok(json!({}))
        }
        ("POST", "/api/open") => {
            let what = body()?["what"].as_str().unwrap_or_default().to_string();
            let target = match what.as_str() {
                "config" => ctx.config_path.clone(),
                "effects" => {
                    let _ = std::fs::create_dir_all(&ctx.effects_dir);
                    ctx.effects_dir.clone()
                }
                "log" => config::app_dir().join("glowstarling.log"),
                _ => bail!("unknown item"),
            };
            crate::system::open(&target);
            Ok(json!({}))
        }
        _ => bail!("unknown request {} {}", req.method, req.path),
    }
}

/// Deletes one of your own effects from the effects folder. If it is showing now,
/// the default effect takes its place; if a device or another profile uses it,
/// nothing is deleted, so the lights never end up on an effect that's gone. An
/// effect that replaces a built-in one is always deleted: the built-in comes back.
fn delete_effect(ctx: &Context_, id: &str) -> Result<()> {
    // Only a file that is in the folder now, so `id` can't point anywhere else.
    let file = std::fs::read_dir(&ctx.effects_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lua"))
                && p.file_stem().and_then(|s| s.to_str()) == Some(id)
        })
        .with_context(|| format!("{id:?} isn't one of your effects"))?;
    if !effects::is_builtin(id) {
        let path = &ctx.config_path;
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let raw: Config = toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        let uses = |e: &Option<config::EffectRef>| e.as_ref().is_some_and(|e| e.name == id);
        let mut users: Vec<String> = Vec::new();
        for d in raw.devices.iter().filter(|d| uses(&d.effect)) {
            users.push(format!("the device \"{}\"", d.name_match));
        }
        for p in raw.profiles.iter().filter(|p| p.name != raw.active_profile && uses(&p.effect)) {
            users.push(format!("the profile \"{}\"", p.name));
        }
        if raw.profile().is_some() && raw.effect.name == id {
            users.push("your settings without a profile".into());
        }
        if !users.is_empty() {
            bail!("{} still uses this effect; pick another effect there first", users.join(", "));
        }
        if Config::load(path)?.effect.name == id {
            config_edit::set_effect(path, &Config::default().effect.name)?;
        }
    }
    std::fs::remove_file(&file).with_context(|| format!("deleting {}", file.display()))?;
    log!("Deleted the effect {}.", file.display());
    Ok(())
}

/// The id (file name) of the generator's latest, not yet kept, effect.
const GENERATED: &str = "generated";

fn random_seed() -> u64 {
    let mut h = RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish() % 1_000_000_000 + 1
}

/// A file name for an effect called `name`: lowercase letters, digits and `_`.
fn effect_id_from(name: &str) -> String {
    let mut id = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c);
        } else if !id.ends_with('_') && !id.is_empty() {
            id.push('_');
        }
    }
    let id = id.trim_end_matches('_').chars().take(40).collect::<String>();
    if id.is_empty() { "my_effect".into() } else { id }
}

/// `id`, or `id_2`, `id_3`... if an effect (built-in or yours) already has it.
fn free_effect_id(dir: &std::path::Path, id: &str) -> String {
    let taken: Vec<String> = effects::available(dir).into_iter().map(|e| e.id).collect();
    let mut n = 1;
    loop {
        let candidate = if n == 1 { id.to_string() } else { format!("{id}_{n}") };
        if candidate != GENERATED && !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn state(ctx: &Context_) -> Result<Value> {
    let cfg = Config::load(&ctx.config_path).unwrap_or_default();
    let effects: Vec<Value> = effects::available(&ctx.effects_dir)
        .into_iter()
        .map(|src| match effects::Effect::load(&src, &toml::Table::new()) {
            Ok(fx) => json!({ "id": src.id, "name": fx.name, "builtin": src.builtin,
                "replaces_builtin": !src.builtin && effects::is_builtin(&src.id), "params": fx.defaults }),
            Err(e) => json!({ "id": src.id, "name": src.id, "builtin": src.builtin,
                "replaces_builtin": !src.builtin && effects::is_builtin(&src.id), "error": format!("{e:#}") }),
        })
        .collect();
    let status = ctx.control.status();
    // Every game, with its settings and what it is doing now.
    let games: Vec<Value> = crate::games::ALL
        .iter()
        .map(|g| {
            let gc = cfg.game(g.id);
            let playing = status.games.iter().find(|s| s.id == g.id);
            json!({
                "id": g.id,
                "name": g.name,
                "needs": g.needs,
                "effect": g.effect,
                "variants": g.variants.as_ref().map(|v| json!({ "label": v.label, "plural": v.plural, "list": v.list })),
                "enabled": gc.enabled,
                "takeover": gc.takeover,
                "params": gc.params,
                "own": gc.own(g),
                "status": playing.map(|p| &p.summary),
                "variant": playing.and_then(|p| p.variant),
            })
        })
        .collect();
    Ok(json!({
        "effect": { "name": cfg.effect.name, "params": cfg.effect.params },
        "brightness": cfg.brightness,
        "profiles": cfg.profiles.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "profile": cfg.profile().map(|p| p.name.clone()),
        "fps": cfg.fps,
        "games": games,
        "lights_on": !ctx.control.lights_off.load(std::sync::atomic::Ordering::Relaxed),
        "connected": status.connected,
        "problem": status.problem,
        "failed": status.failed_effects,
        "effects": effects,
        "patterns": generator::PATTERNS.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "devices": ctx.control.layout(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_names_become_safe_file_names() {
        assert_eq!(effect_id_from("Velvet Tide"), "velvet_tide");
        assert_eq!(effect_id_from(r"  ../..\evil: name!! "), "evil_name");
        assert_eq!(effect_id_from("???"), "my_effect");
        // Built-in names are taken, so a kept effect never hides one.
        assert_eq!(free_effect_id(std::path::Path::new("none"), "fire"), "fire_2");
        assert_eq!(free_effect_id(std::path::Path::new("none"), "generated"), "generated_2");
    }

    #[test]
    fn deleting_effects() {
        let dir = std::env::temp_dir().join(format!("glowstarling-delete-{}", std::process::id()));
        let fx = dir.join("effects");
        std::fs::create_dir_all(&fx).unwrap();
        let config_path = dir.join("config.toml");
        let ctx = Context_ {
            control: Default::default(),
            config_path: config_path.clone(),
            effects_dir: fx.clone(),
            port: 0,
            token: String::new(),
        };
        for id in ["mine", "used", "fire"] {
            std::fs::write(fx.join(format!("{id}.lua")), "").unwrap();
        }
        std::fs::write(
            &config_path,
            "[effect]\nname = \"mine\"\n\n[[device]]\nmatch = \"Mouse\"\n[device.effect]\nname = \"used\"\n",
        )
        .unwrap();

        // Only files in the folder, never a path elsewhere or a built-in.
        assert!(delete_effect(&ctx, "../config").is_err());
        assert!(delete_effect(&ctx, "breathing").is_err());
        // Used by a device: kept.
        let err = delete_effect(&ctx, "used").unwrap_err().to_string();
        assert!(err.contains("Mouse"), "{err}");
        assert!(fx.join("used.lua").exists());
        // Showing now: deleted, and the default takes its place.
        delete_effect(&ctx, "mine").unwrap();
        assert!(!fx.join("mine.lua").exists());
        assert_eq!(Config::load(&config_path).unwrap().effect.name, Config::default().effect.name);
        // Your own fire: deleted, the built-in comes back.
        delete_effect(&ctx, "fire").unwrap();
        assert!(!fx.join("fire.lua").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

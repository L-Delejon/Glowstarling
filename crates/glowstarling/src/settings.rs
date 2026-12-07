//! The settings page: a tiny web server on 127.0.0.1 that the tray app opens in
//! your browser. It only runs while the tray app does, and only answers requests
//! that carry its random token, so other web pages can't change your settings.

use crate::config::{self, Config};
use crate::config_edit::{self, DeviceEdit};
use crate::effects;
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
        ("POST", "/api/wow") => {
            let b = body()?;
            config_edit::set_wow(path, b["enabled"].as_bool(), b["takeover"].as_bool())?;
            Ok(json!({}))
        }
        ("POST", "/api/devices") => {
            let edits: Vec<DeviceEdit> = serde_json::from_value(body()?).context("reading the device changes")?;
            config_edit::set_devices(path, &edits)?;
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

fn state(ctx: &Context_) -> Result<Value> {
    let cfg = Config::load(&ctx.config_path).unwrap_or_default();
    let effects: Vec<Value> = effects::available(&ctx.effects_dir)
        .into_iter()
        .map(|src| match effects::Effect::load(&src, &toml::Table::new()) {
            Ok(fx) => json!({ "id": src.id, "name": fx.name, "builtin": src.builtin, "params": fx.defaults }),
            Err(e) => json!({ "id": src.id, "name": src.id, "builtin": src.builtin, "error": format!("{e:#}") }),
        })
        .collect();
    let status = ctx.control.status();
    Ok(json!({
        "effect": { "name": cfg.effect.name, "params": cfg.effect.params },
        "brightness": cfg.brightness,
        "fps": cfg.fps,
        "wow": { "enabled": cfg.wow.enabled, "takeover": cfg.wow.takeover, "status": status.wow },
        "lights_on": !ctx.control.lights_off.load(std::sync::atomic::Ordering::Relaxed),
        "connected": status.connected,
        "problem": status.problem,
        "effects": effects,
        "devices": ctx.control.layout(),
    }))
}

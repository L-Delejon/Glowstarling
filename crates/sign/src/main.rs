//! Signs Glowstarling's installers with the release key, so the updater in
//! installed copies accepts them (see `glowstarling::update`).
//!
//! ```text
//! glowstarling-sign new-key            make the release key (once) and show its public half
//! glowstarling-sign sign <installer>   write <installer>.sig next to it
//! ```
//!
//! The key is read from `GLOWSTARLING_RELEASE_KEY` if set, else from
//! `%USERPROFILE%\.glowstarling\release-signing.key`. It never goes into the
//! repository or onto GitHub: keep a copy somewhere safe (a password manager or
//! a USB stick). Lose it and installed copies can only update by hand; leak it
//! and anyone with the GitHub account could push an update.

use anyhow::{Context, Result, bail, ensure};
use ed25519_dalek::{Signer, SigningKey};
use glowstarling::update;
use std::path::{Path, PathBuf};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["new-key"] => new_key(&key_path()?),
        ["sign", installer] => sign(&key_path()?, Path::new(installer)),
        _ => bail!("usage: glowstarling-sign new-key | glowstarling-sign sign <installer>"),
    }
}

fn key_path() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("GLOWSTARLING_RELEASE_KEY") {
        return Ok(p.into());
    }
    let home = std::env::var_os("USERPROFILE").context("USERPROFILE isn't set")?;
    Ok(Path::new(&home)
        .join(".glowstarling")
        .join("release-signing.key"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn new_key(path: &Path) -> Result<()> {
    ensure!(
        !path.exists(),
        "{} already exists: not replacing a release key",
        path.display()
    );
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret)
        .map_err(|e| anyhow::anyhow!("no random numbers from Windows: {e}"))?;
    let key = SigningKey::from_bytes(&secret);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, format!("{}\n", hex(&secret)))
        .with_context(|| format!("writing {}", path.display()))?;
    let public = key.verifying_key().to_bytes();
    println!("Release key written to {}", path.display());
    println!("Back it up somewhere safe, and never commit or upload it.");
    println!();
    println!("Its public half, for RELEASE_KEYS in crates/glowstarling/src/update.rs:");
    println!(
        "{}",
        public
            .iter()
            .map(|b| format!("0x{b:02x}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

fn sign(key_path: &Path, installer: &Path) -> Result<()> {
    let text = std::fs::read_to_string(key_path).with_context(|| {
        format!(
            "reading the release key {} (make one with `glowstarling-sign new-key`)",
            key_path.display()
        )
    })?;
    let secret = update::parse_hex::<32>(text.trim()).context("the release key file is damaged")?;
    let key = SigningKey::from_bytes(&secret);
    // The updater only trusts its own list: a key that isn't on it is no use.
    ensure!(
        update::RELEASE_KEYS.contains(&key.verifying_key().to_bytes()),
        "this key isn't one of RELEASE_KEYS in update.rs, so the updater would refuse what it signs"
    );
    let message = update::message_for_file(installer)?;
    let signature = key.sign(&message).to_bytes();
    ensure!(
        update::is_signed(&message, &signature, update::RELEASE_KEYS),
        "the signature doesn't check out"
    );
    let mut out = installer.as_os_str().to_owned();
    out.push(".sig");
    let out = PathBuf::from(out);
    std::fs::write(&out, format!("{}\n", hex(&signature)))
        .with_context(|| format!("writing {}", out.display()))?;
    println!("Signed: {}", out.display());
    Ok(())
}

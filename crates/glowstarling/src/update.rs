//! Asks GitHub whether a newer Glowstarling has been released, and fetches its
//! installer when you choose to update.
//!
//! The installer is only taken from this project's own releases on GitHub, and
//! only if it is exactly the file GitHub lists (the same name, size and SHA-256
//! checksum) and it carries a signature made with the project's release key,
//! which never leaves the maintainer's PC. So even someone who takes over the
//! GitHub account can't push an installer to everyone: without the key, their
//! release is refused and the tray app offers the release page instead.

use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

/// The project's releases on GitHub.
pub const RELEASES_PAGE: &str = "https://github.com/L-Delejon/Glowstarling/releases";
const LATEST_RELEASE: &str = "https://api.github.com/repos/L-Delejon/Glowstarling/releases/latest";
/// Where release files are, and the only place installers are fetched from.
const DOWNLOADS: &str = "https://github.com/L-Delejon/Glowstarling/releases/download/";
/// More than any installer would be: a bigger answer is refused.
const MAX_INSTALLER: u64 = 64 << 20;
/// A signature file is 128 hex digits and maybe a line break.
const MAX_SIGNATURE: u64 = 1024;

/// The public halves of the keys releases are signed with (ed25519). An
/// installer must be signed by one of them. To move to a new key, release a
/// version that lists both, signed with the old one, then sign with the new.
pub const RELEASE_KEYS: &[[u8; 32]] = &[RELEASE_KEY_1];
/// Made 2026-12-16 with `glowstarling-sign new-key`.
const RELEASE_KEY_1: [u8; 32] = [
    0x12, 0xd6, 0x7a, 0x02, 0x07, 0xde, 0xc6, 0xb5, 0x8c, 0x8f, 0x90, 0xa3, 0xa8, 0xbe, 0xe0, 0xc9, 0xb1, 0xa6, 0x2f, 0x35,
    0xd1, 0x21, 0xb2, 0x75, 0x64, 0x32, 0x8a, 0x5b, 0x82, 0xf9, 0xb5, 0x30,
];

/// A release newer than the one running.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    pub page: String,
    /// Its installer, when the release has one that can be checked.
    pub installer: Option<Installer>,
}

/// A release's installer, as GitHub lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Installer {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// Its signature file, `<name>.sig`, next to it in the release.
    pub signature_url: String,
}

/// The latest release, if it is newer than `current`.
pub fn check(current: &str) -> Result<Option<Update>> {
    let body = fetch(LATEST_RELEASE, "application/vnd.github+json", 1 << 20)?;
    newer_release(&String::from_utf8_lossy(&body), current)
}

/// Reads GitHub's answer about the latest release.
fn newer_release(body: &str, current: &str) -> Result<Option<Update>> {
    let v: serde_json::Value = serde_json::from_str(body).context("reading GitHub's answer")?;
    let tag = v["tag_name"].as_str().context("GitHub's answer has no version")?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&version, current) {
        return Ok(None);
    }
    let page = v["html_url"].as_str().filter(|u| u.starts_with("https://github.com/")).unwrap_or(RELEASES_PAGE);
    let installer = installer_of(&v, &version);
    Ok(Some(Update { version, page: page.to_string(), installer }))
}

/// The release's `Glowstarling-Setup-<version>.exe`, if it is one of this
/// project's release files, GitHub gives its checksum and its signature file
/// is there too.
fn installer_of(release: &serde_json::Value, version: &str) -> Option<Installer> {
    fn url_of<'a>(a: &'a serde_json::Value, name: &str) -> Option<&'a str> {
        a["browser_download_url"].as_str().filter(|u| u.starts_with(DOWNLOADS) && u.ends_with(&format!("/{name}")))
    }
    let name = format!("Glowstarling-Setup-{version}.exe");
    let assets = release["assets"].as_array()?;
    let asset = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name));
    let exe = asset(&name)?;
    let url = url_of(exe, &name)?;
    let size = exe["size"].as_u64().filter(|&s| s > 0 && s <= MAX_INSTALLER)?;
    let hex = exe["digest"].as_str()?.strip_prefix("sha256:")?;
    let sig_name = format!("{name}.sig");
    let signature_url = url_of(asset(&sig_name)?, &sig_name)?.to_string();
    Some(Installer { url: url.to_string(), size, sha256: parse_hex(hex)?, signature_url, name })
}

/// Hex text (like a checksum or a signature) as `N` bytes.
pub fn parse_hex<const N: usize>(hex: &str) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    if hex.len() != N * 2 || !hex.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Downloads `installer` into `dir` and returns where it is, once it has been
/// checked to be exactly the file GitHub lists, signed with a release key.
pub fn download(installer: &Installer, dir: &Path) -> Result<PathBuf> {
    for url in [&installer.url, &installer.signature_url] {
        ensure!(url.starts_with(DOWNLOADS), "not one of Glowstarling's releases: {url}");
    }
    let signature = fetch(&installer.signature_url, "application/octet-stream", MAX_SIGNATURE)?;
    let bytes = fetch(&installer.url, "application/octet-stream", installer.size + 1)?;
    verify(&bytes, installer, &signature, RELEASE_KEYS)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(&installer.name);
    std::fs::write(&path, &bytes).with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

fn verify(bytes: &[u8], installer: &Installer, signature: &[u8], keys: &[[u8; 32]]) -> Result<()> {
    ensure!(
        bytes.len() as u64 == installer.size,
        "the download is {} bytes, GitHub lists {}: refused",
        bytes.len(),
        installer.size
    );
    let sha256 = sha256(bytes)?;
    ensure!(sha256 == installer.sha256, "the download's checksum doesn't match GitHub's: refused");
    let signature = std::str::from_utf8(signature).ok().and_then(|s| parse_hex::<64>(s.trim()));
    let signature = signature.context("the update's signature file is unreadable: refused")?;
    ensure!(
        is_signed(&signed_message(&installer.name, &sha256), &signature, keys),
        "the update isn't signed with Glowstarling's release key: refused"
    );
    Ok(())
}

/// What a release signature covers: the installer's name, which holds its
/// version (so an older installer can't pass for a newer one), and its checksum.
pub fn signed_message(name: &str, sha256: &[u8; 32]) -> Vec<u8> {
    let mut m = format!("Glowstarling installer v1\n{name}\n").into_bytes();
    m.extend_from_slice(sha256);
    m
}

/// The message to sign for the installer file at `path`.
pub fn message_for_file(path: &Path) -> Result<Vec<u8>> {
    let name = path.file_name().and_then(|n| n.to_str()).context("the installer has no file name")?;
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(signed_message(name, &sha256(&bytes)?))
}

/// Whether `signature` over `message` was made with one of `keys`.
pub fn is_signed(message: &[u8], signature: &[u8; 64], keys: &[[u8; 32]]) -> bool {
    let signature = ed25519_dalek::Signature::from_bytes(signature);
    keys.iter().any(|k| {
        ed25519_dalek::VerifyingKey::from_bytes(k).is_ok_and(|k| k.verify_strict(message, &signature).is_ok())
    })
}

#[cfg(windows)]
fn sha256(bytes: &[u8]) -> Result<[u8; 32]> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    let len = u32::try_from(bytes.len()).context("too big to check")?;
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, bytes.as_ptr(), len, out.as_mut_ptr(), 32)
    };
    ensure!(status == 0, "Windows could not compute the checksum (status {status:#x})");
    Ok(out)
}

#[cfg(not(windows))]
fn sha256(_bytes: &[u8]) -> Result<[u8; 32]> {
    bail!("checking downloads is only supported on Windows")
}

/// Whether version `a` (like "0.2.0") comes after `b`.
pub fn is_newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| -> Vec<u64> {
        s.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(3).collect()
    };
    parts(a) > parts(b)
}

/// HTTPS GET with Windows' own web client (respects the system proxy and follows
/// redirects, as GitHub's downloads need). Refuses answers longer than `limit`.
#[cfg(windows)]
fn fetch(url: &str, accept: &str, limit: u64) -> Result<Vec<u8>> {
    use crate::system::wide;
    use std::ffi::c_void;
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let fail = |what: &str| anyhow::anyhow!("{what} failed (error {})", unsafe {
        windows_sys::Win32::Foundation::GetLastError()
    });

    let rest = url.strip_prefix("https://").context("only https addresses are fetched")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    unsafe {
        let agent = wide(&format!("Glowstarling/{}", crate::install::VERSION));
        let session = Handle(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err(fail("starting the web client"));
        }
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 30_000);
        let connection = Handle(WinHttpConnect(session.0, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connection.0.is_null() {
            return Err(fail("reaching GitHub"));
        }
        let request = Handle(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(fail("asking GitHub"));
        }
        let headers = wide(&format!("Accept: {accept}"));
        WinHttpAddRequestHeaders(request.0, headers.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);
        if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
        {
            return Err(fail("asking GitHub"));
        }
        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            std::ptr::null_mut(),
        );
        let mut body = Vec::new();
        loop {
            let mut buf = [0u8; 8192];
            let mut read = 0u32;
            if WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0 {
                return Err(fail("reading GitHub's answer"));
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
            ensure!(body.len() as u64 <= limit, "GitHub's answer is longer than expected");
        }
        match status {
            200 => Ok(body),
            // A private repository, or no release yet, looks like this.
            404 => bail!("no public release found"),
            other => bail!("GitHub answered {other}"),
        }
    }
}

#[cfg(not(windows))]
fn fetch(_url: &str, _accept: &str, _limit: u64) -> Result<Vec<u8>> {
    bail!("checking for updates is only supported on Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn reads_the_latest_release() {
        let body = r#"{"tag_name":"v0.2.0","html_url":"https://github.com/L-Delejon/Glowstarling/releases/tag/v0.2.0"}"#;
        let u = newer_release(body, "0.1.0").unwrap().unwrap();
        assert_eq!(u.version, "0.2.0");
        assert!(u.page.ends_with("/v0.2.0"));
        assert_eq!(newer_release(body, "0.2.0").unwrap(), None);
        // A page somewhere else is never opened.
        let odd = r#"{"tag_name":"v9.0.0","html_url":"https://example.com/x"}"#;
        assert_eq!(newer_release(odd, "0.1.0").unwrap().unwrap().page, RELEASES_PAGE);
    }

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const BASE: &str = "https://github.com/L-Delejon/Glowstarling/releases/download/v0.4.0/";

    fn asset(name: &str, url: &str, size: u64, digest: &str) -> String {
        format!(r#"{{"name":"{name}","browser_download_url":"{url}","size":{size},"digest":"{digest}"}}"#)
    }

    fn release(assets: &[String]) -> String {
        format!(
            r#"{{"tag_name":"v0.4.0","html_url":"https://github.com/L-Delejon/Glowstarling/releases/tag/v0.4.0",
            "assets":[{{"name":"notes.txt","size":3}},{}]}}"#,
            assets.join(",")
        )
    }

    fn exe(url: &str, size: u64, digest: &str) -> String {
        asset("Glowstarling-Setup-0.4.0.exe", url, size, digest)
    }

    fn sig() -> String {
        let name = "Glowstarling-Setup-0.4.0.exe.sig";
        asset(name, &format!("{BASE}{name}"), 129, "")
    }

    #[test]
    fn finds_the_installer_only_where_it_belongs() {
        let good_url = format!("{BASE}Glowstarling-Setup-0.4.0.exe");
        let digest = format!("sha256:{ABC_SHA256}");
        let installer = |assets: &[String]| newer_release(&release(assets), "0.3.0").unwrap().unwrap().installer;
        let i = installer(&[exe(&good_url, 3, &digest), sig()]).expect("found");
        assert_eq!((i.size, i.url.as_str()), (3, good_url.as_str()));
        assert_eq!(i.sha256, parse_hex(ABC_SHA256).unwrap());
        assert_eq!(i.signature_url, format!("{BASE}Glowstarling-Setup-0.4.0.exe.sig"));

        // Somewhere else, another name, no checksum, an odd size, no signature: no installer.
        let elsewhere = "https://example.com/L-Delejon/Glowstarling/releases/download/v0.4.0/Glowstarling-Setup-0.4.0.exe";
        assert_eq!(installer(&[exe(elsewhere, 3, &digest), sig()]), None);
        let fork = "https://github.com/someone/Glowstarling/releases/download/v0.4.0/Glowstarling-Setup-0.4.0.exe";
        assert_eq!(installer(&[exe(fork, 3, &digest), sig()]), None);
        let older = asset("Glowstarling-Setup-0.3.9.exe", &good_url, 3, &digest);
        assert_eq!(installer(&[older, sig()]), None);
        assert_eq!(installer(&[exe(&good_url, 3, "md5:abc"), sig()]), None);
        assert_eq!(installer(&[exe(&good_url, 1 << 40, &digest), sig()]), None);
        assert_eq!(installer(&[exe(&good_url, 3, &digest)]), None, "unsigned");
        let odd_sig = asset("Glowstarling-Setup-0.4.0.exe.sig", "https://example.com/x.sig", 129, "");
        assert_eq!(installer(&[exe(&good_url, 3, &digest), odd_sig]), None);
        // An older release without checksums still shows up, with its page.
        let plain = r#"{"tag_name":"v0.4.0","html_url":"https://github.com/L-Delejon/Glowstarling/releases/tag/v0.4.0"}"#;
        assert_eq!(newer_release(plain, "0.3.0").unwrap().unwrap().installer, None);
    }

    fn test_key(seed: u8) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
    }

    fn sign(key: &ed25519_dalek::SigningKey, name: &str, sha256: &[u8; 32]) -> Vec<u8> {
        use ed25519_dalek::Signer;
        let sig = key.sign(&signed_message(name, sha256)).to_bytes();
        let hex: String = sig.iter().map(|b| format!("{b:02x}")).collect();
        format!("{hex}\r\n").into_bytes()
    }

    #[test]
    #[cfg(windows)]
    fn downloads_are_checked_byte_for_byte_and_signed() {
        let sha = parse_hex(ABC_SHA256).unwrap();
        let name = "Glowstarling-Setup-0.4.0.exe";
        let i = Installer { name: name.into(), url: DOWNLOADS.into(), size: 3, sha256: sha, signature_url: DOWNLOADS.into() };
        let key = test_key(7);
        let keys = [key.verifying_key().to_bytes()];
        let good = sign(&key, name, &sha);
        assert!(verify(b"abc", &i, &good, &keys).is_ok());
        assert!(verify(b"abd", &i, &good, &keys).is_err(), "changed content");
        assert!(verify(b"abcd", &i, &good, &keys).is_err(), "changed size");

        // Someone else's key, another version's signature, a broken file: refused.
        assert!(verify(b"abc", &i, &sign(&test_key(8), name, &sha), &keys).is_err(), "other key");
        assert!(verify(b"abc", &i, &sign(&key, "Glowstarling-Setup-0.3.9.exe", &sha), &keys).is_err(), "other version");
        assert!(verify(b"abc", &i, b"", &keys).is_err(), "empty");
        assert!(verify(b"abc", &i, &good[..100], &keys).is_err(), "cut short");
        // Any of the listed keys will do.
        let both = [test_key(8).verifying_key().to_bytes(), keys[0]];
        assert!(verify(b"abc", &i, &good, &both).is_ok());
    }

    #[test]
    fn the_release_key_is_a_real_key() {
        for k in RELEASE_KEYS {
            assert!(ed25519_dalek::VerifyingKey::from_bytes(k).is_ok());
        }
    }

    /// Against GitHub itself: the latest release's installer downloads and checks
    /// out. `cargo test -p glowstarling -- --ignored update`
    #[test]
    #[ignore = "needs the internet"]
    fn downloads_the_latest_installer() {
        let u = check("0.0.0").unwrap().expect("a release");
        let installer = u.installer.expect("the release has a checkable installer");
        let dir = std::env::temp_dir().join(format!("glowstarling-update-test-{}", std::process::id()));
        let path = download(&installer, &dir).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), installer.size);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

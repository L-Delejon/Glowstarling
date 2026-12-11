//! Asks GitHub whether a newer Glowstarling has been released, and fetches its
//! installer when you choose to update.
//!
//! The installer is only taken from this project's own releases on GitHub, and
//! only if it is exactly the file GitHub lists: the same name, size and SHA-256
//! checksum. Anything else is refused, and the tray app offers the release page
//! instead. Nothing is downloaded until you click to update.

use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

/// The project's releases on GitHub.
pub const RELEASES_PAGE: &str = "https://github.com/L-Delejon/Glowstarling/releases";
const LATEST_RELEASE: &str = "https://api.github.com/repos/L-Delejon/Glowstarling/releases/latest";
/// Where release files are, and the only place installers are fetched from.
const DOWNLOADS: &str = "https://github.com/L-Delejon/Glowstarling/releases/download/";
/// More than any installer would be: a bigger answer is refused.
const MAX_INSTALLER: u64 = 64 << 20;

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
/// project's release files and GitHub gives its checksum.
fn installer_of(release: &serde_json::Value, version: &str) -> Option<Installer> {
    let name = format!("Glowstarling-Setup-{version}.exe");
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(&name))?;
    let url = asset["browser_download_url"].as_str().filter(|u| u.starts_with(DOWNLOADS) && u.ends_with(&name))?;
    let size = asset["size"].as_u64().filter(|&s| s > 0 && s <= MAX_INSTALLER)?;
    let hex = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    Some(Installer { name, url: url.to_string(), size, sha256: parse_hex(hex)? })
}

fn parse_hex(hex: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Downloads `installer` into `dir` and returns where it is, once it has been
/// checked to be exactly the file GitHub lists.
pub fn download(installer: &Installer, dir: &Path) -> Result<PathBuf> {
    ensure!(installer.url.starts_with(DOWNLOADS), "not one of Glowstarling's releases: {}", installer.url);
    let bytes = fetch(&installer.url, "application/octet-stream", installer.size + 1)?;
    verify(&bytes, installer)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(&installer.name);
    std::fs::write(&path, &bytes).with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

fn verify(bytes: &[u8], installer: &Installer) -> Result<()> {
    ensure!(
        bytes.len() as u64 == installer.size,
        "the download is {} bytes, GitHub lists {}: refused",
        bytes.len(),
        installer.size
    );
    ensure!(sha256(bytes)? == installer.sha256, "the download's checksum doesn't match GitHub's: refused");
    Ok(())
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

    fn release(name: &str, url: &str, size: u64, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"v0.4.0","html_url":"https://github.com/L-Delejon/Glowstarling/releases/tag/v0.4.0",
            "assets":[{{"name":"notes.txt","size":3}},{{"name":"{name}","browser_download_url":"{url}","size":{size},"digest":"{digest}"}}]}}"#
        )
    }

    #[test]
    fn finds_the_installer_only_where_it_belongs() {
        let good_url = "https://github.com/L-Delejon/Glowstarling/releases/download/v0.4.0/Glowstarling-Setup-0.4.0.exe";
        let digest = format!("sha256:{ABC_SHA256}");
        let installer = |body: String| newer_release(&body, "0.3.0").unwrap().unwrap().installer;
        let i = installer(release("Glowstarling-Setup-0.4.0.exe", good_url, 3, &digest)).expect("found");
        assert_eq!((i.size, i.url.as_str()), (3, good_url));
        assert_eq!(i.sha256, parse_hex(ABC_SHA256).unwrap());

        // Somewhere else, another name, no checksum, an odd size: no installer.
        let elsewhere = "https://example.com/L-Delejon/Glowstarling/releases/download/v0.4.0/Glowstarling-Setup-0.4.0.exe";
        assert_eq!(installer(release("Glowstarling-Setup-0.4.0.exe", elsewhere, 3, &digest)), None);
        let fork = "https://github.com/someone/Glowstarling/releases/download/v0.4.0/Glowstarling-Setup-0.4.0.exe";
        assert_eq!(installer(release("Glowstarling-Setup-0.4.0.exe", fork, 3, &digest)), None);
        assert_eq!(installer(release("Glowstarling-Setup-0.3.9.exe", good_url, 3, &digest)), None);
        assert_eq!(installer(release("Glowstarling-Setup-0.4.0.exe", good_url, 3, "md5:abc")), None);
        assert_eq!(installer(release("Glowstarling-Setup-0.4.0.exe", good_url, 1 << 40, &digest)), None);
        // An older release without checksums still shows up, with its page.
        let plain = r#"{"tag_name":"v0.4.0","html_url":"https://github.com/L-Delejon/Glowstarling/releases/tag/v0.4.0"}"#;
        assert_eq!(newer_release(plain, "0.3.0").unwrap().unwrap().installer, None);
    }

    #[test]
    fn downloads_are_checked_byte_for_byte() {
        let i = Installer { name: "x.exe".into(), url: DOWNLOADS.into(), size: 3, sha256: parse_hex(ABC_SHA256).unwrap() };
        assert!(verify(b"abc", &i).is_ok());
        assert!(verify(b"abd", &i).is_err(), "changed content");
        assert!(verify(b"abcd", &i).is_err(), "changed size");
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

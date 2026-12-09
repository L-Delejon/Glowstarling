//! Asks GitHub whether a newer Glowstarling has been released. Only the version
//! number is compared; nothing is downloaded or installed: the tray app offers
//! to open the release page.

use anyhow::{Context, Result, bail};

/// The project's releases on GitHub.
pub const RELEASES_PAGE: &str = "https://github.com/L-Delejon/Glowstarling/releases";
const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/L-Delejon/Glowstarling/releases/latest";

/// A release newer than the one running.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    pub page: String,
}

/// The latest release, if it is newer than `current`.
pub fn check(current: &str) -> Result<Option<Update>> {
    let body = get(API_HOST, API_PATH)?;
    newer_release(&body, current)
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
    Ok(Some(Update { version, page: page.to_string() }))
}

/// Whether version `a` (like "0.2.0") comes after `b`.
pub fn is_newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| -> Vec<u64> {
        s.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(3).collect()
    };
    parts(a) > parts(b)
}

/// HTTPS GET with Windows' own web client (respects the system proxy).
#[cfg(windows)]
fn get(host: &str, path: &str) -> Result<String> {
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
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000);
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
        let headers = wide("Accept: application/vnd.github+json");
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
            if read == 0 || body.len() > 1 << 20 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        match status {
            200 => Ok(String::from_utf8_lossy(&body).into_owned()),
            // A private repository, or no release yet, looks like this.
            404 => bail!("no public release found"),
            other => bail!("GitHub answered {other}"),
        }
    }
}

#[cfg(not(windows))]
fn get(_host: &str, _path: &str) -> Result<String> {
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
}

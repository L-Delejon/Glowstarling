//! The settings window: the settings page in a window of its own, shown by
//! WebView2. It exists only while it is open, so it costs nothing otherwise.

use crate::icon::make_icon;
use glowstarling::system::{self, wide};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "GlowstarlingSettingsWindow";
/// The page's sidebar color, so the title bar and the page look like one surface.
const BACKGROUND: (u8, u8, u8) = (0x1f, 0x1f, 0x1f);
/// Size at 100% scaling: the window opens at this size and can't be made smaller than MIN.
const SIZE: (i32, i32) = (1180, 820);
const MIN: (i32, i32) = (520, 480);

struct Open {
    hwnd: HWND,
    webview: wry::WebView,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// A window handle, as wry wants it.
struct Handle(HWND);
impl raw_window_handle::HasWindowHandle for Handle {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let hwnd = std::num::NonZeroIsize::new(self.0 as isize).ok_or(raw_window_handle::HandleError::Unavailable)?;
        let raw = raw_window_handle::RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(hwnd));
        // SAFETY: the window outlives the web view: the web view is dropped when the window is destroyed.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

/// Shows the settings window, or brings it to the front if it is open already.
pub(crate) fn show(url: &str) -> anyhow::Result<()> {
    let open = OPEN.with(|o| o.borrow().as_ref().map(|o| o.hwnd));
    if let Some(hwnd) = open {
        unsafe {
            ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(hwnd);
        }
        return Ok(());
    }
    let hwnd = create_window()?;
    match web_view(hwnd, url) {
        Ok(webview) => {
            let _ = webview.focus();
            OPEN.with(|o| *o.borrow_mut() = Some(Open { hwnd, webview }));
            Ok(())
        }
        Err(e) => {
            unsafe { DestroyWindow(hwnd) };
            Err(e)
        }
    }
}

fn create_window() -> anyhow::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let (r, g, b) = BACKGROUND;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hIcon: make_icon(GetSystemMetrics(SM_CXICON).max(32), true),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(r as u32 | (g as u32) << 8 | (b as u32) << 16),
            ..std::mem::zeroed()
        };
        // Fails harmlessly the second time: the class is still registered.
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Glowstarling").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        anyhow::ensure!(!hwnd.is_null(), "Windows didn't create the window");

        // Dark title bar in the page's own color.
        let dark: i32 = 1;
        DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&dark as *const i32).cast(), 4);
        let caption = r as u32 | (g as u32) << 8 | (b as u32) << 16;
        DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR as u32, (&caption as *const u32).cast(), 4);

        // Centered on the screen, at the window's scaling, and never bigger than the screen.
        let scale = |v: i32| v * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let mut area = std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut windows_sys::Win32::Foundation::RECT).cast(), 0);
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let (w, h) = (scale(SIZE.0).min(aw * 95 / 100), scale(SIZE.1).min(ah * 95 / 100));
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            area.left + (aw - w) / 2,
            area.top + (ah - h) / 2,
            w,
            h,
            SWP_NOZORDER,
        );
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
        Ok(hwnd)
    }
}

fn web_view(hwnd: HWND, url: &str) -> anyhow::Result<wry::WebView> {
    // WebView2 keeps its cache next to the app, so uninstalling removes it too.
    let data = std::env::current_exe()?.with_file_name("WebView2");
    let mut context = wry::WebContext::new(Some(data));
    // Only the settings page itself shows in the window; any other link opens in the browser.
    let origin = url.split('#').next().unwrap_or(url).to_string();
    let (r, g, b) = BACKGROUND;
    let webview = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_background_color((r, g, b, 255))
        .with_navigation_handler(move |to| {
            let ours = to.starts_with(&origin);
            if !ours {
                system::open_url(&to);
            }
            ours
        })
        .with_new_window_req_handler(|to, _| {
            system::open_url(&to);
            wry::NewWindowResponse::Deny
        })
        .build(&Handle(hwnd))?;
    Ok(webview)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
            let info = lparam as *mut MINMAXINFO;
            if !info.is_null() {
                unsafe {
                    (*info).ptMinTrackSize.x = MIN.0 * dpi / 96;
                    (*info).ptMinTrackSize.y = MIN.1 * dpi / 96;
                }
            }
            0
        }
        // Keyboard focus belongs in the page, so Ctrl+K and Tab work straight away.
        WM_ACTIVATE if (wparam & 0xFFFF) as u32 != WA_INACTIVE => {
            OPEN.with(|o| {
                if let Ok(o) = o.try_borrow()
                    && let Some(o) = o.as_ref()
                {
                    let _ = o.webview.focus();
                }
            });
            0
        }
        WM_DESTROY => {
            // Closing the window ends WebView2 too, so nothing keeps running for it.
            let open = OPEN.with(|o| o.try_borrow_mut().ok().and_then(|mut o| o.take()));
            drop(open);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

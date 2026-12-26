use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use webview2_com::{
    take_pwstr, GetCookiesCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Cookie, ICoreWebView2CookieList, ICoreWebView2_2,
    },
};
use windows_core::{Interface, BOOL, PCWSTR, PWSTR};
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    NewWindowResponse, PageLoadEvent, PermissionResponse, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

use super::{
    auth_window::{AuthWindow, HostWindow},
    cache, netscape,
};
use crate::platform::logging;

pub(crate) const HOME: &str = "https://www.youtube.com/";
const BLANK: &str = "about:blank";
const PROFILE_DIRECTORY: &str = "web-session";
const COOKIE_URI: &str = "https://www.youtube.com/";

const CHROME_HTML: &str = r##"<!doctype html>
<html><head><meta charset="utf-8"><style>
:root {
  --bar-bg: #f1f3f4; --pill-bg: #ffffff; --pill-border: #dadce0; --fg: #202124;
  --muted: #5f6368; --hover: rgba(60,64,67,.1); --active: rgba(60,64,67,.18);
}
@media (prefers-color-scheme: dark) {
  :root {
    --bar-bg: #2b2b30; --pill-bg: #3c3c42; --pill-border: #54545a; --fg: #e8eaed;
    --muted: #bdc1c6; --hover: rgba(232,234,237,.1); --active: rgba(232,234,237,.18);
  }
}
* { box-sizing: border-box; }
html, body { margin: 0; height: 100%; overflow: hidden; user-select: none; }
body {
  display: flex; align-items: center; gap: 2px; padding: 0 8px;
  background: var(--bar-bg); color: var(--fg);
  font-family: "Segoe UI", system-ui, sans-serif;
  border-bottom: 1px solid rgba(0,0,0,.14);
}
button.nav {
  width: 32px; height: 32px; flex: 0 0 32px; border: 0; border-radius: 50%;
  background: transparent; color: var(--fg); display: flex; align-items: center;
  justify-content: center; cursor: pointer; padding: 0;
}
button.nav:hover:not(:disabled) { background: var(--hover); }
button.nav:active:not(:disabled) { background: var(--active); }
button.nav:disabled { opacity: .35; cursor: default; }
svg { width: 16px; height: 16px; fill: currentColor; }
.addr {
  flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px;
  height: 34px; margin-left: 6px; padding: 0 14px; border-radius: 17px;
  background: var(--pill-bg); border: 1px solid var(--pill-border); overflow: hidden;
}
.lock { flex: 0 0 14px; width: 14px; height: 14px; fill: var(--muted); }
.text {
  flex: 1; min-width: 0; display: flex; align-items: baseline; gap: 0;
  font-size: 14px; line-height: 1; white-space: nowrap; overflow: hidden;
}
.origin { flex: 0 0 auto; font-weight: 600; color: var(--fg); }
.rest { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--muted); }
</style></head><body>
<button class="nav" id="back" title="Back" disabled onclick="send('back')"><svg viewBox="0 0 24 24"><path d="M20 11H7.83l5.59-5.59L12 4l-8 8 8 8 1.41-1.41L7.83 13H20v-2z"/></svg></button>
<button class="nav" id="forward" title="Forward" disabled onclick="send('forward')"><svg viewBox="0 0 24 24"><path d="M12 4l-1.41 1.41L16.17 11H4v2h12.17l-5.58 5.59L12 20l8-8z"/></svg></button>
<button class="nav" id="reload" title="Reload" onclick="send('reload')"><svg viewBox="0 0 24 24"><path d="M17.65 6.35A7.95 7.95 0 0012 4a8 8 0 100 16 7.99 7.99 0 007.73-6h-2.08A5.99 5.99 0 0112 18a6 6 0 110-12c1.66 0 3.14.69 4.22 1.78L13 11h7V4l-2.35 2.35z"/></svg></button>
<div class="addr"><svg class="lock" id="lock" viewBox="0 0 24 24"><path d="M18 8h-1V6a5 5 0 00-10 0v2H6a2 2 0 00-2 2v10a2 2 0 002 2h12a2 2 0 002-2V10a2 2 0 00-2-2zM9 6a3 3 0 016 0v2H9V6zm9 14H6V10h12v10z"/></svg><div class="text"><span class="origin" id="origin"></span><span class="rest" id="rest"></span></div></div>
<script>
function send(action) { window.ipc.postMessage(action); }
window.feedlessSetUrl = function (value) {
  var origin = document.getElementById('origin');
  var rest = document.getElementById('rest');
  var lock = document.getElementById('lock');
  try {
    var url = new URL(value);
    origin.textContent = url.host;
    var tail = url.pathname + url.search + url.hash;
    rest.textContent = tail === '/' ? '' : tail;
    lock.style.display = url.protocol === 'https:' ? '' : 'none';
  } catch (e) {
    origin.textContent = '';
    rest.textContent = value;
    lock.style.display = 'none';
  }
  document.title = value;
};
window.feedlessSetNav = function (back, forward) {
  document.getElementById('back').disabled = !back;
  document.getElementById('forward').disabled = !forward;
};
</script>
</body></html>"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotError {
    SignInRequired,
    Invalid,
    Storage,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cookie {
    pub(crate) domain: String,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) value: String,
    pub(crate) secure: bool,
    pub(crate) http_only: bool,
    pub(crate) session: bool,
    pub(crate) expires: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChromeCommand {
    Back,
    Forward,
    Reload,
}

pub(crate) enum ViewEvent {
    Started(String),
    Loaded(String),
    Cookies(Result<Vec<Cookie>, SnapshotError>),
    Chrome(ChromeCommand),
    ToolbarReady,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn directory() -> Result<PathBuf, SnapshotError> {
    crate::platform::storage::ensure_app_data_dir()
        .map(|base| base.join(PROFILE_DIRECTORY))
        .ok_or(SnapshotError::Unavailable)
}

pub(crate) fn forget() -> std::io::Result<()> {
    let path = directory().map_err(|_| std::io::Error::other("web session directory"))?;
    for attempt in 0..20 {
        match fs::remove_dir_all(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) if attempt == 19 => {
                logging::warn(format!(
                    "web session forget failed {}",
                    logging::io_error(&error)
                ));
                return Err(error);
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
    Ok(())
}

pub(crate) fn serialize(cookies: &[Cookie], now: u64) -> Result<Vec<u8>, SnapshotError> {
    let rows: Vec<_> = cookies.iter().map(row).collect();
    netscape::serialize(&rows, netscape::Policy::snapshot(now, cache::COOKIE_LIMIT)).map_err(
        |error| match error {
            netscape::Error::Format => {
                logging::debug("web session serialize failed reason=format");
                SnapshotError::Invalid
            }
            netscape::Error::SignInRequired => {
                logging::debug("web session serialize failed reason=sign_in_required");
                SnapshotError::SignInRequired
            }
        },
    )
}

fn row(cookie: &Cookie) -> netscape::Row<'_> {
    let (domain, subdomains) = match cookie.domain.strip_prefix('.') {
        Some(domain) => (domain, true),
        None => (cookie.domain.as_str(), false),
    };
    netscape::Row {
        domain,
        subdomains,
        path: &cookie.path,
        secure: cookie.secure,
        http_only: cookie.http_only,
        expires: if cookie.session { 0 } else { cookie.expires },
        name: &cookie.name,
        value: &cookie.value,
    }
}

pub(crate) fn allowed_url(input: &str) -> bool {
    if input == BLANK {
        return true;
    }
    let Ok(url) = url::Url::parse(input) else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => url.host_str() == Some("127.0.0.1"),
        _ => false,
    }
}

pub(crate) fn is_youtube_page(input: &str) -> bool {
    let Ok(url) = url::Url::parse(input) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    host == "youtube.com" || (host.ends_with(".youtube.com") && host != "accounts.youtube.com")
}

fn profile_directory() -> Result<PathBuf, SnapshotError> {
    let path = directory()?;
    if let Err(error) = fs::create_dir_all(&path) {
        logging::error(format!(
            "web session profile failed stage=create {}",
            logging::io_error(&error)
        ));
        return Err(SnapshotError::Unavailable);
    }
    if let Err(error) = crate::platform::private::protect_directory(&path, None) {
        logging::error(format!(
            "web session profile failed stage=protect reason={}",
            error.detail()
        ));
        return Err(SnapshotError::Unavailable);
    }
    Ok(path)
}

pub(crate) struct ViewStyle {
    pub(crate) background: (u8, u8, u8),
    pub(crate) dark: bool,
}

struct ChromeState {
    url: String,
    ready: bool,
}

pub(crate) struct View {
    view: WebView,
    toolbar: Option<WebView>,
    window: Option<AuthWindow>,
    events: Receiver<ViewEvent>,
    sender: Sender<ViewEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
    chrome: RefCell<ChromeState>,
}

impl View {
    pub(crate) fn new_child(
        frame: &eframe::Frame,
        url: &str,
        style: ViewStyle,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, SnapshotError> {
        let mut context = WebContext::new(Some(profile_directory()?));
        let (sender, events) = mpsc::channel();
        let bounds = wry::Rect {
            position: LogicalPosition::new(-10000.0, -10000.0).into(),
            size: LogicalSize::new(1.0, 1.0).into(),
        };
        let view = configured(
            WebViewBuilder::new_with_web_context(&mut context),
            url,
            &style,
            sender.clone(),
            wake.clone(),
        )
        .with_bounds(bounds)
        .with_visible(false)
        .build_as_child(frame)
        .map_err(|error| {
            logging::error(format!(
                "web session view failed stage=child_build error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            SnapshotError::Unavailable
        })?;
        Ok(Self {
            view,
            toolbar: None,
            window: None,
            events,
            sender,
            wake,
            chrome: RefCell::new(ChromeState {
                url: url.to_owned(),
                ready: false,
            }),
        })
    }

    pub(crate) fn new_window(
        frame: &eframe::Frame,
        title: &str,
        url: &str,
        style: ViewStyle,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, SnapshotError> {
        let owner = frame_hwnd(frame).ok_or_else(|| {
            logging::error("web session window failed stage=owner_handle");
            SnapshotError::Unavailable
        })?;
        let window = AuthWindow::open(owner, title).ok_or(SnapshotError::Unavailable)?;
        let content: HostWindow = window.content();
        let toolbar_host: HostWindow = window.toolbar();
        if content.0.is_null() || toolbar_host.0.is_null() {
            logging::error("web session window failed stage=host_handles");
            return Err(SnapshotError::Unavailable);
        }
        let mut context = WebContext::new(Some(profile_directory()?));
        let (sender, events) = mpsc::channel();
        let view = configured(
            WebViewBuilder::new_with_web_context(&mut context),
            url,
            &style,
            sender.clone(),
            wake.clone(),
        )
        .with_visible(true)
        .build(&content)
        .map_err(|error| {
            logging::error(format!(
                "web session view failed stage=window_build error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            SnapshotError::Unavailable
        })?;
        let environment = view.environment();
        let bar = if style.dark {
            (43, 43, 48)
        } else {
            (241, 243, 244)
        };
        let ipc_sender = sender.clone();
        let ipc_wake = wake.clone();
        let toolbar = WebViewBuilder::new()
            .with_environment(environment)
            .with_html(CHROME_HTML)
            .with_theme(if style.dark {
                wry::Theme::Dark
            } else {
                wry::Theme::Light
            })
            .with_autoplay(false)
            .with_background_color((bar.0, bar.1, bar.2, 255))
            .with_navigation_handler(|url| {
                url.is_empty() || url == "about:blank" || url.starts_with("data:text/html")
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_default_context_menus(false)
            .with_browser_accelerator_keys(false)
            .with_ipc_handler(move |request| {
                let command = match request.body().as_str() {
                    "back" => Some(ChromeCommand::Back),
                    "forward" => Some(ChromeCommand::Forward),
                    "reload" => Some(ChromeCommand::Reload),
                    _ => None,
                };
                if let Some(command) = command {
                    let _ = ipc_sender.send(ViewEvent::Chrome(command));
                    ipc_wake();
                }
            })
            .build(&toolbar_host)
            .map_err(|error| {
                logging::error(format!(
                    "web session view failed stage=toolbar_build error={}",
                    logging::sanitize_untrusted(&error.to_string(), 160)
                ));
                SnapshotError::Unavailable
            })?;
        window.show();
        let _ = view.focus();
        Ok(Self {
            view,
            toolbar: Some(toolbar),
            window: Some(window),
            events,
            sender,
            wake,
            chrome: RefCell::new(ChromeState {
                url: url.to_owned(),
                ready: false,
            }),
        })
    }

    pub(crate) fn set_address(&self, url: &str) {
        if self.toolbar.is_none() {
            return;
        }
        self.chrome.borrow_mut().url = url.to_owned();
        self.push_chrome();
    }

    pub(crate) fn toolbar_ready(&self) {
        self.chrome.borrow_mut().ready = true;
        self.push_chrome();
    }

    pub(crate) fn probe_toolbar(&self) {
        let Some(toolbar) = &self.toolbar else {
            return;
        };
        if self.chrome.borrow().ready {
            return;
        }
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        if let Err(error) = toolbar.evaluate_script_with_callback(
            "typeof window.feedlessSetUrl === 'function'",
            move |result| {
                if result.trim() == "true" {
                    let _ = sender.send(ViewEvent::ToolbarReady);
                    wake();
                }
            },
        ) {
            logging::debug(format!(
                "web session toolbar failed stage=probe error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
        }
    }

    pub(crate) fn refresh_chrome(&self) {
        self.push_chrome();
    }

    pub(crate) fn command(&self, command: ChromeCommand) {
        let webview = self.view.webview();
        let result = unsafe {
            match command {
                ChromeCommand::Back => webview.GoBack(),
                ChromeCommand::Forward => webview.GoForward(),
                ChromeCommand::Reload => webview.Reload(),
            }
        };
        if let Err(error) = result {
            logging::debug(format!(
                "web session navigation failed command={command:?} error={}",
                logging::sanitize_untrusted(&error.to_string(), 120)
            ));
        }
        self.push_chrome();
    }

    fn push_chrome(&self) {
        let Some(toolbar) = &self.toolbar else {
            return;
        };
        let (url, ready) = {
            let state = self.chrome.borrow();
            (state.url.clone(), state.ready)
        };
        if !ready {
            return;
        }
        match serde_json::to_string(&url) {
            Ok(argument) => {
                if let Err(error) = toolbar.evaluate_script(&format!(
                    "window.feedlessSetUrl && window.feedlessSetUrl({argument})"
                )) {
                    logging::debug(format!(
                        "web session toolbar failed stage=set_url error={}",
                        logging::sanitize_untrusted(&error.to_string(), 120)
                    ));
                }
            }
            Err(error) => {
                logging::debug(format!(
                    "web session toolbar failed stage=encode_url {}",
                    logging::json_error(&error)
                ));
            }
        }
        let (back, forward) = self.history();
        if let Err(error) = toolbar.evaluate_script(&format!(
            "window.feedlessSetNav && window.feedlessSetNav({back}, {forward})"
        )) {
            logging::debug(format!(
                "web session toolbar failed stage=set_nav error={}",
                logging::sanitize_untrusted(&error.to_string(), 120)
            ));
        }
    }

    fn history(&self) -> (bool, bool) {
        let webview = self.view.webview();
        let mut back = BOOL::default();
        let mut forward = BOOL::default();
        unsafe {
            let _ = webview.CanGoBack(&mut back);
            let _ = webview.CanGoForward(&mut forward);
        }
        (back.as_bool(), forward.as_bool())
    }

    pub(crate) fn close_requested(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(AuthWindow::close_requested)
    }

    pub(crate) fn load(&self, url: &str) -> Result<(), SnapshotError> {
        self.view.load_url(url).map_err(|error| {
            logging::warn(format!(
                "web session load failed error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            SnapshotError::Unavailable
        })
    }

    pub(crate) fn fetch_cookies(&self) -> Result<(), SnapshotError> {
        let manager = self
            .view
            .webview()
            .cast::<ICoreWebView2_2>()
            .and_then(|webview| unsafe { webview.CookieManager() })
            .map_err(|error| {
                logging::warn(format!(
                    "web cookies failed stage=manager error={}",
                    logging::sanitize_untrusted(&error.to_string(), 120)
                ));
                SnapshotError::Unavailable
            })?;
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        let handler = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
            let cookies = cookies_from(result, list);
            let _ = sender.send(ViewEvent::Cookies(cookies));
            wake();
            Ok(())
        }));
        let uri: Vec<u16> = COOKIE_URI.encode_utf16().chain(Some(0)).collect();
        unsafe { manager.GetCookies(PCWSTR::from_raw(uri.as_ptr()), &handler) }.map_err(|error| {
            logging::warn(format!(
                "web cookies failed stage=get_cookies error={}",
                logging::sanitize_untrusted(&error.to_string(), 120)
            ));
            SnapshotError::Unavailable
        })
    }

    pub(crate) fn events(&self) -> Vec<ViewEvent> {
        self.events.try_iter().collect()
    }
}

fn frame_hwnd(frame: &eframe::Frame) -> Option<windows_sys::Win32::Foundation::HWND> {
    let handle = frame.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(window) => {
            Some(window.hwnd.get() as windows_sys::Win32::Foundation::HWND)
        }
        _ => None,
    }
}

fn configured<'a>(
    builder: WebViewBuilder<'a>,
    url: &str,
    style: &ViewStyle,
    sender: Sender<ViewEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> WebViewBuilder<'a> {
    let (r, g, b) = style.background;
    builder
        .with_url(url)
        .with_autoplay(false)
        .with_background_color((r, g, b, 255))
        .with_theme(if style.dark {
            wry::Theme::Dark
        } else {
            wry::Theme::Light
        })
        .with_navigation_handler(|url| allowed_url(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_on_page_load_handler(move |event, url| {
            let message = match event {
                PageLoadEvent::Started => ViewEvent::Started(url),
                PageLoadEvent::Finished => ViewEvent::Loaded(url),
            };
            let _ = sender.send(message);
            wake();
        })
}

fn cookies_from(
    result: windows_core::Result<()>,
    list: Option<ICoreWebView2CookieList>,
) -> Result<Vec<Cookie>, SnapshotError> {
    result.map_err(|error| {
        logging::warn(format!(
            "web cookies failed stage=result error={}",
            logging::sanitize_untrusted(&error.to_string(), 120)
        ));
        SnapshotError::Unavailable
    })?;
    let list = list.ok_or_else(|| {
        logging::warn("web cookies failed stage=list");
        SnapshotError::Unavailable
    })?;
    let mut count = 0_u32;
    unsafe { list.Count(&mut count) }.map_err(|error| {
        logging::warn(format!(
            "web cookies failed stage=count error={}",
            logging::sanitize_untrusted(&error.to_string(), 120)
        ));
        SnapshotError::Unavailable
    })?;
    let mut cookies = Vec::new();
    for index in 0..count {
        let cookie = unsafe { list.GetValueAtIndex(index) }.map_err(|error| {
            logging::warn(format!(
                "web cookies failed stage=value error={}",
                logging::sanitize_untrusted(&error.to_string(), 120)
            ));
            SnapshotError::Unavailable
        })?;
        cookies.push(cookie_data(&cookie).map_err(|reason| {
            logging::warn(format!("web cookies failed stage=cookie_data {reason}"));
            SnapshotError::Unavailable
        })?);
    }
    Ok(cookies)
}

fn cookie_data(cookie: &ICoreWebView2Cookie) -> Result<Cookie, String> {
    let error = |field: &'static str, error: windows_core::Error| {
        format!(
            "field={field} error={}",
            logging::sanitize_untrusted(&error.to_string(), 100)
        )
    };
    let name = text(|value| unsafe { cookie.Name(value) }).map_err(|e| error("name", e))?;
    let value = text(|value| unsafe { cookie.Value(value) }).map_err(|e| error("value", e))?;
    let domain = text(|value| unsafe { cookie.Domain(value) }).map_err(|e| error("domain", e))?;
    let path = text(|value| unsafe { cookie.Path(value) }).map_err(|e| error("path", e))?;
    let secure = flag(|value| unsafe { cookie.IsSecure(value) }).map_err(|e| error("secure", e))?;
    let http_only =
        flag(|value| unsafe { cookie.IsHttpOnly(value) }).map_err(|e| error("http_only", e))?;
    let session =
        flag(|value| unsafe { cookie.IsSession(value) }).map_err(|e| error("session", e))?;
    let mut expires = 0.0_f64;
    unsafe { cookie.Expires(&mut expires) }.map_err(|e| error("expires", e))?;
    let expires = if session {
        0
    } else if expires.is_finite() && expires > 0.0 {
        expires as u64
    } else {
        0
    };
    Ok(Cookie {
        domain,
        path,
        name,
        value,
        secure,
        http_only,
        session,
        expires,
    })
}

fn text(call: impl FnOnce(*mut PWSTR) -> windows_core::Result<()>) -> windows_core::Result<String> {
    let mut value = PWSTR::null();
    call(&mut value)?;
    Ok(take_pwstr(value))
}

fn flag(call: impl FnOnce(*mut BOOL) -> windows_core::Result<()>) -> windows_core::Result<bool> {
    let mut value = BOOL::default();
    call(&mut value)?;
    Ok(value.as_bool())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn cookie(domain: &str, path: &str, name: &str, value: &str) -> Cookie {
        Cookie {
            domain: domain.into(),
            path: path.into(),
            name: name.into(),
            value: value.into(),
            secure: true,
            http_only: true,
            session: false,
            expires: 0,
        }
    }

    #[test]
    fn snapshots_require_a_signed_in_youtube_session() {
        for cookie in [
            cookie(".youtube.com", "/", "SAPISID", "synthetic"),
            cookie(".youtube.com", "/", "__Secure-3PAPISID", "synthetic"),
            cookie(".youtube.com", "/", "__Secure-1PAPISID", "synthetic"),
            cookie("www.youtube.com", "/", "SAPISID", "synthetic"),
            cookie(".youtube.com", "/", "SID", "synthetic"),
        ] {
            if cookie.name == "SID" {
                assert_eq!(
                    serialize(&[cookie], NOW).unwrap_err(),
                    SnapshotError::SignInRequired
                );
                continue;
            }
            let name = cookie.name.clone();
            let bytes = serialize(&[cookie], NOW).unwrap();
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.starts_with("# Netscape HTTP Cookie File\n"));
            assert!(text.contains(&format!("\t{name}\tsynthetic\n")));
        }
        assert_eq!(
            serialize(&[cookie("youtube.com.evil.test", "/", "SAPISID", "x")], NOW),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            serialize(&[cookie(".youtube.com", "/watch", "SAPISID", "x")], NOW),
            Err(SnapshotError::SignInRequired)
        );
    }

    #[test]
    fn session_and_domain_flags_round_trip_through_netscape() {
        let mut session = cookie(".youtube.com", "/", "SAPISID", "synthetic");
        session.session = true;
        session.expires = 1800000000;
        let mut host = cookie("www.youtube.com", "/", "preference", "dark");
        host.secure = false;
        host.http_only = false;
        host.expires = 1900000000;
        let bytes = serialize(&[session, host], NOW).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n"));
        assert!(text.contains("www.youtube.com\tFALSE\t/\tFALSE\t1900000000\tpreference\tdark\n"));
    }

    #[test]
    fn navigation_is_https_or_the_local_loopback_only() {
        for allowed in [
            "https://accounts.google.com/",
            "https://www.youtube.com/",
            "https://accounts.youtube.com/accounts/SetSID",
            "http://127.0.0.1:54321/oauth2callback?code=x",
            "about:blank",
        ] {
            assert!(allowed_url(allowed), "{allowed}");
        }
        for denied in [
            "http://accounts.google.com/",
            "http://localhost:54321/oauth2callback",
            "file:///C:/secret",
            "javascript:alert(1)",
            "data:text/html,x",
            "https://",
            "",
        ] {
            assert!(!allowed_url(denied), "{denied}");
        }
    }

    #[test]
    fn youtube_pages_trigger_cookie_checks() {
        for home in [
            "https://www.youtube.com/",
            "https://www.youtube.com/?persist_gl=1",
            "https://youtube.com/",
            "https://m.youtube.com/",
        ] {
            assert!(is_youtube_page(home), "{home}");
        }
        for other in [
            "https://accounts.youtube.com/accounts/SetSID",
            "https://accounts.google.com/ServiceLogin",
            "https://www.google.com/",
            "http://127.0.0.1:54321/oauth2callback",
            "about:blank",
        ] {
            assert!(!is_youtube_page(other), "{other}");
        }
    }
}

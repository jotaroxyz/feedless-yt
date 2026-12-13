use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::cookies::netscape::{Policy, Row};

#[cfg(windows)]
pub(super) const HOST_NAME: &str = "com.feedless_yt.cookies";
#[cfg(windows)]
pub(super) const ORIGIN: &str = "chrome-extension://imoohedgfdieiookldengoegnnhabmdh/";
pub(super) const MESSAGE_LIMIT: usize = 512 * 1024;
pub(super) const DESCRIPTOR_LIMIT: usize = 4096;
pub(super) const REQUEST_LIMIT: usize = 1024;
pub(super) const COOKIE_COUNT_LIMIT: usize = 1024;
// the extension caps a snapshot at COOKIE_COUNT_LIMIT; the netscape serializer
// enforces the same bound, so the two must not drift.
const _: () = assert!(COOKIE_COUNT_LIMIT == crate::cookies::netscape::COUNT_LIMIT);
pub(super) const POLL: Duration = Duration::from_millis(50);
pub(super) const COOKIE_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(windows)]
pub(super) const SETUP_STATUS: &str = "Connector registered. Load the unpacked extension from the opened folder in your browser's extensions page, sign in to YouTube there if needed, then check the connection.";

pub(crate) type BridgeResult<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    Cancelled,
    Disconnected,
    Timeout,
    InvalidResponse,
    CookiesUnavailable,
    SignInRequired,
}

impl Failure {
    pub(crate) fn cache_fallback_allowed(self) -> bool {
        matches!(
            self,
            Self::Disconnected | Self::Timeout | Self::CookiesUnavailable
        )
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "Playback cancelled",
            Self::Disconnected => "Browser not connected. Open the browser profile with the Feedless connector, or use Connect browser to set it up.",
            Self::Timeout => "The browser connector timed out. Open its browser profile and check the connection again.",
            Self::InvalidResponse => "The browser connector returned invalid cookies. Reload the connector in the browser, then check the connection again.",
            Self::CookiesUnavailable => "Cannot read YouTube cookies from the connected browser. Check the connector's cookies permission, then check the connection again.",
            Self::SignInRequired => "You're not signed in to YouTube in that browser profile. Sign in there, then check the connection again.",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BrowserCookie {
    pub(super) domain: String,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) value: String,
    pub(super) secure: bool,
    pub(super) http_only: bool,
    pub(super) host_only: bool,
    pub(super) session: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "expiration"
    )]
    pub(super) expiration_date: Option<u64>,
}

fn expiration<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<u64>, D::Error> {
    u64::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum NativeMessage {
    Hello {
        version: u32,
    },
    Cookies {
        id: u64,
        cookies: Vec<BrowserCookie>,
    },
    Error {
        id: u64,
        code: NativeError,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NativeError {
    CookiesUnavailable,
    InvalidResponse,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum NativeRequest {
    Cookies { id: u64 },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Descriptor {
    pub(super) version: u32,
    pub(super) port: u16,
    pub(super) token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub(super) token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Reply {
    Cookies { cookies: Vec<BrowserCookie> },
    Error { code: Failure },
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// serialize a browser snapshot: `Policy::snapshot` keeps it YouTube-only,
/// signed in, and within the native message limit
pub(super) fn netscape(cookies: &[BrowserCookie], now: u64) -> BridgeResult<Vec<u8>> {
    let rows: Vec<_> = cookies
        .iter()
        .map(row)
        .collect::<Option<_>>()
        .ok_or(Failure::InvalidResponse)?;
    crate::cookies::netscape::serialize(&rows, Policy::snapshot(now, MESSAGE_LIMIT)).map_err(
        |error| match error {
            crate::cookies::netscape::Error::Format => Failure::InvalidResponse,
            crate::cookies::netscape::Error::SignInRequired => Failure::SignInRequired,
        },
    )
}

/// the JSON cookie shape rejects a session cookie with an expiry and a
/// host-only cookie with a domain attribute; the rest are Netscape rules
fn row(cookie: &BrowserCookie) -> Option<Row<'_>> {
    if cookie.session && cookie.expiration_date.is_some()
        || !cookie.session && !cookie.expiration_date.is_some_and(|expiry| expiry > 0)
        || cookie.host_only && cookie.domain.starts_with('.')
    {
        return None;
    }
    Some(Row {
        domain: cookie.domain.strip_prefix('.').unwrap_or(&cookie.domain),
        subdomains: !cookie.host_only,
        path: &cookie.path,
        secure: cookie.secure,
        http_only: cookie.http_only,
        expires: cookie.expiration_date.unwrap_or(0),
        name: &cookie.name,
        value: &cookie.value,
    })
}

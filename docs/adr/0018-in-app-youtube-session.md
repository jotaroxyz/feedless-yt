# 0018: in-app YouTube session

## Context

playback needs a signed-in YouTube web session, and the original design read it from
the user's browser through an unpacked Chromium extension and native messaging. that
required developer mode, a per-profile unpacked load, re-registration when the binary
moved, and a browser that had to be running for live snapshots. Chromium App-Bound
Encryption and profile locks also break yt-dlp's direct `--cookies-from-browser`
path, and remote debugging cannot attach to a default profile.

a WebView2 profile owned by the app can hold the session itself, and yt-dlp cannot
use OAuth access tokens. launching the full Microsoft Edge window is too heavy for a
sign-in prompt, while the earlier bare Win32 address bar looked fake. the requirement
is one Google sign-in total for feed and playback, extension-free, inside a small
popup window that presents genuine browser chrome and a live address bar.

## Decisions

- `cookies::session::View` creates a WebView2 in a protected app data directory
  (`web-session`). navigation allows only https and loopback (the OAuth redirect);
  new windows, permission requests, and downloads are denied, and the view exposes
  page-load/cookie events to the owner on the UI thread.
- visible `Login`/`Connect` sessions use a small native top-level window owned and
  centered over the main window (`auth_window.rs`): a native title bar, a toolbar
  host, and a content host sized by the window's resize handler. hidden
  `Refresh`/`Playback` sessions use a single offscreen child WebView2.
- the toolbar is its own WebView2 loaded with inline HTML/CSS via `with_html`, sharing
  the content view's environment/profile. it draws a browser-popup style bar: back,
  forward, and reload icon buttons, a lock icon, and a rounded address pill with the
  host bold and the path/query muted and ellipsized. context menus and browser
  accelerator keys are disabled on it, navigation is denied, and its buttons send
  only `back`/`forward`/`reload` IPC commands to the content view.
- the content view's `Started`/`Loaded` events update the address bar and navigation
  state through `evaluate_script` calls into the toolbar page. the bar is rendered
  outside the page, so page content cannot spoof it.
- cookies come from `ICoreWebView2CookieManager::GetCookies("https://www.youtube.com/")`;
  each cookie maps to a `netscape::Row` and serializes with `Policy::snapshot`. the
  result is the same validated format the extension produced, so extraction, the
  DPAPI cache, and status logic do not change.
- login loads the existing OAuth authorization URL (PKCE, state, loopback callback)
  in the content view on Windows, so one Google sign-in both completes OAuth and
  establishes the YouTube web session in the same profile. other platforms keep the
  system browser. while the login job is pending, the login page and the Windows
  sign-in modal expose that URL for copying, so the flow can be completed in a
  system browser when the embedded view is rejected; the URL clears when the job
  ends.
- closing the popup (X, Alt+F4) hides it and is handled as cancel on the next frame.
  the main window keeps a compact waiting modal with inline errors and `Cancel`;
  cancelling drops the view and, for `Connect`, re-probes the cache. logout drops the
  view before removing the profile directory and DPAPI cache. a failed playback
  snapshot opens `Connect` with the pending video.
- `SessionKind` selects behavior: `Login` (feeds OAuth then navigates to YouTube),
  `Connect` (popup requested by the user or by playback), `Refresh` (hidden startup
  snapshot), and `Playback` (hidden snapshot attempted only when a profile exists).
- rejected alternatives: full Microsoft Edge window with CDP cookie reads (heavy,
  not a popup), bare Win32 address bar (ugly and unconvincing), unpacked
  extension/native messaging (the original design), Chrome Web Store publication
  (cookies permission review), reading browser cookie databases directly (ABE),
  remote debugging user profiles (blocked for default profiles), and cloning a
  browser profile (fragile, locked while running).

## Consequences

- Google may reject account sign-in in an embedded webview; if that happens this
  design is unavailable and the cookie-file/named-browser paths remain the fallback
  (the manual checks in VERIFICATION.md cover this).
- the session profile and its cookie store are app data: logout must remove the
  whole directory (WebView2 child processes can keep files open briefly, so removal
  retries) and the DPAPI cache remains the offline cached path for playback.
- opening the popup creates two WebView2 views in one environment plus the WebView2
  runtime processes; hidden refreshes reuse the same profile without showing a
  window. the chrome is only as good as the HTML/CSS in session.rs, which is kept
  inline and dependency-free.

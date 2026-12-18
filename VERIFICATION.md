# manual verification

sign-off for what CI cannot run: live oauth, the in-app YouTube sign-in session, native playback, saved session, logout cleanup, discord presence. automated checks are [ci.yml](.github/workflows/ci.yml).

## prerequisites

- build: `cargo run` from source or the installed release exe. note the version shown right of the header title (`Cargo.toml` `version`).
- oauth: user-owned google desktop oauth client (`google_secret.json` beside the exe or embedded at build time), youtube data api v3 enabled, consent screen configured for the signing-in account.
- youtube session (windows): Edge WebView2 Runtime (already required for playback) and a Google account eligible to sign in to YouTube. no browser profile, extension, or developer mode is required.
- playback: `yt-dlp` beside the exe or on PATH, its supported javascript runtime, edge webview2 runtime.
- discord: user-owned app id (`discord_app_id.json` beside the exe or embedded), portal assets uploaded under the exact keys in [assets/discord/README.md](assets/discord/README.md), discord desktop client running.
- app data: `%LOCALAPPDATA%\jotaroxyz\feedless-yt` on windows, `~/.local/share/jotaroxyz/feedless-yt` on linux (`state.json`, `preferences.json`, `logs/`, the WebView2 profile `web-session\`, and the saved session `youtube-cookies.dpapi`). for first-run checks, close the app and delete `preferences.json` and `web-session\`.

## oauth sign-in (all platforms)

- `oauth-1` — start with no saved sign-in (delete the `feedless-yt`/`google-session` credential or use a fresh profile). expected: login view with `Log in with Google`; on Windows a separate small `Sign in with Google` popup opens with a browser-style toolbar (back/forward/reload, lock icon, rounded address pill) showing `accounts.google.com`, while the main window shows the waiting modal; other platforms open the system browser; approving consent returns to the feed with your avatar and name, the page reaches `youtube.com`, then the popup closes itself.
- `oauth-2` — open the profile menu, then Settings. expected: `Available channels` lists your subscriptions with selection boxes; selecting a channel and closing Settings loads its videos in the feed, and a channel you newly subscribed to on youtube appears after reopening Settings.
- `oauth-3` — cancel or deny consent. expected: error alert, login view remains, no feed, neither the waiting modal nor the sign-in popup remains, and no credential is saved. also verify closing the popup with its X button cancels the same way.
- `oauth-4` — restart the app. expected: no sign-in prompt, feed restored from `state.json`.

## youtube session (windows only)

- `cookie-1` — first run with a clean app data dir (no `web-session\`, no `youtube-cookies.dpapi`). complete the `Sign in with Google` flow in the small sign-in popup. expected: the toolbar address pill shows `accounts.google.com` with the lock icon and back/forward disabled; after the page reaches `youtube.com` the popup and waiting modal close on their own, `web-session\` and `youtube-cookies.dpapi` exist, `preferences.json` selects `ConnectedBrowser`, and Settings shows green `Connected`; play a video with no browser running.
- `cookie-2` — status and sign-in: with no valid session, click the refresh icon beside `YouTube cookies`. expected: `Checking…` then red `Not connected` with the probe failure as detail; click `Sign in to YouTube`, sign in inside the opened popup, and once `youtube.com` shows a signed-in session the popup closes and the status becomes `Connected`.
- `cookie-3` — popup from playback: delete `youtube-cookies.dpapi`, keep `ConnectedBrowser` selected, and play a video. expected: an error alert reports `Not signed in to YouTube`, the waiting modal and the sign-in popup open with the pending video, and after the signed-in snapshot is stored both close and playback starts automatically.
- `cookie-4` — cancel: in the popup from `cookie-3`, click `Cancel`, then repeat and close the sign-in popup with its X button. expected: the modal and the popup both disappear, the error alert remains, status re-probes and reflects the cache, and no file is written.
- `cookie-5` — cache-first status: with a valid `youtube-cookies.dpapi` and `web-session\` present, click the refresh icon. expected: a hidden WebView2 snapshot refreshes the cache with no visible window and the status resolves to `Connected`; with the cache valid but the hidden snapshot unable to succeed, the status still resolves to `Connection via saved session` without opening a visible window. F5 and clicking the backdrop/Escape must not dismiss the waiting modal; toolbar back/forward/reload work and the pill updates on navigation.

## native playback (windows only)

- `playback-1` — click a feed card. expected: the player page replaces the feed and media starts; title, channel row, `Want more?`, and `For you` are present; the header logo group returns to the feed.
- `playback-2` — quality: the menu button shows the default track (highest at or below the monitor short side, e.g. `1080p` on a 1080p display); open it and pick a lower track. expected: the picture softens at the same position while audio keeps playing and the button label follows; a video with one supported track hides the button.
- `playback-3` — fullscreen: click the button (`Enter fullscreen`, tooltip `Fullscreen (Alt+Enter)`). expected: the app window goes fullscreen with square stage corners and the button becomes `Exit fullscreen`; `Escape` restores the page; `Alt+Enter` toggles from the page and from the app with the button glyph in sync; with the quality menu open, the first `Escape` closes only the menu.
- `playback-4` — volume: drag the volume slider to about 30%, close the player, restart the app, play a video. expected: playback starts at 30% and `preferences.json` holds `"volume":30`; the mute toggle silences and restores; after dragging the slider, moving the pointer off the controls lets them auto-hide on idle.
- `playback-5` — progress: play at least 30 s and close the player. expected: red watched bar under that thumbnail in proportion to position/duration, the video in the `Watch history` shelf (with `Show all` beyond the visible columns), and reopening it resumes at the saved position; a video played to the end restarts at 0.

## saved session (windows only)

- `session-1` — close every browser, then play a video with `ConnectedBrowser` selected and a valid `youtube-cookies.dpapi`. expected: playback starts, Settings shows green `Connection via saved session`, the cache file's modification time is unchanged, and the session log records `Using the remembered browser session.`
- `session-2` — delete `youtube-cookies.dpapi` and `web-session\` with no browser running, then play. expected: error alert that YouTube is not signed in, the waiting modal, and a new sign-in popup on `youtube.com` for signing in.
- `session-3` — the startup refresh runs only while the source is `ConnectedBrowser` and a `web-session\` profile exists. note the `youtube-cookies.dpapi` modification time, restart the app, wait a few seconds. expected: the file is rewritten by a hidden WebView2 view without opening any window and the session log records `connected the in-app YouTube session`.

## logout cleanup (all platforms)

- `logout-1` — with a video playing, open the profile menu and click `Log out`. expected: playback closes, the login view replaces the feed, and the log records `Signed out and cleared local app data.` with no error alert.
- `logout-2` — inspect app data after logout. expected: `state.json` and `preferences.json` are gone, so watch history, watched bars, progress, channel selection, theme, volume, cookie source, and the Discord switch do not return on the next sign-in.
- `logout-3` — open Windows Credential Manager. expected: no `feedless-yt` entry for `google-session`; on linux the keyring entry is gone as well.
- `logout-4` — restart the app. expected: the app waits at the login view with defaults (locked dark-violet theme, 100% volume, default browser cookies, Discord presence off) and `preferences.json` does not reappear until a setting changes.
- `logout-5` — check app data after logout on Windows. expected: `youtube-cookies.dpapi` and `web-session\` are gone. signing in again opens the `Sign in to YouTube` popup once playback or the cookie section needs it.

## discord rich presence (windows)

- `presence-1` — with the app id present and discord running, enable the Settings `Discord Rich Presence` switch. expected: your profile shows `Exploring their feed` with a `Scrolling` state (animated dots) and the theme logo; on hover, `This user is on dark theme!` (dark theme) or `Light theme, ew.` (light theme); the switch is off by default in a fresh `preferences.json`.
- `presence-2` — open Settings. expected: the state becomes `In settings` (animated dots).
- `presence-3` — play a video. expected: a watching activity with the title as details and the channel as state, `Now watching` as large hover text, the padded theme badge as small image, and the theme hover text as small hover text.
- `presence-4` — leave the app idle for 5 minutes without touching keyboard, mouse, or window. expected: a `Sleeping` state (animated dots) with the crescent-moon small image and `Idle` small hover text; any input restores `Scrolling` within a second.
- `presence-5` — switch presence off. expected: the activity disappears from your profile within a second; with the switch on and no app id, the hint `Add discord_app_id.json beside the app to enable Discord Rich Presence.` is shown.

## platform matrix

- windows-x86_64: every section applies (the full-feature target).
- linux: run `oauth-*` and `logout-*` (minus the playback close in `logout-1`); the feed, browse, settings, and login paths only. a video click hands its watch URL to the default browser, Settings offers cookie sources instead of the in-app session, so `cookie-*`, `playback-*`, and `session-*` do not apply. discord presence carries `cfg(unix)` code but is unverified; do not sign it off.
- macOS: not claimed and not CI-verified; do not run these checks.

## results

append one block per signed-off release; one line per applicable item, ids as written above.

```
### <version> built <date>, <windows-x86_64|linux>
oauth-1 <pass|fail (reason)>
oauth-2 <pass|fail (reason)>
oauth-3 <pass|fail (reason)>
oauth-4 <pass|fail (reason)>
cookie-1 <pass|fail (reason)>
cookie-2 <pass|fail (reason)>
cookie-3 <pass|fail (reason)>
cookie-4 <pass|fail (reason)>
cookie-5 <pass|fail (reason)>
playback-1 <pass|fail (reason)>
playback-2 <pass|fail (reason)>
playback-3 <pass|fail (reason)>
playback-4 <pass|fail (reason)>
playback-5 <pass|fail (reason)>
session-1 <pass|fail (reason)>
session-2 <pass|fail (reason)>
session-3 <pass|fail (reason)>
logout-1 <pass|fail (reason)>
logout-2 <pass|fail (reason)>
logout-3 <pass|fail (reason)>
logout-4 <pass|fail (reason)>
logout-5 <pass|fail (reason)>
presence-1 <pass|fail (reason)>
presence-2 <pass|fail (reason)>
presence-3 <pass|fail (reason)>
presence-4 <pass|fail (reason)>
presence-5 <pass|fail (reason)>
```

```
### v0.1.0 built 2026-12-13, windows-x86_64 (recorded against the browser-connector checklist; those ids no longer apply)
oauth-1 pass
oauth-2 pass
oauth-3 pass
oauth-4 pass
connector-1 pass
connector-2 pass
connector-3 pass
connector-4 pass
connector-5 pass
playback-1 pass
playback-2 pass
playback-3 pass
playback-4 pass
playback-5 pass
session-1 pass
session-2 pass
session-3 pass
session-4 skip (no saved-session extraction failure occurred)
logout-1 pass
logout-2 pass
logout-3 pass
logout-4 pass
logout-5 pass
presence-1 pass
presence-2 pass
presence-3 pass
presence-4 pass
presence-5 pass
```

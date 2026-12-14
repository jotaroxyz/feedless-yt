# Feedless browser connector

requests fresh YouTube cookies from your signed-in browser before each video. the browser can stay open. Google OAuth connects the subscription feed; this connector supplies the separate YouTube web session used for playback.

## Setup on Windows

1. on first start, Feedless shows a **Connect your browser** guide; later, use **Re-connect browser** under **YouTube cookies** in Settings to reopen that guide (the refresh icon beside the heading re-checks the connection status). click **Connect browser…** there to register the current Feedless executable; this opens the extension folder and your browser's extensions page.
2. in the browser profile you use for YouTube, open `edge://extensions` (Edge), `chrome://extensions` (Chrome), or `brave://extensions` (Brave).
3. enable **Developer mode**, click **Load unpacked**, and select the opened `extension` folder containing `manifest.json` and `worker.js`. if using the repository source directly, select `browser-connector` instead.
4. the connector makes one best-effort background request to YouTube's home endpoint before its first cookie snapshot on each native connection, then reads the current profile cookies. no YouTube tab is opened, browser UI is not navigated, no video is played, and no watch/history event is created. this may initialize existing cookies but does not sign in or guarantee YouTube accepts the session. sign in to YouTube in that profile yourself if needed, then retry playback in Feedless.

keep the extension enabled in one browser profile. the connector reconnects automatically while that browser runs. after restarting the browser, connection recovery can take up to 30 seconds. cookies are requested on demand and are not saved by the extension. on each native connection, the first cookie request triggers a single invisible, best-effort GET to YouTube home with credentials included, cache disabled, redirects blocked, and a five-second abort; its body is discarded. a failed or slow request does not prevent the cookie read. this can initialize existing browser cookies, but cannot sign in or guarantee YouTube accepts the session.

Feedless keeps the validated session in a Windows current-user DPAPI-encrypted file — stored by the setup connection check, refreshed by every live playback snapshot, and silently refreshed again at startup while `Connected browser` is the selected source and Edge, Chrome, or Brave is already running (the browser is never launched for this) — for up to seven days and no longer than the cookies' own expiry, so routine playback does not need the browser open. on a cache miss or unavailable connector it requests a fresh live snapshot, and if extraction with the saved session fails it retries once with a live snapshot. cancellation never uses the cache. YouTube can revoke or reject cookies at any time, so reconnect and sign in again if playback stops working.

## Repair or remove

- after moving the Feedless executable, run **Connect browser…** again to update registration. if the browser says the native host was not found, reload the extension after setup.
- if playback asks you to sign in, sign in to YouTube in the profile containing the connector and retry. expired, revoked, ineligible, or YouTube-blocked sessions can still require user action.
- to change profiles, disable the extension in the previous profile first, then load it in the new one.
- to disconnect, remove or disable the extension. on platforms other than Windows, choose another source under **YouTube cookies** instead. Firefox can also use the existing direct extraction option there.

## Command line

`feedless-yt.exe --install-cookie-bridge` installs the bundled extension and registers the native host without opening the app. files live under `%LOCALAPPDATA%\jotaroxyz\feedless-yt\browser-connector`. registration is per user under the `NativeMessagingHosts\com.feedless_yt.cookies` entries of `HKCU\Software\Microsoft\Edge`, `HKCU\Software\Google\Chrome`, and `HKCU\Software\BraveSoftware\Brave-Browser`.

## Data flow

only `youtube.com` cookies from the selected profile's regular cookie store are requested. before the first snapshot on a native connection, Feedless makes one best-effort background request to YouTube's home endpoint to initialize existing session cookies; it opens no tab, navigates no browser UI, plays no video, and creates no watch/history event. redirects are blocked, the request aborts after five seconds, and any failure proceeds to the regular cookie read. the preflight cannot authenticate an unsigned profile or guarantee YouTube accepts its session. partitioned cookies are excluded because a Netscape cookie file cannot represent their partition. cookie values travel through native messaging and a private local connection, then into a temporary current-user-only file for yt-dlp. the file is deleted after extraction. Feedless stores the validated cookie snapshot in a separate current-user DPAPI-encrypted cache after yt-dlp extraction succeeds; the cache expires after seven days at most and obeys cookie expiry. this cache is managed by the app, not the extension. cookies are never placed in ordinary preferences, the feed cache, the player page, or logs.

this avoids Chromium database locks and external cookie decryption during extraction and may initialize existing session cookies. it cannot guarantee that YouTube accepts every session or video, replace manual sign-in for an unauthenticated profile, or remove the one-time manual unpacked-extension load.

# Feedless browser connector

requests fresh YouTube cookies from your signed-in browser before each video. the browser can stay open. Google OAuth connects the subscription feed; this connector supplies the separate YouTube web session used for playback.

## Setup on Windows

1. in Feedless Settings, choose **Connected browser** under **YouTube cookies**, then click **Connect browser…**. this registers the current Feedless executable and opens the extension folder.
2. in the browser profile you use for YouTube, open `edge://extensions` (Edge), `chrome://extensions` (Chrome), or `brave://extensions` (Brave).
3. enable **Developer mode**, click **Load unpacked**, and select the opened `extension` folder containing `manifest.json` and `worker.js`. if using the repository source directly, select `browser-connector` instead.
4. the connector makes one best-effort background request to YouTube's home endpoint before its first cookie snapshot on each native connection, then reads the current profile cookies. no YouTube tab is opened, browser UI is not navigated, no video is played, and no watch/history event is created. this may initialize existing cookies but does not sign in or guarantee YouTube accepts the session. sign in to YouTube in that profile yourself if needed, then retry playback in Feedless.

keep the extension enabled in one browser profile. the connector reconnects automatically while that browser runs. after restarting the browser, connection recovery can take up to 30 seconds. cookies are requested on demand and are not saved by the extension. on each native connection, the first cookie request triggers a single invisible, best-effort GET to YouTube home with credentials included, cache disabled, redirects blocked, and a five-second abort; its body is discarded. a failed or slow request does not prevent the cookie read. this can initialize existing browser cookies, but cannot sign in or guarantee YouTube accepts the session.

in Settings, you can optionally enable **Remember this browser session on this PC**. Feedless prefers that saved session for routine playback so loading does not wait on the browser; it stores the validated session in a Windows current-user DPAPI-encrypted file after a successful live yt-dlp extraction, for up to seven days and no longer than the cookies' own expiry, and can use it without the browser open. on a cache miss or unavailable connector it requests a fresh live snapshot, and if extraction with the saved session fails it retries once with a live snapshot. cancellation never uses the cache. use **Forget saved session** or turn the option off to delete it. the option defaults off. YouTube can revoke or reject cookies at any time, so reconnect and sign in again if playback stops working.

## Repair or remove

- after moving the Feedless executable, run **Connect browser…** again to update registration. if the browser says the native host was not found, reload the extension after setup.
- if playback asks you to sign in, sign in to YouTube in the profile containing the connector and retry. expired, revoked, ineligible, or YouTube-blocked sessions can still require user action.
- to change profiles, disable the extension in the previous profile first, then load it in the new one.
- to disconnect, remove or disable the extension. choose **None** or **Cookies file** in Feedless to use another authentication method. Firefox can also use the existing direct extraction option.

## Command line

`feedless-yt.exe --install-cookie-bridge` installs the bundled extension and registers the native host without opening the app. files live under `%LOCALAPPDATA%\Feedless\FeedlessYt\data\browser-connector`. registration is per user under the Edge and Chrome `NativeMessagingHosts\com.feedless_yt.cookies` registry entries; Brave uses Chrome's entry.

## Data flow

only `youtube.com` cookies from the selected profile's regular cookie store are requested. before the first snapshot on a native connection, Feedless makes one best-effort background request to YouTube's home endpoint to initialize existing session cookies; it opens no tab, navigates no browser UI, plays no video, and creates no watch/history event. redirects are blocked, the request aborts after five seconds, and any failure proceeds to the regular cookie read. the preflight cannot authenticate an unsigned profile or guarantee YouTube accepts its session. partitioned cookies are excluded because a Netscape cookie file cannot represent their partition. cookie values travel through native messaging and a private local connection, then into a temporary current-user-only file for yt-dlp. the file is deleted after extraction. when the user opts in, Feedless stores the validated cookie snapshot in a separate current-user DPAPI-encrypted cache after yt-dlp extraction succeeds; the cache expires after seven days at most and obeys cookie expiry. this cache is managed by the app, not the extension. cookies are never placed in ordinary preferences, the feed cache, the player page, or logs.

this avoids Chromium database locks and external cookie decryption during extraction and may initialize existing session cookies. it cannot guarantee that YouTube accepts every session or video, replace manual sign-in for an unauthenticated profile, or remove the one-time manual unpacked-extension load.

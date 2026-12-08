# Feedless browser connector

requests fresh YouTube cookies from your signed-in browser before each video. the browser can stay open. Google OAuth connects the subscription feed; this connector supplies the separate YouTube web session used for playback.

## Setup on Windows

1. in Feedless Settings, choose **Connected browser** under **YouTube cookies**, then click **Connect browser…**. this registers the current Feedless executable and opens the extension folder.
2. in the browser profile you use for YouTube, open `edge://extensions` (Edge), `chrome://extensions` (Chrome), or `brave://extensions` (Brave).
3. enable **Developer mode**, click **Load unpacked**, and select the opened `extension` folder containing `manifest.json` and `worker.js`. if using the repository source directly, select `browser-connector` instead.
4. accept the YouTube cookie permission, sign in at `https://www.youtube.com` in that profile, and retry playback in Feedless.

keep the extension enabled in one browser profile. the connector reconnects automatically while that browser runs. after restarting the browser, connection recovery can take up to 30 seconds. cookies are requested on demand and are not saved by the extension.

## Repair or remove

- after moving the Feedless executable, run **Connect browser…** again to update registration. if the browser says the native host was not found, reload the extension after setup.
- if playback asks you to sign in, sign in to YouTube in the profile containing the connector and retry. expired, revoked, ineligible, or YouTube-blocked sessions can still require user action.
- to change profiles, disable the extension in the previous profile first, then load it in the new one.
- to disconnect, remove or disable the extension. choose **None** or **Cookies file** in Feedless to use another authentication method. Firefox can also use the existing direct extraction option.

## Command line

`feedless-yt.exe --install-cookie-bridge` installs the bundled extension and registers the native host without opening the app. files live under `%LOCALAPPDATA%\Feedless\FeedlessYt\data\browser-connector`. registration is per user under the Edge and Chrome `NativeMessagingHosts\com.feedless_yt.cookies` registry entries; Brave uses Chrome's entry.

## Data flow

only `youtube.com` cookies from the selected profile's regular cookie store are requested. partitioned cookies are excluded because a Netscape cookie file cannot represent their partition. cookie values travel through native messaging and a private local connection, then into a temporary current-user-only file for yt-dlp. the file is deleted after extraction. cookies are never placed in the feed cache, preferences, player page, or logs.

this removes Chromium database locks and external cookie decryption from playback authentication. it cannot guarantee that YouTube accepts every session or video.

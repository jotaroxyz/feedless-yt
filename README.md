# FeedlessYT

[![Downloads](https://img.shields.io/github/downloads/jotaroxyz/feedless-yt/total?style=for-the-badge&logo=github&logoColor=white)](https://github.com/jotaroxyz/feedless-yt/releases/latest)
[![Release](https://img.shields.io/github/v/release/jotaroxyz/feedless-yt?style=for-the-badge&logo=github&logoColor=white)](https://github.com/jotaroxyz/feedless-yt/releases/latest)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-support-FF5E5B?logo=kofi&logoColor=white&style=for-the-badge)](https://ko-fi.com/jotaroxyz)

FeedlessYT gives you a desktop YouTube feed built from the subscriptions you pick. No Shorts, live streams, or algorithmic recommendations.

> **Google sign-in notice:** FeedlessYT is still awaiting verification through Google’s Auth Platform. Until that review is complete, Google may flag the app as “dangerous” when you sign in. To use FeedlessYT in the meantime, click through that warning and sign in as usual. Thank you for your understanding!

## Get started

1. **[Download for Windows x64](https://github.com/jotaroxyz/feedless-yt/releases/latest).** Run `FeedlessSetup-<version>.exe`. No administrator rights are needed.
2. Open FeedlessYT and click **Log in with Google**. On Windows, one sign-in connects both your subscriptions and the in-app player.
3. Open **Settings** from your profile and click channels under **Available channels** to add them to your feed.

Windows needs the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) and [`yt-dlp`](https://github.com/yt-dlp/yt-dlp#installation) for in-app playback. Put `yt-dlp.exe` next to `feedless-yt.exe` in `%LOCALAPPDATA%\jotaroxyz\feedless-yt`, or add it to your `PATH`. If playback asks for a JavaScript runtime, see [yt-dlp’s setup guide](https://github.com/yt-dlp/yt-dlp/wiki/EJS).

**Linux:** [Build from source](#build-from-source). The feed and Settings work, but videos open in your default browser. **macOS** isn’t supported.

## A look at the app

All screenshots show demo data.

### Feed

Sort by newest, oldest, or most viewed. Filter by channel or upload date, or jump back into a video from watch history.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/app_dark1.png">
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/app_light1.png">
  <img src=".github/assets/app_dark1.png" alt="FeedlessYT feed with watch history, sorting and filters, and a grid of videos">
</picture>

<details>
<summary>Windows player</summary>

Pick the video quality, audio track, subtitles, and playback speed. Unfinished videos resume where you left off.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/player_dark1.png">
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/player_light1.png">
  <img src=".github/assets/player_dark1.png" alt="FeedlessYT player with playback controls and more videos from the selected channels">
</picture>

</details>

<details>
<summary>Settings</summary>

Choose which subscriptions appear in your feed and change the theme. You can also enable a reminder to stop watching or set up [Discord Rich Presence](assets/discord/README.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/settings_dark1.png">
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/settings_light1.png">
  <img src=".github/assets/settings_dark1.png" alt="FeedlessYT Settings with selected and available channels, theme swatches, and optional features">
</picture>

</details>

### Theme gallery

Expand a color to compare its dark and light versions.

<details>
<summary>Violet</summary>

| Dark | Light |
| --- | --- |
| ![Dark violet feed](.github/assets/app_dark1.png) | ![Light violet feed](.github/assets/app_light1.png) |
| [Player](.github/assets/player_dark1.png) · [Settings](.github/assets/settings_dark1.png) | [Player](.github/assets/player_light1.png) · [Settings](.github/assets/settings_light1.png) |

</details>

<details>
<summary>Blue</summary>

| Dark | Light |
| --- | --- |
| ![Dark blue feed](.github/assets/app_dark2.png) | ![Light blue feed](.github/assets/app_light2.png) |
| [Player](.github/assets/player_dark2.png) · [Settings](.github/assets/settings_dark2.png) | [Player](.github/assets/player_light2.png) · [Settings](.github/assets/settings_light2.png) |

</details>

<details>
<summary>Teal</summary>

| Dark | Light |
| --- | --- |
| ![Dark teal feed](.github/assets/app_dark3.png) | ![Light teal feed](.github/assets/app_light3.png) |
| [Player](.github/assets/player_dark3.png) · [Settings](.github/assets/settings_dark3.png) | [Player](.github/assets/player_light3.png) · [Settings](.github/assets/settings_light3.png) |

</details>

<details>
<summary>Amber</summary>

| Dark | Light |
| --- | --- |
| ![Dark amber feed](.github/assets/app_dark4.png) | ![Light amber feed](.github/assets/app_light4.png) |
| [Player](.github/assets/player_dark4.png) · [Settings](.github/assets/settings_dark4.png) | [Player](.github/assets/player_light4.png) · [Settings](.github/assets/settings_light4.png) |

</details>

<details>
<summary>Rose</summary>

| Dark | Light |
| --- | --- |
| ![Dark rose feed](.github/assets/app_dark5.png) | ![Light rose feed](.github/assets/app_light5.png) |
| [Player](.github/assets/player_dark5.png) · [Settings](.github/assets/settings_dark5.png) | [Player](.github/assets/player_light5.png) · [Settings](.github/assets/settings_light5.png) |

</details>

## Updates and local data

- **Update:** If you used the Windows installer, accept the in-app update prompt to install the new version without losing your settings or watch history.
- **Clear watch history:** Use **Clear history** on the feed or the full watch history page. This also clears resume progress.
- **Log out:** Clears saved app state, preferences, and your sign-in session. Session logs stay on disk.
- **Uninstall on Windows:** Removes FeedlessYT and its local data, including logs and the saved sign-in session.

App data lives in `%LOCALAPPDATA%\jotaroxyz\feedless-yt` on Windows and `${XDG_DATA_HOME:-$HOME/.local/share}/jotaroxyz/feedless-yt` on Linux.

## Build from source

Use stable Rust. On Debian or Ubuntu, install `libgtk-3-dev` and `libxkbcommon-dev`.

Official Windows releases include Google OAuth configuration. For a source build, create a **Desktop app** OAuth client in [Google Cloud](https://console.cloud.google.com/), enable the YouTube Data API v3, and configure the consent screen. Copy [`.env.example`](.env.example) to `.env` and set `FEEDLESS_GOOGLE_CLIENT_ID` and `FEEDLESS_GOOGLE_CLIENT_SECRET`. Then run:

```sh
cargo run
```

You can also put the downloaded Desktop OAuth client JSON beside the executable as `google_secret.json`. It overrides the embedded credentials; an invalid file reports an error instead of falling back. Keep `.env` and `google_secret.json` out of git.

To build with the Windows release toolchain, put MinGW-w64 (`x86_64-w64-mingw32-gcc` and `windres`) on `PATH`:

```sh
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release --locked
```

For that build, put the x64 `WebView2Loader.dll` from the build output beside `feedless-yt.exe`.

## Development

```sh
cargo fmt --check
cargo test --locked
node --test src/playback/player.test.cjs
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

See the [contributor guide](AGENTS.md) for CI, release, and manual verification details, and the [architecture decisions](docs/adr/README.md) for design notes.

## License

[GPL-3.0-only](LICENSE); see [NOTICE.md](NOTICE.md) for the copyright, license, and training notice. Bundled fonts have [separate licenses](assets/fonts/README.md).

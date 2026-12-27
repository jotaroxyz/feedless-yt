# FeedlessYT

[![Downloads](https://img.shields.io/github/downloads/jotaroxyz/feedless-yt/total?style=for-the-badge&logo=github)](https://github.com/jotaroxyz/feedless-yt/releases/latest)
[![Release](https://img.shields.io/github/v/release/jotaroxyz/feedless-yt?style=for-the-badge&logo=github)](https://github.com/jotaroxyz/feedless-yt/releases/latest)

a native desktop YouTube feed for selected subscribed channels. it shows recent
videos from the channels you choose, with no recommendation algorithm, and plays
them in-app on Windows.

## features

- videos-only feed from selected subscribed channels (shorts and live streams are
  excluded at the source), with view counts and upload age on cards
- feed sorting (newest, oldest, most viewed), per-feed channel filtering, and
  upload-date range filters with a custom date slider
- subscription picker in Settings, loaded from your signed-in YouTube account
- watch history (last 20 videos) with per-video resume progress, a Clear history action, and pruning when a selected channel is removed
- ten themes: five dark and five light
- native player on Windows with quality and audio-track selection (original track by default), subtitles (manual, auto-generated, and auto-translated), playback speed, volume persistence, fullscreen, custom controls, and inline playback progress
- one Google sign-in covers both the feed and the YouTube playback session: on
  Windows it opens a small in-app WebView2 sign-in popup with a live address bar;
  on Linux it opens the system browser, and videos open in the default browser
- optional Discord Rich Presence (off by default)
- optional usage time limit with a reminder to turn off the app
- local-first app data; state files and logs never contain credentials or cookies

## platform support

| platform | status | playback |
| --- | --- | --- |
| Windows x64 | full support | in-app player (requires `yt-dlp` and WebView2) |
| Linux x64 | feed, browse, Settings, login/logout (build from source) | opens the video's watch URL in the default browser; no in-app player or saved playback session |
| macOS | not supported | n/a |

Discord presence carries `cfg(unix)` IPC code for Linux but has not been verified
there.

## requirements

- a Google desktop OAuth client. official release binaries embed one; source builds
  need your own (see [configuration](#configuration)). the client needs the YouTube
  Data API v3 enabled and a consent screen configured.
- Windows: Edge WebView2 Runtime, `yt-dlp` beside the executable or on `PATH`, and a
  JavaScript runtime supported by `yt-dlp` when extraction needs one.
- Linux: an X11 or Wayland session with OpenGL/EGL and `libxkbcommon`.

## install

### Windows

download `FeedlessSetup-<version>.exe` from the GitHub releases page. it installs
per user to `%LOCALAPPDATA%\jotaroxyz\feedless-yt` and offers Start and optional
desktop shortcuts; no administrator rights are needed. uninstalling removes the
installed files, app data (including logs, caches, and the WebView2 profile), and
the saved Windows credential, leaving the `%LOCALAPPDATA%\jotaroxyz` vendor folder
intact.

### Linux

there is no prebuilt Linux package yet; build from source.

## configuration

config files live beside the executable and override values embedded at build time:

- `google_secret.json` — Google desktop OAuth client:
  ```json
  {
    "installed": {
      "client_id": "YOUR_CLIENT_ID.apps.googleusercontent.com",
      "client_secret": "YOUR_CLIENT_SECRET"
    }
  }
  ```
- `discord_app_id.json` — Discord application id for Rich Presence, accepted as
  `{"client_id": "..."}`, `{"app_id": "..."}`, or a bare JSON string of 17–20
  digits. the portal assets are described in
  [assets/discord/README.md](assets/discord/README.md).

a present but invalid runtime file is reported as an error; missing files fall back
to the build-time values.

## build from source

requires stable Rust. on Linux, install the eframe prerequisites (for example
`sudo apt-get install libgtk-3-dev libxkbcommon-dev`).

```sh
cp .env.example .env   # fill in FEEDLESS_GOOGLE_CLIENT_ID/SECRET and optional FEEDLESS_DISCORD_APP_ID
cargo run
```

build-time values come from environment variables or the package-root `.env`;
`build.rs` embeds them into the binary. Windows release builds use the
`x86_64-pc-windows-gnu` host toolchain:

```sh
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release --locked
```

the GNU toolchain needs MinGW-w64 (`x86_64-w64-mingw32-gcc` and `windres`) on
`PATH`.

## app data

- Windows: `%LOCALAPPDATA%\jotaroxyz\feedless-yt`
- Linux: `~/.local/share/jotaroxyz/feedless-yt` (or `$XDG_DATA_HOME`)

`state.json` holds watch history and progress, `preferences.json` holds theme,
volume, cookie source, the Discord switch, and the usage time limit, and `logs/` holds
seven days of session logs restricted to the current user. credentials live in Windows Credential
Manager; Windows playback cookies additionally live in a DPAPI-protected cache and
the app-owned WebView2 profile. logging out clears saved state, preferences, the
remembered session/profile, and credentials, but leaves logs in place; uninstalling
removes the complete app-data directory and saved credentials, leaving only the
`jotaroxyz` vendor folder.

## development

```sh
cargo fmt --check
node --test src/playback/player.test.cjs
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

CI runs these on `windows-latest` (with the `x86_64-pc-windows-gnu` release build)
plus `cargo check` on `ubuntu-latest`. live OAuth, the in-app YouTube session,
native playback, logout cleanup, and Discord presence are manual checks against the
local, gitignored `VERIFICATION.md`; sign each release off there.

### releases

update the version in `Cargo.toml`, commit, then push a matching `v<version>` tag.
the release workflow validates the tag and required secrets
(`GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, `DISCORD_APP_ID`, `RELEASE_TOKEN`),
builds the Windows installer, and publishes `FeedlessSetup-<version>.exe` with a
changelog generated from the commits since the previous tag. `RELEASE_TOKEN` is a
PAT owned by `jotaroxyz` with Contents: Read and write so the release is authored by
`jotaroxyz`. `workflow_dispatch` builds and uploads the staged files as artifacts
without publishing.

## documentation

- [docs/adr/README.md](docs/adr/README.md): architectural decision records
- [assets/README.md](assets/README.md): logo sources and regeneration
- `AGENTS.md` files: contributor contracts per directory

## license

licensed under GPL-3.0-only. copyright (c) 2026 jotaroxyz; see [LICENSE](LICENSE).
bundled fonts keep their own licenses in [assets/fonts](assets/fonts/README.md).

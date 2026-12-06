# feedless-yt

## purpose

native rust desktop app for a focused youtube feed. it uses google desktop oauth, lets the user choose subscribed channels, and shows selected uploads newest first.

## current status

- repository initialized on `main`
- native UI, OAuth callback, subscription selection, RSS feed refresh, secure credential storage, and logout are implemented
- live google oauth requires a user-owned desktop oauth client json and youtube data api v3 enabled
- the grid plays videos in an in-app Windows WebView2 child window; other platforms open YouTube in the system browser
- the top-right circular profile photo/initials open Settings and Log out; F5 refreshes only the feed, including while the player has focus
- no credentials or gathered account data are committed

## development

- toolchain: stable rust, tested target `x86_64-pc-windows-gnu`
- run with `cargo run`, or build with `cargo build --release --locked`
- checks: `cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo build --release --locked`
- place a user-owned google desktop oauth client json at `google_secret.json` beside the executable; debug builds fall back to the package root only when that file is missing
- enable YouTube Data API v3 for that Google Cloud project and configure the OAuth consent screen before live testing
- Windows playback requires the Microsoft Edge WebView2 Runtime; Google OAuth always uses the external browser
- Windows GNU distributions also need `WebView2Loader.dll` beside the executable; copy the matching architecture from the `webview2-com-sys` build output
- keep oauth client secrets, access tokens, and refresh tokens out of the repository

## architecture

- native `eframe`/`egui` desktop UI
- background threads handle OAuth, token refresh, logout, and YouTube API calls so the UI stays responsive
- google refresh credentials belong in the Windows credential store
- app preferences and cached subscriptions/profile/feed are written atomically without credentials
- the RSS feed uses public YouTube Atom channel feeds for the latest 15 uploads per selected channel; OAuth is used for subscription import and optional video metadata
- failed RSS channels are reported without discarding successful channels; an all-channel failure keeps the previous feed
- optional metadata work is serialized across feeds and cancelled between requests when superseded
- profile photos and visible video thumbnails download/decode on a bounded background worker with timeouts; failures use initials/placeholders and images stay in memory
- equal-size video cards use 16:9 images, two-line titles, and one-line channel names
- Windows playback uses Wry 0.58.2 with logical child bounds below the header; opening the profile popup hides the player, and Settings/logout tear it down

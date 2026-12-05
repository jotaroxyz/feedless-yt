# feedless-yt

## purpose

native rust desktop app for a focused youtube feed. it uses google desktop oauth, lets the user choose subscribed channels, and shows selected uploads newest first.

## current status

- repository initialized on `main`
- native UI, OAuth callback, subscription selection, feed pagination, secure credential storage, and logout are implemented
- live google oauth requires a user-owned desktop oauth client json and youtube data api v3 enabled
- the grid opens videos in the system browser using YouTube watch URLs
- no credentials or gathered account data are committed

## development

- toolchain: stable rust, tested target `x86_64-pc-windows-gnu`
- run with `cargo run`, or build with `cargo build --release --locked`
- checks: `cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo build --release --locked`
- on first launch, replace the visible OAuth JSON placeholder with a Google Desktop OAuth client JSON
- enable YouTube Data API v3 for that Google Cloud project and configure the OAuth consent screen before live testing
- keep oauth client secrets, access tokens, and refresh tokens out of the repository

## architecture

- native `eframe`/`egui` desktop UI
- background threads handle OAuth, token refresh, logout, and YouTube API calls so the UI stays responsive
- google refresh credentials belong in the Windows credential store
- app preferences contain only selected channel ids and are written atomically
- the feed uses YouTube Data API v3 subscriptions, channel upload playlists, and playlist items
- video cards use metadata placeholders and open the selected video in the system browser

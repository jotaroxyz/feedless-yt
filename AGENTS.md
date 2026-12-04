# feedless-yt

## purpose

native rust desktop app for a focused youtube feed. it uses google desktop oauth, lets the user choose subscribed channels, and shows selected uploads newest first.

## current status

- repository initialized on `main`
- repository bootstrap is complete. feature implementation is in the next batch
- live google oauth requires a user-owned desktop oauth client json and youtube data api v3 enabled
- thumbnails are represented by YouTube metadata and the current grid opens videos in the system browser

## development

- toolchain: stable rust, tested target `x86_64-pc-windows-gnu`
- checks: `cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo build --release --locked`
- keep oauth client secrets, access tokens, and refresh tokens out of the repository

## architecture

- native `eframe`/`egui` desktop UI
- a serial worker handles network, credential, filesystem, and thumbnail work away from the UI thread
- google refresh credentials belong in the Windows credential store
- app preferences contain only selected channel ids and are written atomically
- the feed uses YouTube Data API v3 subscriptions, channel upload playlists, and playlist items

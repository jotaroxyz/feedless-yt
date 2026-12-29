
# DOX framework

- DOX is highly performant AGENTS.md hierarchy installed here
- Agent must follow DOX instructions across any edits

## Core Contract

- AGENTS.md files are binding work contracts for their subtrees
- Work products, source materials, instructions, records, assets, and durable docs must stay understandable from the nearest applicable AGENTS.md plus every parent AGENTS.md above it

## Read Before Editing

1. Read the root AGENTS.md
2. Identify every file or folder you expect to touch
3. Walk from the repository root to each target path
4. Read every AGENTS.md found along each route
5. If a parent AGENTS.md lists a child AGENTS.md whose scope contains the path, read that child and continue from there
6. Use the nearest AGENTS.md as the local contract and parent docs for repo-wide rules
7. If docs conflict, the closer doc controls local work details, but no child doc may weaken DOX

Do not rely on memory. Re-read the applicable DOX chain in the current session before editing.

## Update After Editing

Every meaningful change requires a DOX pass before the task is done.

Update the closest owning AGENTS.md when a change affects:

- purpose, scope, ownership, or responsibilities
- durable structure, contracts, workflows, or operating rules
- required inputs, outputs, permissions, constraints, side effects, or artifacts
- user preferences about behavior, communication, process, organization, or quality
- AGENTS.md creation, deletion, move, rename, or index contents

Update parent docs when parent-level structure, ownership, workflow, or child index changes. Update child docs when parent changes alter local rules. Remove stale or contradictory text immediately. Small edits that do not change behavior or contracts may leave docs unchanged, but the DOX pass still must happen.

## Hierarchy

- Root AGENTS.md is the DOX rail: project-wide instructions, global preferences, durable workflow rules, and the top-level Child DOX Index
- Child AGENTS.md files own domain-specific instructions and their own Child DOX Index
- Each parent explains what its direct children cover and what stays owned by the parent
- The closer a doc is to the work, the more specific and practical it must be

## Child Doc Shape

- Create a child AGENTS.md when a folder becomes a durable boundary with its own purpose, rules, responsibilities, workflow, materials, or quality standards
- Work Guidance must reflect the current standards of the project or user instructions; if there are no specific standards or instructions yet, leave it empty
- Verification must reflect an existing check; if no verification framework exists yet, leave it empty and update it when one exists

Default section order:
- Purpose
- Ownership
- Local Contracts
- Work Guidance
- Verification
- Child DOX Index

## Style

- Keep docs concise, current, and operational
- Document stable contracts, not diary entries
- Put broad rules in parent docs and concrete details in child docs
- Prefer direct bullets with explicit names
- Do not duplicate rules across many files unless each scope needs a local version
- Delete stale notes instead of explaining history
- Trim obvious statements, repeated rules, misplaced detail, and warnings for risks that no longer exist

## Closeout

1. Re-check changed paths against the DOX chain
2. Update nearest owning docs and any affected parents or children
3. Refresh every affected Child DOX Index
4. Remove stale or contradictory text
5. Run existing verification when relevant
6. Report any docs intentionally left unchanged and why

## User Preferences

When the user requests a durable behavior change, record it here or in the relevant child AGENTS.md

- keep the README a quick app walkthrough: installation and first use before demo screenshots; build, development, and license details at the end.

## Project Guidance

- native Rust `eframe`/`egui` desktop YouTube feed for selected subscribed channels; runtime contracts belong to [src/AGENTS.md](src/AGENTS.md).
- root owns `Cargo.toml`, `Cargo.lock`, `build.rs`, `.gitignore`, `README.md`, `LICENSE`, `NOTICE.md`, `.github/workflows/`, and local, gitignored `VERIFICATION.md`; `NOTICE.md` records the copyright and GPL-3.0-only notice plus the author's machine-learning training preference without modifying `LICENSE`; original logo sources (`logo*.svg`) and raster regeneration belong to [assets/AGENTS.md](assets/AGENTS.md); README screenshots belong to [.github/assets/AGENTS.md](.github/assets/AGENTS.md).
- use stable Rust; the current tested target is `x86_64-pc-windows-gnu`. start with `cargo run`.
- repository checks: `cargo fmt --check`, `cargo test --locked`, `node --test src/playback/player.test.cjs`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --release --locked`; [.github/workflows/ci.yml](.github/workflows/ci.yml) runs them on `windows-latest` (plus the `x86_64-pc-windows-gnu` host-toolchain release build) plus `cargo check` on `ubuntu-latest` for every push and pull request.
- [.github/workflows/release.yml](.github/workflows/release.yml) validates required secrets and (on tags) that the `v*` tag matches the `Cargo.toml` version, builds the Windows GNU host-toolchain exe/`WebView2Loader.dll`/installer, publishes only the `FeedlessSetup-<version>.exe` setup installer on tags, and uploads the staged files as workflow artifacts; `workflow_dispatch` never publishes; the tag path can post a release announcement to Discord via the optional `DISCORD_RELEASE_HOOK` and `DISCORD_ROLE_ID` secrets. `RELEASE_TOKEN` is a required PAT owned by `jotaroxyz` with Contents: Read and write, used for release publishing so releases are authored by `jotaroxyz` instead of `github-actions[bot]`; release notes are generated from `git log` since the previous tag with a compare link.
- [.github/workflows/push.yml](.github/workflows/push.yml) posts every commit in a branch push to Discord (tags stay owned by the release workflow) via the optional `DISCORD_COMMIT_HOOK` secret; it uses `GITHUB_TOKEN` (contents: read) to fetch the full pushed range from the GitHub API and splits long commit lists across messages. without the secret it skips the notification.
- live OAuth, the in-app YouTube sign-in session, native playback, the saved session, logout cleanup, Discord presence, the usage time limit, and the installed-Windows self-updater are manual: sign each release off against the local, gitignored `VERIFICATION.md` and record the result there.
- never commit credentials, OAuth configuration, or account data; use synthetic fixtures.
- live OAuth requires a user-owned Google desktop OAuth client, enabled YouTube Data API v3, and consent configuration.
- secrets are embedded at build time by `build.rs` from `FEEDLESS_GOOGLE_CLIENT_ID`/`FEEDLESS_GOOGLE_CLIENT_SECRET`/`FEEDLESS_DISCORD_APP_ID` (process env wins, else package-root `.env`; see `.env.example`); runtime JSON beside the exe (`google_secret.json`/`discord_app_id.json`) overrides embedded values and stays authoritative when present-but-invalid. never commit `.env` or real ids. the release workflow passes GitHub secrets as `FEEDLESS_*` env to the release build; no `.env` file is written in CI.
- native playback exposes every audio language with the original track first, manual and auto-generated/auto-translated subtitles, and 0.5x–2x playback speed; track/subtitle selection and proxy rules live in [docs/adr/0005](docs/adr/0005-media-tracks-and-proxy.md).
- watch history has a Clear history action on the feed shelf and full page; removing a selected channel in Settings prunes that channel's history and progress.
- the feed toolbar sorts (newest, oldest, most viewed), excludes favorite channels, and filters by upload date (rolling day/week/month presets, previous UTC calendar year, plus custom date slider) over the cached `For you` grid only; feed cards show view counts and upload age, with RSS statistics parsed before optional metadata enrichment. options are transient workspace state and channel exclusions prune with Settings selection. see [src/AGENTS.md](src/AGENTS.md) and [ADR 0020](docs/adr/0020-feed-sorting-and-filters.md).
- the usage time limit is opt-in in Settings (default 30 minutes, clamped 5–1440): it counts app-open wall time per launch and opens a blocking reminder to turn off the app; behavior lives in [docs/adr/0019](docs/adr/0019-usage-time-limit.md).
- Discord Rich Presence is opt-in (Settings switch, off by default) and needs a user-owned Discord application: `discord_app_id.json` beside the executable (mirrors `google_secret.json`; gitignored, never commit a real id) and the portal assets in [assets/discord/README.md](assets/discord/README.md) uploaded under exact keys. live presence needs the Discord desktop client running.
- the in-app self-updater applies only to installed Windows copies: after normal app exit it runs the same Inno installer over the existing install without uninstalling (preserving user data and existing shortcuts) and relaunches the app on success; mode details belong to [installer/AGENTS.md](installer/AGENTS.md).
- native Windows playback requires `yt-dlp` beside the executable or on PATH, its supported JavaScript runtime when extraction needs one, Edge WebView2 Runtime, and (GNU distributions) architecture-matched `WebView2Loader.dll` beside the executable. one Google sign-in in the app's small WebView2 sign-in window (browser-style toolbar with a live address bar and a WebView2 content view) authorizes both the subscription feed and the YouTube playback cookies; the profile, cookie snapshot, DPAPI saved session, and recovery rules belong to [src/AGENTS.md](src/AGENTS.md) and [ADR 0006](docs/adr/0006-remembered-cookie-session.md)/[ADR 0018](docs/adr/0018-in-app-youtube-session.md), and OAuth access tokens never supply playback cookies.
- [build.rs](build.rs) compiles `assets/icon.rc` only on Windows and `include!`s [src/platform/app_id.rs](src/platform/app_id.rs) so the build script and runtime share one Discord app-id validator (`rerun-if-changed` covers the included file).
- [docs/adr/](docs/adr/README.md) owns durable architectural decisions; [tests/comment_budget.rs](tests/comment_budget.rs) with [tests/comment-budget.txt](tests/comment-budget.txt) owns the comment ratchet. code carries no explanatory comments: rationale belongs in an ADR, rules in the nearest AGENTS.md. only `// SAFETY:` comments are exempt. budgets never grow; after deleting comments run `UPDATE_COMMENT_BUDGET=1 cargo test --locked comment_budget`.

## Platform Support

- Windows is the full-feature target: native player, app-owned WebView2 sign-in session, DPAPI saved session, Discord presence. CI checks the stable host target on `windows-latest`; the release build uses `x86_64-pc-windows-gnu`.
- linux compiles and runs the feed, browse, settings, login, and OAuth paths; opening a video hands its watch URL to the default browser, so there is no native player, no in-app YouTube session (`ConnectedBrowser` is not offered), and no saved session. Discord presence carries `cfg(unix)` IPC code but is unverified there.
- macOS is not claimed and not CI-verified.

## Child DOX Index

- [src/AGENTS.md](src/AGENTS.md): runtime contracts and application coordination.
- [assets/AGENTS.md](assets/AGENTS.md): visual assets and delegated font assets.
- [.github/assets/AGENTS.md](.github/assets/AGENTS.md): README demo screenshots.
- [installer/AGENTS.md](installer/AGENTS.md): per-user Inno Setup installer layout.
- [docs/adr/AGENTS.md](docs/adr/AGENTS.md): architectural decision records.
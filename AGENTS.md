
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

## Project Guidance

- native Rust `eframe`/`egui` desktop YouTube feed for selected subscribed channels; runtime contracts belong to [src/AGENTS.md](src/AGENTS.md).
- root owns `Cargo.toml`, `Cargo.lock`, `build.rs`, `.gitignore`, `.github/workflows/`, and [VERIFICATION.md](VERIFICATION.md); original logo sources (`logo*.svg`) and raster regeneration belong to [assets/AGENTS.md](assets/AGENTS.md).
- use stable Rust; the current tested target is `x86_64-pc-windows-gnu`. start with `cargo run`.
- repository checks: `cargo fmt --check`, `cargo test --locked`, `node --test src/playback/player.test.cjs browser-connector/worker.test.cjs`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --release --locked`; [.github/workflows/ci.yml](.github/workflows/ci.yml) runs them on `windows-latest` for every push and pull request.
- live OAuth, browser connector setup, native playback, the saved session, logout cleanup, and Discord presence are manual: sign each release off against [VERIFICATION.md](VERIFICATION.md) and record the result there.
- never commit credentials, OAuth configuration, or account data; use synthetic fixtures.
- live OAuth requires a user-owned Google desktop OAuth client, enabled YouTube Data API v3, and consent configuration.
- secrets are embedded at build time by `build.rs` from `FEEDLESS_GOOGLE_CLIENT_ID`/`FEEDLESS_GOOGLE_CLIENT_SECRET`/`FEEDLESS_DISCORD_APP_ID` (process env wins, else package-root `.env`; see `.env.example`); runtime JSON beside the exe (`google_secret.json`/`discord_app_id.json`) overrides embedded values and stays authoritative when present-but-invalid. never commit `.env` or real ids. the release workflow passes GitHub secrets as `FEEDLESS_*` env to the release build; no `.env` file is written in CI.
- Discord Rich Presence is opt-in (Settings switch, off by default) and needs a user-owned Discord application: `discord_app_id.json` beside the executable (mirrors `google_secret.json`; gitignored, never commit a real id) and the portal assets in [assets/discord/README.md](assets/discord/README.md) uploaded under exact keys. live presence needs the Discord desktop client running.
- native Windows playback requires `yt-dlp` beside the executable or on PATH, its supported JavaScript runtime when extraction needs one, and Edge WebView2 Runtime. Connected browser uses the [browser connector](browser-connector/README.md): before its first cookie snapshot on each native connection, the extension makes one best-effort invisible request to YouTube's home endpoint, then requests fresh cookies before each extraction while Chromium stays open. this may initialize existing browser cookies; it does not sign in or guarantee YouTube accepts the session. no tab, navigation, video playback, or watch/history event is created. loading the unpacked extension once and having a signed-in YouTube profile remain manual requirements. OAuth subscription access does not supply playback cookies. on Windows, first start shows a Connect-your-browser popup that cannot be dismissed until a live connector probe returns a signed-in session, and Settings' YouTube cookies section offers only the connection status (with a refresh icon beside the heading that re-runs the probe) and Re-connect browser, which reopens that popup (dismissible there with Close, since setup was already completed once) instead of running setup directly; other platforms retain the source choices (named/default browsers, Netscape files, anonymous mode). the validated session is kept in a current-user DPAPI-encrypted cache (capped at seven days and individual cookie expiry) and preferred for routine playback, so after setup the browser need not be open; the connection indicator and Reload treat a valid saved session as connected (green "Connection via saved session") even when the live connector probe fails: at startup, if the default browser is already running, the app silently re-extracts cookies through the connector and replaces the cache; a live snapshot is requested on cache miss or connector unavailability, and extraction failure with the cached session retries once live. Extension installation still requires the one-time manual unpacked load described in [browser connector setup](browser-connector/README.md). GNU distributions need architecture-matched `WebView2Loader.dll` beside the executable, from the `webview2-com-sys` build output.
- [build.rs](build.rs) compiles `assets/icon.rc` only on Windows and `include!`s [src/platform/app_id.rs](src/platform/app_id.rs) so the build script and runtime share one Discord app-id validator (`rerun-if-changed` covers the included file).
- [docs/adr/](docs/adr/README.md) owns durable architectural decisions; [tests/comment_budget.rs](tests/comment_budget.rs) with [tests/comment-budget.txt](tests/comment-budget.txt) owns the comment ratchet. code carries no explanatory comments: rationale belongs in an ADR, rules in the nearest AGENTS.md. only `// SAFETY:` comments are exempt. budgets never grow; after deleting comments run `UPDATE_COMMENT_BUDGET=1 cargo test --locked comment_budget`.

## Platform Support

- Windows is the full-feature target: native player, browser cookie connector, DPAPI saved session, Discord presence. CI checks the stable host target on `windows-latest`; the release build uses `x86_64-pc-windows-gnu`.
- linux compiles and runs the feed, browse, settings, login, and OAuth paths; opening a video hands its watch URL to the default browser, so there is no native player, no connector (`ConnectedBrowser` is not offered), and no saved session. Discord presence carries `cfg(unix)` IPC code but is unverified there.
- macOS is not claimed and not CI-verified.

## Child DOX Index

- [src/AGENTS.md](src/AGENTS.md): runtime contracts and application coordination.
- [browser-connector/AGENTS.md](browser-connector/AGENTS.md): Chromium extension, native messaging client, and browser setup.
- [assets/AGENTS.md](assets/AGENTS.md): visual assets and delegated font assets.
- [installer/AGENTS.md](installer/AGENTS.md): per-user Inno Setup installer layout.
- [docs/adr/AGENTS.md](docs/adr/AGENTS.md): architectural decision records.
# Purpose

- native application runtime, data boundaries, and background-work coordination.

## Ownership

- [main.rs](main.rs) launches the app; [app.rs](app.rs) owns state, workers, persistence coordination, and platform actions, including those invoked by the child UI.
- [auth.rs](auth.rs) and [storage.rs](storage.rs) own authentication and persistence; [model.rs](model.rs), [rss.rs](rss.rs), and [youtube.rs](youtube.rs) own feed data and requests.
- [images.rs](images.rs) and [theme.rs](theme.rs) own image loading and appearance; [player.rs](player.rs) and [player.html](player.html) own trusted Windows HTML5 playback. [stream.rs](stream.rs) owns yt-dlp extraction, private cookie handling, and the media proxy; [playback.rs](playback.rs) owns the window protocol, and [process.rs](process.rs) owns subprocess trees. rendering is delegated below.

## Local Contracts

- keep blocking requests off the UI thread through workers/channels. reject stale profile results by current session and stale feed results by owner/current selection; subscription imports coalesce refresh demand to the latest selection.
- fetch each selected channel's videos-only UULF playlist RSS; exclude shorts and live streams at the source without duration guesses or a mixed-feed fallback. publish RSS before optional, serialized, cancellable metadata enrichment. cancellation is cooperative between channel groups/metadata requests, not instant cancellation of in-flight requests.
- replace the subscription catalog and prune selection only after complete, validated pagination succeeds. retain successful RSS channels with failure counts; total failure preserves the previous app feed. merge metadata by video ID; optional failures must not block RSS.
- preserve `model.rs` cache serde defaults and legacy missing `channel_id`, duration, and view-count fields. restore cached videos without a purge or migration; the videos-only source takes effect on successful refresh. use IDs, not names, for identity; `LocalState` contains no credentials.
- persist refresh token and OAuth client in the keyring; access tokens remain in the in-memory `Session`. `state.json` has no credentials; separate `preferences.json` survives logout. use `storage::save_json` for temporary-file-and-rename saves.
- attempt logout revocation, cache cleanup, and credential deletion independently; keep local failures retryable.
- `storage::discover_client` reads `google_secret.json` beside the executable; only a missing runtime file permits the debug package-root fallback. invalid/unreadable runtime files are authoritative errors; saved client credentials bypass discovery.
- login uses browser authorization, loopback callback, PKCE, state validation, and bounded callback handling; save credentials before reporting login success.
- validate channel/video IDs at request and player boundaries. retain bounded RSS HTTP handling and HTTPS-only image redirects, bounded download, and bounded decode.
- keep one memory-only `ImageCache` per egui context; reject stale results by request identity and retain image fallbacks.
- `theme.rs` derives popup surfaces, control fills, and neutral borders from the selected palette; preserve readable text/error colors and accent focus strokes.
- theme changes remain independent of feed, selection, and error state; bundled fonts retain egui fallbacks. `theme::configure_ui` sets the shared hover duration to 180 ms; modal visibility keeps its separate fixed duration.
- settings selections are live: row moves save immediately and invalidate the feed; there is no opening snapshot or apply step. closing settings persists and requests a feed refresh once; active login or subscription work retains that demand for the latest selection, including after failure.
- each closed-to-open settings transition closes playback/profile and starts a subscription import, or login without a session, when OAuth configuration exists. preserve active login/import receivers; logout blocks opening. cached settings remain usable without OAuth configuration. keep cached videos until a row edit or catalog pruning; retain interrupted feed demand and row-edit demand through import completion or failure.
- the UI updates `settings_visibility` through `settings_animation(ctx)` before shortcuts/header and when rendering the popup directly. `settings_visible()` includes the closing animation; modal input blocking and F5 use that visibility.
- Windows feed clicks open or update one separate `--player` process; recommendation clicks replace media in that window. player startup consumes a bounded credential-free snapshot, skips OAuth/cache discovery and normal workers, and never writes shared state/preferences. the feed process owns settings, logout, and F5 actions forwarded by the player header.
- yt-dlp uses explicit/default-browser cookies, a private copy of a Netscape file, or anonymous mode; persist only the source/path in preferences. never pass OAuth tokens as cookies, modify the original cookie source, or expose cookies/signed media URLs to the page or logs. discard private files after extraction; cancellation and window shutdown stop workers and subprocess trees.
- stream only supported direct HTTPS VOD formats through capability-scoped loopback routes; preserve range responses and cookie scope across validated redirects. allow concurrent audio/video reads, idle timeouts, and cancellation without whole-file buffering or total-transfer timeouts. paired HTML5 controls synchronize transport, buffering, volume, rate, and seeks.
- Windows playback accepts only the trusted local document's fixed IPC commands, blocks external navigation/popups, uses incognito mode, and scales bounds by egui zoom without applying OS scaling again. profile menus hide the native child; settings/logout close the player window. fullscreen expands media to the app viewport; F5 refreshes only the feed while settings are fully hidden.

## Work Guidance

- keep coordination in `app.rs` and rendering in the child UI; follow the existing module boundaries above.

## Verification

- use inline tests in the linked modules; coordination filter: `cargo test --locked app::tests::`.
- focused module filter: `cargo test --locked <module>::tests::`, replacing `<module>` with the owning module above. `player` tests are Windows-only; `node --test src/player.test.cjs` checks paired transport and page controls. repository-wide checks and live verification remain root-owned.

## Child DOX Index

- [app/AGENTS.md](app/AGENTS.md): rendering and egui interaction tests; `src/app.rs` remains owned here.

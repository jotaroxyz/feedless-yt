# Purpose

- native application runtime, data boundaries, and background-work coordination.

## Ownership

- [main.rs](main.rs) dispatches native cookie-host/installer startup before the GUI; [app.rs](app.rs) owns state, workers, persistence coordination, and platform actions, including those invoked by the child UI.
- [cookie_bridge.rs](cookie_bridge.rs) owns the Windows per-user native messaging connector, installation, private discovery, and fresh YouTube cookie snapshots; [private.rs](private.rs) owns shared private-directory protection and capability generation.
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
- only explicit `ConnectedBrowser` requests fresh connector cookies before every yt-dlp extraction and before playback begins. named Edge/Chrome/Brave/Firefox use their actual yt-dlp `--cookies-from-browser` source; Windows DefaultBrowser resolves to its named browser and uses that same source. other platforms retain their browser behavior. never silently change profile/account or fall back to anonymous playback. persist only cookie source/path in preferences; keep snapshots in memory until the private per-extraction Netscape file. never pass OAuth tokens as cookies, modify the original cookie source, or expose cookies/signed media URLs to the page or logs. discard private files after extraction; cancellation and window shutdown stop workers and subprocess trees.
- the cookie native host accepts only `chrome-extension://imoohedgfdieiookldengoegnnhabmdh/` at startup, skips GUI/OAuth/cache initialization, and reserves stdout for framed native JSON. use the hello/version and correlated cookie request protocol in [cookie_bridge.rs](cookie_bridge.rs); strictly validate YouTube-only scope, flags, expiry, bounds, and a usable signed-in session. serialize requests and discard late replies. before the first snapshot on each native connection, the extension makes one best-effort invisible YouTube home request; it opens no tab, navigates no browser UI, plays no video, and creates no watch/history event. this can initialize existing cookies but cannot sign in or guarantee session acceptance; loading the unpacked extension and signing in remain user actions.
- connector discovery lives under app data `browser-connector/connection.json`, separate from preferences and playback snapshots. protect the directory for the current user before publishing its ephemeral loopback port/capability; authenticate bounded local requests before asking the extension for cookies. a current-user host mutex prevents competing profiles; disconnect removes only owned discovery. cookie values are never persisted there.
- connector setup runs on a worker, bundles only the extension manifest/worker and README, and registers `com.feedless_yt.cookies` under HKCU Edge/Chrome native messaging hosts for the current executable. successful explicit Connect browser setup selects and saves `ConnectedBrowser`; failure/cancellation preserves the selection. opening the folder/README does not complete browser setup: loading the unpacked extension is a manual, one-time browser step. `--install-cookie-bridge` installs without starting the GUI. extraction errors use fixed messages and distinguish cookie database failures, YouTube authentication, and JavaScript challenges.
- stream only supported direct HTTPS VOD formats through capability-scoped loopback routes; preserve range responses and cookie scope across validated redirects. allow concurrent audio/video reads, idle timeouts, and cancellation without whole-file buffering or total-transfer timeouts. paired HTML5 controls synchronize transport, buffering, volume, rate, and seeks.
- Windows playback accepts only the trusted local document's fixed IPC commands, blocks external navigation/popups, uses incognito mode, and scales bounds by egui zoom without applying OS scaling again. profile menus hide the native child; settings/logout close the player window. fullscreen expands media to the app viewport; F5 refreshes only the feed while settings are fully hidden.

## Work Guidance

- keep coordination in `app.rs` and rendering in the child UI; follow the existing module boundaries above.
- cookie/authentication fixes stay in extraction and connector code; do not change `player.rs`, `player.html`, or `player.test.cjs` for them.

## Verification

- use inline tests in the linked modules; coordination filter: `cargo test --locked app::tests::`.
- focused module filter: `cargo test --locked <module>::tests::`, replacing `<module>` with the owning module above. `player` tests are Windows-only; `node --test src/player.test.cjs` checks paired transport and page controls. repository-wide checks and live verification remain root-owned.

## Child DOX Index

- [app/AGENTS.md](app/AGENTS.md): rendering and egui interaction tests; `src/app.rs` remains owned here.

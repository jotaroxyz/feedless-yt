# Purpose

- egui rendering and interaction contracts.

## Ownership

- [ui.rs](ui.rs) is the UI module root (central-panel dispatch, test-only re-exports). Rendering is split into `ui/`: [feed.rs](ui/feed.rs) feed, watch-history shelf/page, and grid layout; [settings.rs](ui/settings.rs) settings selection/theme/presence and popup frame; [cookies.rs](ui/cookies.rs) YouTube-cookie section and Windows connect popup; [icons.rs](ui/icons.rs) hand-painted icons; [player.rs](ui/player.rs) player page and recommendations; [header.rs](ui/header.rs) header/profile menu; [card.rs](ui/card.rs) `VideoCardMetrics`/`video_card`/watched bar; [widgets.rs](ui/widgets.rs) shared controls/helpers (`controls`, `layout`, `motion`, `typography`); [login.rs](ui/login.rs) login.
- [tests.rs](ui/tests.rs) is the rendering-test root with per-view modules (`settings/` split into `theme`, `motion`, `cookies`, `layout`, `interaction`) and fixtures in [tests/support.rs](ui/tests/support.rs); they observe egui responses instead of test-only renderer seams.
- [format.rs](format.rs) owns display formatting and creator-photo lookup; [popup.rs](popup.rs) owns modal stacking and popup gating; [text.rs](text.rs) owns typed-failure-to-copy mapping (`feed`, `storage`, `cookies`, `playback`); [../app.rs](../app.rs) is the shell (`Page`, state groups, injected `Services`) with coordination in its submodules.

## Local Contracts

- place state with its owner: content/account in `Workspace`, jobs/demand in `Work`, saves in `Persistence`, rendering state in the UI, host capability in `platform`. do not add loose feature fields to `FeedlessApp`.
- navigation is one `Page` (`Login`, `Feed`, `History`, `Player`); header, presence, F5, and margins read it instead of recombining playback/history flags.
- share `VideoCardMetrics` between virtualized and rendered geometry; use stable video/channel identities. clamp scrolling after resize/feed shrink, and preserve scroll through empty/loading content in short viewports.
- Watch history sits above For you in the feed scroll only when non-empty; history videos move into a one-row shelf (most recent first, fresh metadata preferred). the shelf has no scrollbar: overflow ends in a Show-all button (+hidden count) that opens the full-page Watch history grid with feed geometry. account for headings and the shelf when virtualizing.
- paint the red watched bar on every thumbnail (feed and recommendations) from saved progress, omitting zero/unknown durations; match the thumbnail's bottom radii.
- keep equal card geometry, fixed text rows, 16:9 image slots, and full-aspect images.
- keep the page visible but disabled through the settings fade; modals never navigate away or close it. modal playback is paused/dimmed in-page (the native child stays visible) and resumes only if it was playing; the profile menu leaves it running. fade backdrop/window/content together with no movement, tint, or overlapping fades; disable closing controls. region-clip the native child around popup rects.
- settings lists scroll independently inside an outer overflow area with reserved gutters; restore nested scroll styles and keep centered, viewport-bounded geometry through resize/zoom and keyboard focus. the popup auto-sizes to content within the viewport.
- preserve accessible labels, selected/focus states, and explicit `ProfileMenuAction` identities. keep activation/selection immediate; animate hover only on enabled visible controls and constructed feed rows with shared easing that reverses continuously. keep the pointing-hand cursor on enabled custom hover controls and the thumbnail-only hover cursor, with full-card activation.
- retain native button responses and scrollbars; scope scrollbar color/opacity interpolation per area and restore the original style for content and parent, including nested areas.
- channel moves save immediately; the right-aligned X closes settings once through the parent. keep the centered Settings title; no back/apply/manual refresh controls. draw the Close X in its keyboard target with transparent idle fill; darker settings backdrop and borderless channel fills; underline the focused channel title.
- keep Theme and channel headings aligned, with swatches wrapping in the left half; the right half holds the Discord Rich Presence switch (live-saved) and its weak setup hint. AFK/input tracking stays in `app/presence.rs`.
- profile menu rows stay transparent at rest and borderless in all states; use semantic colors and theme-aware logos, with bundled logo textures separate from account images and mipmaps for header minification.
- render the version beside the Feedless title in weak proportional text with aligned bottoms; keep the test-pinned logo height, proportional width, header height, and profile reachability under clipping. keep profile menu item-to-divider gaps equal.
- center the feed at the test-pinned monitor-width cap including the scrollbar gutter, use full width below the cap or without monitor size, keep full viewport height, and apply `FEED_PADDING` on all sides with the solid scrollbar at the window edge.
- on Windows, the settings cookie section shows connection status (painter icon + Connected / Connection via saved session / Not connected / Checking…, with probe failure detail), a refresh icon beside the heading, and a `Sign in to YouTube` button that opens the connect popup (disabled while a session is active); connecting saves `ConnectedBrowser` and re-probes; cancelling re-probes the cache and preserves the selection. show results through status alerts. other platforms keep source choices and the Netscape path; edits save immediately. OAuth stays independent of playback cookies.
- on Windows, only a visible `Login` or `Connect` session popup is modal: it stacks over Settings with one backdrop per level, blocks input, disables Settings, cannot be dismissed by backdrop/Escape, and its `Cancel` button drops the session view. hidden `Refresh`/`Playback` sessions never open UI. `Login` shows `Sign in with Google` and explains the single sign-in; `Connect` shows `Sign in to YouTube`; the sign-in itself happens in the separate small sign-in popup window with the browser-style toolbar and address bar, while this modal only waits, shows the last snapshot error inline, and offers `Cancel`. it closes only after the valid signed-in snapshot is stored (or the user cancels or closes the sign-in window). never persist cookie values in preferences; the remembered session is unconditional.
- player content shares the feed cap, header, page padding, and window-edge scrollbar gutter; media, title, and channel share the top row with `Want more?` in the right column; `For you` sits below at full content width in a `grid_layout` grid with feed card geometry and scaling. reuse feed cards, exclude the playing video, identify channels by ID, and sort published-descending with video-ID ties: Want more? from the playing channel, For you from others. the whole page scrolls as one area with feed-style reserved scrolling; no independent sidebar. recommendation clicks replace playback in place; the header logo is a back-to-feed control only while playing.
- feed/player headings use the bundled Signika face and the token-defined title gaps; bottom-align channel-picker click tips with headings.

## Work Guidance

- tests observe egui's own results: read controls with `Context::read_response` by the id rendering registers and re-derive feed geometry from `grid_layout`/`VideoCardMetrics`.
- renderers have no test-only seams: no `cfg(test)` branches or hooks; interactive controls keep ids rebuildable from literals (cards by video id, `settings_close`, `cookie_refresh`, `discord_presence_switch`, `show_all_history`, swatches/channels by identity). coordination fakes go through the injected `Services` value.
- `Context::run` reports the older of its two widget passes: frame drivers replay without events, and next-pass effects (scroll offsets, clamping) are asserted one frame later.

## Verification

- `cargo test --locked app::ui::tests::` checks rendering/interactions (per view: `app::ui::tests::<view>::…`); `cargo test --locked design::theme::tests::` checks appearance. these do not replace native playback or screen-reader checks.

## Child DOX Index

- none.

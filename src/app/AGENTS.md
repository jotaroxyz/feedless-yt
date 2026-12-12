# Purpose

- egui rendering and interaction contracts.

## Ownership

- [ui.rs](ui.rs) renders popup contents and pages; [popup.rs](popup.rs) owns modal stacking (backdrop + window per level) and popup-visibility gating; [../app.rs](../app.rs) owns state, background work, persistence, and platform actions.

## Local Contracts

- share `VideoCardMetrics` between virtualized and rendered geometry; use stable video/channel identities. clamp scrolling after resize or feed shrink before display, including empty/loading content; preserve scrolling through that content in short viewports.
- show Watch history above For you in the shared feed scroll area only when local watch history is non-empty; hidden history reserves no heading or card row. videos with watch history move out of For you into a one-row shelf beneath the heading (most recent first, fresh feed metadata preferred over the stored snapshot). the shelf has no scrollbar: when history exceeds the visible columns, the last slot is a Show-all button (+hidden count, thumbnail-height and level with the thumbnails) opening a full-page Watch history grid (same content width, padding, columns, and cards as the feed; header brand returns to the feed, as from the player). account for headings and the shelf row when virtualizing the feed.
- paint a red watched bar along the bottom of every thumbnail (feed and player recommendations) when saved progress exists: width is position/duration clamped to 0..1, omitted at zero or unknown duration; bottom corners use the thumbnail's 8 pt radius (right corner only when the bar reaches the edge).
- preserve equal card geometry, fixed text rows, 16:9 image slots, and full-aspect images.
- keep the current page (feed, player, or fullscreen player) visible but disabled and header/F5 blocked through the settings opening and closing fade; modal popups never navigate away from or close the page behind them; while a modal popup is open, playback is paused and dimmed in the page (never by hiding the native player, which egui paint cannot cover), resuming on close only if it was playing; the profile menu leaves playback running. all popups region-clip the player around their rects. fade the backdrop, window/shadow, and content together over roughly 200 ms without movement, disabled-color tint, or native overlapping fades; disable popup controls while closing, and disable settings controls while a raised popup is over them.
- settings lists scroll independently inside an outer overflow area with solid reserved gutters; restore local and parent scroll styles, and preserve centered viewport-bounded geometry through resize/zoom and keyboard/focus reachability. the popup uses three times the window margin and auto-sizes to its content height within the viewport.
- preserve accessible labels, selected/focus states, and explicit `ProfileMenuAction` identities.
- interpolate hover paint on every interactive surface with shared easing on enter and leave, including continuous reversal. keep activation, press, keyboard focus, and selection immediate; preserve layout, stable identities, thumbnail-only hover cursor, and full-card activation. allocate hover animation state only for enabled, visible controls and constructed feed rows.
- retain native button responses and scrollbars. every `animated_button` shows the pointing-hand cursor while enabled and hovered (disabled buttons keep the default cursor); custom interact buttons (settings close, theme swatches, cookie refresh) do the same. scope scrollbar color/opacity interpolation to each area and restore the original style for its content and parent, including nested areas; preserve native floating-bar width animation.
- channel moves save immediately; the right-aligned X closes settings through the parent once. keep the centered Settings title; no back, apply, or manual subscription refresh controls.
- draw the Close settings X with lines in a 32 pt keyboard/focus target; idle fill/border are transparent, hover has a lighter fill and subtle rounded border.
- use a darker settings backdrop and theme-aware darker, borderless channel fills without altering global button contrast; underline the channel title for keyboard focus. align Theme to the left and match channel headings to its 18 pt size, retaining smaller click tips. keep Theme heading/swatches in the left half, wrapping up to five per row; reserve the right half empty.
- consume shared theme visuals for popup surfaces and control states; profile menu rows stay transparent at rest and borderless in all states.
- use semantic colors and theme-aware logos; keep bundled logo textures separate from account images and use linear mipmaps for header minification.
- render the package version to the right of the Feedless title in 12 pt proportional weak text, with a small gap and their visible bottom edges aligned; keep the logo at 27 pt high with proportional width and preserve header height and profile reachability through clipping.
- keep profile menu item-to-divider gaps at roughly 6 pt on each side.
- center the feed at up to 80% of the current monitor width in egui points, including the scrollbar gutter; use full available width below the cap or without monitor size, and preserve the full viewport height. apply 24 pt content padding on all sides while keeping the solid scrollbar at the app window's right edge.
- on Windows, settings' YouTube cookies section has no source inputs: only a live connection-status indicator (painter icon per state — check, ×, rotating arc, hollow dot — plus Connected / Connection via saved session / Not connected / Checking… text, with the probe failure as detail; a valid remembered session reads as the green saved-session state even when the live probe fails), a small refresh icon beside the heading (validates the saved session first, then the live probe; spinning while checking), and Re-connect browser, which opens the connection popup rather than the setup worker directly; successful setup inside the popup selects and saves Connected browser and re-probes, while failure/cancellation preserves the selection. show setup results through existing status alerts. other platforms retain the source choices and Netscape path; edits save preferences immediately. OAuth remains independent of playback cookies.
- on Windows, until `cookie_setup_completed` is saved, a modal Connect-your-browser popup (no close affordance, backdrop-blocked, F5 inert) guides the manual unpacked-extension load and sign-in, shows the same status indicator, and enables Continue only when Connected or via saved session; Continue saves the flag and Connected browser. when forced open from Settings after setup already completed, it also offers Close (which only clears the forced state) and stacks as a raised modal over Settings, dimming the settings window itself (one backdrop per level, never double-dimming the page behind both); the setup worker itself is only reachable via the popup's Connect browser… button. the parent owns the probe worker; rendering only starts a probe from `Unknown` or an explicit Check.
- the remembered session on Windows is unconditional (setup probe, live playback snapshots, and the startup refresh all replace the DPAPI cache); settings offers no opt-in/forget control there. never persist cookie values in preferences.
- player content shares the feed's monitor-width cap and header. allocate roughly 70% to 16:9 media, title, then avatar/name/abbreviated subscribers; allocate the remaining column to Want more? followed by For you. reuse feed cards, exclude the playing video, identify channels by ID, and show the latest videos first (published descending, video ID ascending on ties): Want more? up to 2 from the playing video's channel, For you up to 10 from other channels. the whole player page scrolls as one area (solid reserved scrollbar at the window's right edge like the feed, with the capped content offset inside it; per-video scroll identity) so the media moves with the recommendations; there is no independently scrolling sidebar. detail gaps under the media are tight (7 pt to the title, 9 pt to the channel row) and the name/subscriber column sits 5 pt apart within the 42 pt avatar height. recommendation clicks replace playback in place; the header logo group is a back-to-feed control only while playing.
- feed and player section headings use the bundled Signika face; keep the feed and player title-to-card gap at 9 pt, and bottom-align dimmed channel-picker click tips with their headings.

## Work Guidance

- use existing test response records, identities, and rectangles; do not assume unique titles or guess interaction coordinates.

## Verification

- `cargo test --locked app::ui::tests::` checks rendering and interactions; `cargo test --locked theme::tests::` checks appearance contracts.
- these helper tests do not replace native playback or screen reader checks.

## Child DOX Index

- none.

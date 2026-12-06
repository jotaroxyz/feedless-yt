# Purpose

- egui rendering and interaction contracts.

## Ownership

- [ui.rs](ui.rs) and its inline egui tests; [../app.rs](../app.rs) owns state, background work, persistence, and platform actions.

## Local Contracts

- share `VideoCardMetrics` between virtualized and rendered geometry; use stable video/channel identities and clamp scrolling after resize or feed shrink.
- preserve equal card geometry, fixed text rows, 16:9 image slots, and full-aspect images.
- keep the feed visible but disabled behind modals. settings lists scroll independently and remain keyboard/focus reachable.
- preserve accessible labels, selected/focus states, and explicit `ProfileMenuAction` identities.
- channel moves save immediately; apply/back invokes the parent refresh rather than committing staged selections.
- use semantic colors and theme-aware logos; keep bundled logo textures separate from account images and use linear mipmaps for header minification.
- render the header logo at 27 pt high with proportional width.
- keep profile menu item-to-divider gaps at roughly 6 pt on each side.
- reserve a solid, always-visible right scrollbar gutter in the feed; calculate cards from the remaining width and restore local scroll style and item spacing.

## Work Guidance

- use existing test response records, identities, and rectangles; do not assume unique titles or guess interaction coordinates.

## Verification

- `cargo test --locked app::ui::tests::` checks rendering and interactions; `cargo test --locked theme::tests::` checks appearance contracts.
- these helper tests do not replace native playback or screen reader checks.

## Child DOX Index

- none.

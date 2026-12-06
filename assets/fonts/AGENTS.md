# Purpose

- bundled fonts for offline UI rendering.

## Ownership

- unchanged IBM Plex Sans Regular and Signika Semibold, adjacent licenses, and [README.md](README.md) provenance.
- [../../src/theme.rs](../../src/theme.rs) installs fonts through `configure_ui`; Signika supplies the UI header face.

## Local Contracts

- retain egui built-in font fallbacks.
- keep licenses and provenance with any replacement; see [IBMPlexSans-LICENSE.txt](IBMPlexSans-LICENSE.txt), [Signika-OFL.txt](Signika-OFL.txt), and [README.md](README.md).

## Work Guidance

## Verification

- `cargo test --locked app::ui::tests::bundled_fonts_are_installed_with_builtin_fallbacks` checks installation and fallbacks; geometry checks belong to the UI guide indexed under `src`.

## Child DOX Index

- none.

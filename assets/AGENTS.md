# Purpose

- checked-in visual assets for offline builds and application branding.

## Ownership

- header logos, PNG/ICO application icons, `icon.rc`, and [README.md](README.md); fonts are delegated below.
- consumers: [../build.rs](../build.rs), [../src/main.rs](../src/main.rs), and [../src/app/ui.rs](../src/app/ui.rs).

## Local Contracts

- preserve transparent, aspect-correct theme variants and synchronized window/executable icon artwork; [README.md](README.md) defines exact dimensions and frame sizes.
- keep `icon.rc` icon-only so the toolchain manifest remains intact. normal builds use checked-in assets without image converter dependencies.

## Work Guidance

## Verification

- `cargo test --locked app::ui::tests::bundled_logos_keep_transparency_aspect_and_icon_sizes` checks bundled artwork; `cargo test --locked app::ui::tests::header_logo_` checks logo integration.
- use the root release build on Windows to verify resource compilation.

## Child DOX Index

- [fonts/AGENTS.md](fonts/AGENTS.md): bundled fonts, licenses, and provenance.

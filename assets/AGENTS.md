# purpose

- checked-in visual assets for offline builds and application branding.

## ownership

- original logo sources `logo.svg`, `logo_dark.svg`, `logo_light.svg`, header logos, png/ico application icons, [generate_logos.py](generate_logos.py), `icon.rc`, and [README.md](README.md); fonts are delegated below.
- [discord/](discord/README.md) owns Discord Rich Presence portal upload assets (`logo_light`/`logo_dark` keys: `logo_light.png`/`logo_dark.png`, 512 and 1024 variants; padded small-badge `logo_light_sm`/`logo_dark_sm` keys: `logo_light_sm.png`/`logo_dark_sm.png`; `sleeping.png`); keys must match `src/platform/presence.rs` exactly.
- consumers: [../build.rs](../build.rs), [../src/main.rs](../src/main.rs), and [../src/app/ui/header.rs](../src/app/ui/header.rs) (header logos).

## local contracts

- preserve transparent, centered, aspect-correct theme variants and synchronized window/executable icon artwork; [README.md](README.md) owns source mapping, dimensions, tool requirements and regeneration instructions.
- `discord/logo_light.png` copies `header-logo-dark.png` and `discord/logo_dark.png` copies `header-logo.png` (light/dark artwork swapped for portal keys); `discord/sleeping.png` is a generated 512×512 transparent crescent. regenerate the logo copies from the header logos whenever they change; [discord/README.md](discord/README.md) owns portal/upload and app-id instructions.
- preserve the user-provided svg originals byte-for-byte.
- `icon.rc` carries `1 ICON` plus the `1 VERSIONINFO` block (`CompanyName` `jotaroxyz`, version macros from the generated `version.h` written by [../build.rs](../build.rs) from `CARGO_PKG_VERSION*` into `OUT_DIR`); never add a manifest so the toolchain manifest stays intact.

## work guidance

- regenerate through the script, preserving original art, transparency, premultiplied-alpha resizing and independent icon sizes from the supersampled master.

## verification

- the generator validates transparency, alpha edge colors, layout and png/ico roundtrips before writing. run it again from another working directory and compare asset sha256 hashes for reproducibility; confirm original source hashes are unchanged.
- `cargo test --locked app::ui::tests::header::bundled_logos_keep_transparency_aspect_and_icon_sizes` checks bundled artwork; `cargo test --locked app::ui::tests::header::header_logo_` checks logo integration.
- use the root release build on Windows to verify resource compilation.

## child dox index

- [fonts/AGENTS.md](fonts/AGENTS.md): bundled fonts, licenses, and provenance.

# Discord Rich Presence assets

upload these files to your Discord application's Rich Presence assets in the Developer Portal, with the asset names exactly as keys in `src/platform/presence.rs`:

| asset key | file |
| --- | --- |
| `logo_light` | `logo_light_1024.png` recommended (1024×1024, light artwork; used with dark themes); `_512`/634×443 files also work |
| `logo_dark` | `logo_dark_1024.png` recommended (1024×1024, dark artwork; used with light themes); `_512`/634×443 files also work |
| `logo_light_sm` | `logo_light_sm.png` (512×512 padded badge, artwork in central 80%; video small image, dark themes) |
| `logo_dark_sm` | `logo_dark_sm.png` (512×512 padded badge, artwork in central 80%; video small image, light themes) |
| `sleeping` | `sleeping.png` (512×512 transparent crescent moon, shown when idle) |

hover texts (`large_text`/`small_text`) live in code (`theme_hover_text`), not the portal: main states use the theme hover text as `large_text`; video uses `Now watching` large and the theme hover text small.

in the video player the large image is the video's validated https YouTube `hqdefault` thumbnail URL (external asset, no portal upload; 4:3 crops less under Discord's square frame than 16:9); without a thumbnail it falls back to the theme logo. the small image stays the padded theme logo.

asset keys must match exactly (case-sensitive); renaming an asset in the portal breaks the corresponding image.

## app id

the app id is never committed and no real id ships in this repository. for builds, set `FEEDLESS_DISCORD_APP_ID` in the environment or in package-root `.env` (see `.env.example`); it is embedded at build time and used when no runtime file is present. alternatively create `discord_app_id.json` beside the executable (the same place as `google_secret.json`); a runtime file still overrides the embedded value (debug builds fall back to the package-root file only when the runtime file is missing). `.gitignore` already covers `*.json` and `.env`.

accepted shapes (digits only, 17–20 characters after trimming):

```json
{"client_id": "123456789012345678"}
{"app_id": "123456789012345678"}
"123456789012345678"
```

restart the app after adding or changing the file. the Settings → Discord Rich Presence switch is opt-in (off by default).

# Discord Rich Presence assets

upload these files to your Discord application's Rich Presence assets in the Developer Portal, with the asset names exactly as keys in `src/presence.rs`:

| asset key | file |
| --- | --- |
| `logo_light` | `logo_light_512.png` recommended (512×512, light artwork; used with dark themes); `logo_light.png` (634×443) also works |
| `logo_dark` | `logo_dark_512.png` recommended (512×512, dark artwork; used with light themes); `logo_dark.png` (634×443) also works |
| `sleeping` | `sleeping.png` (512×512 transparent crescent moon, shown when idle) |

external video thumbnails are currently not used: the video large image is the same static theme logo as the main page (current clients reject `mp:external`); thumbnail art may be revisited later.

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

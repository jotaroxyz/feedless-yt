# Purpose

- per-user Windows installer layout for Feedless.

## Ownership

- [feedless.iss](feedless.iss) owns installer setup, file/icon/run entries; the release workflow (`.github/workflows/release.yml`) owns staging `dist/` and invoking Inno Setup. secrets are embedded in the exe at build time; no config/secret files are shipped.

## Local Contracts

- `DistDir` / `AppVersion` defines come from the workflow (absolute staged `dist/`, tag without leading `v` else `0.1.0`); install is per-user (`{localappdata}\Programs\Feedless`, lowest privileges, x64compatible).
- `WebView2Loader.dll` (x64, from `webview2-com-sys` build output) must sit beside `feedless-yt.exe` in `dist/` and in `{app}`; GNU builds do not embed it.
- desktop shortcut task is unchecked by default; postinstall launch is unchecked.

## Work Guidance

- keep the `.iss` declarative: staging, secret presence, and ISCC location belong to the workflow, not the script.

## Verification

- the release workflow's ISCC compile is the check; not locally verifiable without Inno Setup 6 installed.

## Child DOX Index

- none.

# Purpose

- per-user Windows installer layout for Feedless.

## Ownership

- [feedless.iss](feedless.iss) owns installer setup, file/icon/run entries; the release workflow (`.github/workflows/release.yml`) owns staging `dist/`, invoking Inno Setup, copying the installer into `dist/`, and publishing only the setup installer on tags. secrets are embedded in the exe at build time; no config/secret files are shipped.

## Local Contracts

- `AppPublisher=jotaroxyz` matches the exe's `CompanyName` in [assets/icon.rc](../assets/icon.rc).

- `DistDir` defaults to `..\dist` in the script and the workflow passes the absolute staged path; `AppVersion` has no default — [feedless.iss](feedless.iss) aborts without `/DAppVersion`, and the workflow derives it from the tag (leading `v` stripped) or, for non-tag runs, from the `^version` line in `Cargo.toml`, failing when absent. install is per-user (`{localappdata}\jotaroxyz\feedless-yt`, lowest privileges, x64compatible) — the same dir as the app-data dir. uninstall removes `{app}`, the fixed app-data dir (state, preferences, logs, caches, WebView2 profile), and the `google-session.feedless-yt` Windows Credential Manager entry via `cmdkey` (`google-session.feedless-yt` mirrors `src/platform/storage/credentials.rs`), while leaving the `{localappdata}\jotaroxyz` vendor folder intact. the dir page is disabled (`DisableDirPage=yes`, `DefaultDirName` fixed): the path is read-only info on the shortcuts page and in the ready memo, not user-editable. note: `/DIR=` on the command line still wins in Inno Setup (there is no supported way to override it from [Code]); interactive users cannot change it.
- `WebView2Loader.dll` (x64, from `webview2-com-sys` build output) must sit beside `feedless-yt.exe` in `dist/` and in `{app}`; GNU builds do not embed it.
- shortcuts are a custom [Code] page (`Additional Shortcuts`, after the welcome page since the dir page is disabled): both checkboxes on one page — `Add to Start` (checked by default → `{autoprograms}\Feedless`) and `Create a Desktop Shortcut` (unchecked by default → `{autodesktop}\Feedless`); no `[Tasks]`/program-group page. postinstall launch is unchecked.
- updater mode is `/FeedlessUpdate=1`, run by the installed app's self-updater as `/SILENT /NORESTART /CLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /FeedlessUpdate=1 /DIR=<install dir>` over an existing install (no uninstall): `/DIR=` carries the previous path read from the uninstall key's `InstallLocation` value, which Inno writes by default (`CreateAppDir=yes`) and refreshes on reinstall; it skips both `[Icons]` entries (`Check: not IsUpdateMode and ...`), leaving existing manual shortcut choices untouched, and `/SILENT` skips the postinstall `[Run]` entry; Inno installs do not remove unlisted files or shortcuts, and the manifest only lists the exe and `WebView2Loader.dll`, so user data in `{app}` stays intact. manual install and uninstall are unchanged when the parameter is absent.

## Work Guidance

- keep the `.iss` declarative apart from the shortcuts page and the `Check:`/`Memo` functions it needs: staging, secret presence, and ISCC location belong to the workflow, not the script.

## Verification

- the release workflow's ISCC compile is the check (it installs Inno Setup 6 via Chocolatey when ISCC is absent, and on `v*` tags publishes only the `FeedlessSetup-<version>.exe` installer to the GitHub release; the staged exe and dll are workflow artifacts, not release assets); locally, stage `dist/` and run ISCC from a local Inno Setup 6 install.

## Child DOX Index

- none.

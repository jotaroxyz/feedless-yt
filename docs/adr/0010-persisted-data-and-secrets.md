# 0010: persisted data and secrets

## Context

saved state predates later fields, credentials live outside json, configuration can
come from three places, and private files must not outlive their audience.

## Decisions

- persisted structs default missing fields (`#[serde(default)]` per field on
  `LocalState`, container-level on `Preferences`), so older or partial files stay
  readable. legacy caches without watch history or progress restore as empty; the
  videos-only source takes effect on the next successful refresh, with no migration.
- watch history is local-only: the data api exposes no account watch history.
  removing a selected channel prunes that channel's history and progress; the Clear
  history action empties both and saves immediately.
- preferences add nullable `time_limit_minutes` (null/absent off) without migration.
- a finished video restarts instead of resuming at the end; its watched fraction
  stays full.
- the runtime config file beside the executable is authoritative. only a missing file
  falls back to the embedded env client, then to the debug package-root file; an
  invalid runtime file is an error with no fallback.
- `build.rs` rejects `YOUR_CLIENT` placeholders and the embedded helper filters them
  again, so a placeholder can never become credentials.
- the log directory and every log file in it are restricted to the current user.
  new session files inherit the restricted dacl; older files are restricted in place
  so the folder stays private as a whole. a failed restriction warns and never blocks
  logging.
- log retention is seven days by the timestamp in the file name.
- uninstalling removes the installed files, the complete app-data directory (state, preferences, logs, caches, WebView2 profile), and the Windows Credential Manager entry; the `{localappdata}\jotaroxyz` vendor directory stays in place for other apps. logout clears state, preferences, remembered session/profile, and credentials but keeps logs.
- app data paths are injected on the app (`state_path`, and on windows
  `session_path`), so tests write temporary files and never read or overwrite the
  user's saved state or remembered session.
- protecting a private directory replaces the whole dacl, including explicit grants
  left by a directory created in an older version. the token's sid stays in aligned
  storage so it outlives the acl update.

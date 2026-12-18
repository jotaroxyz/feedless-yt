# 0006: remembered cookie session

## Context

routine playback should not need a browser, and the session must not depend on a
browser extension or an external browser being open. the signed-in YouTube cookies
originate from the app's own WebView2 session (ADR 0018); extraction still needs a
Netscape jar. a stale session can also pass validation and then fail extraction.

## Decisions

- a cached snapshot is youtube-only, signed-in, and bounded by the same limits as the
  session snapshot that produced it.
- `has_valid` fully loads and validates the cache: a stale or corrupt file never
  reads as connected.
- the successful login/connect snapshot is stored once; every hidden refresh or
  playback snapshot replaces it. the startup refresh triggers only while
  `ConnectedBrowser` is selected and a session profile exists; it uses a hidden
  WebView2 view, never opens a visible window, and leaves status and cache alone on
  failure.
- a valid remembered session is preferred on each playback. a miss or unavailable
  session view reports `SessionUnavailable`, which makes the app open the connect
  popup with the pending video; there is no user-browser or extension fallback.
- a failed hidden refresh falls back to cache probing (`SavedSession` when valid,
  `NotConnected` otherwise). the UI shows `Checking…` until the worker answers.
- cache validation, DPAPI reads/writes, and ACL work run on a worker; the UI
  receives only `Connected`/`SavedSession`/failure and never blocks on the cache.
- cancelling the connect popup or closing the sign-in window re-probes the cache; the
  first-run popup is the connect popup requested by login or by playback, not a
  separate setup gate.
- logout drops the session view before removing the whole WebView2 profile directory
  (`web-session`) and the DPAPI cache.
- netscape rows keep the leading dot out of `domain` and use a separate subdomain
  flag; expiration 0 means a session cookie. `parse` is all-or-nothing (no partial
  rows); `Policy::file` accepts any domain without a session requirement and caps
  the file at 4 MiB of 16 KiB lines; `Policy::snapshot` requires a signed-in
  youtube session plus browser caps and takes the caller's byte bound.

# 0006: remembered cookie session

## Context

routine playback should not need the browser open, but the connector is the only way
to get a signed-in YouTube session. a stale session can also pass validation and then
fail extraction.

## Decisions

- a cached snapshot is youtube-only, signed-in, and bounded by the same limits as the
  connector snapshot that produced it.
- `has_valid` fully loads and validates the cache: a stale or corrupt file never
  reads as connected.
- the successful setup/probe snapshot is stored as the one-time setup extract; every
  live playback snapshot replaces it; a startup refresh replaces it again only while
  `ConnectedBrowser` is the selected source and Edge, Chrome, or Brave already runs.
  that refresh is silent, never
  launches a browser, and leaves status and cache alone on failure.
- a valid remembered session is preferred on each playback. a miss or connector
  unavailability falls back to a live snapshot.
- when the remembered session fails extraction, retry once with a live snapshot and
  store it only if the retry succeeded. never use the cache after cancellation or a
  signed-out/invalid live result on that path.
- reload paths (settings refresh icon, popup check, settings open) validate the cache
  first and probe live only on a miss. a failed live probe still resolves to
  `SavedSession` when the cache is valid, and the first-run popup accepts either
  `Connected` or `SavedSession`.
- cache validation, DPAPI reads/writes, ACL work, and the live probe run on the
  connection/refresh worker; the UI receives only `Connected`/`SavedSession`/failure
  and never blocks on the cache. cancellation is the worker's cancel flag.
- re-connect reopens the popup in a forced state with Close (setup was already
  completed once); first-run keeps Continue gated on a successful probe.
- registering the connector host does not mean the extension is loaded, so setup
  completion resets the status to `Unknown` and probes again.
- detection of an already-running default browser never launches one; any failure
  reads as "not running".
- netscape rows keep the leading dot out of `domain` and use a separate subdomain
  flag; expiration 0 means a session cookie. `parse` is all-or-nothing (no partial
  rows); `Policy::file` accepts any domain without a session requirement and caps
  the file at 4 MiB of 16 KiB lines; `Policy::snapshot` requires a signed-in
  youtube session plus browser caps and takes the caller's byte bound.

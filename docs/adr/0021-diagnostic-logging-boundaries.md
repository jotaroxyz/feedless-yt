# 0021: diagnostic logging boundaries

## Context

failures were logged as plain text at the app copy boundary, after lower layers had
already discarded the concrete cause. logs lacked structured detail, duplicated
messages, and risked leaking untrusted values from raw errors.

## Decisions

- log a failure once at the module that first has the concrete cause, before mapping
  to a typed error or user copy; `app::text` and `set_status` do not log again.
- lines are terse lowercase `event key=value...` with stable classifications and safe
  fields: operation/phase, failure or request kind, HTTP status, IO kind/os code,
  serde category/line/column, counts/bytes/sizes, and safe IDs such as
  `video_id`/`channel_id`.
- origin modules attach safe detail before returning their typed failure. never log
  raw reqwest/anyhow/url/serde_json errors, response headers or bodies, yt-dlp stderr,
  command argv/env, cookies, tokens, capability ports/hosts, media/thumbnail URLs, or
  presence titles/channels/app ids.
- `platform::logging` owns `io_error`, `json_error`, and `sanitize_untrusted` (one
  line, control characters stripped, URLs/credentials/headers redacted, truncated).
  the sanitizer is for rare free-form diagnostics, not a substitute for explicit safe
  fields.
- expected fallback/retry paths log at debug; degraded or user-actionable failures at
  warn; unexpected local IO/storage/protocol/setup failures at error; lifecycle
  actions at info. cancellation is not logged as failure, and repeated background
  connection retries log once per outage.

## Consequences

- the log explains the failed operation and cause without leaking untrusted payloads
  or duplicating the same failure at each layer.
- lower-layer error types stay small and user-copy mapping stays separate from
  diagnostics; tests that assert failures can focus on typed variants.

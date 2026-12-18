# 0017: nested playback errors

## Context

`PlaybackError` had grown into one flat enum covering extraction, cookie sources,
private directories, command execution, proxy networking, and track selection. every
new failure added a variant to that union and an arm to `app::text`, even though only
one domain ever produced it.

## Decisions

- keep one top-level `PlaybackError` for the `resolve` boundary, but nest the variants:
  `Cookies(CookieSourceError)`, `Extraction(ExtractionError)`, `Proxy(ProxyError)`,
  `Tracks(TrackError)`, plus `VideoId`, `Cancelled`, and `Command(CommandError)`.
- construction stays in the producing module (`stream/cookies.rs`, `extract.rs`,
  `proxy/server.rs`, `tracks.rs`) and `From` conversions keep `?` usable.
- `app::text` matches the outer domain and delegates to a helper per inner enum, so a
  new cookie, proxy, or track failure stays local to its module.
- `CommandError` stays platform-level; playback helper failures map through
  `text::playback::command`, and the in-app session keeps its own user-facing
  failures in `text::cookies::cookie_failure`.

## Consequences

- adding a failure in one domain no longer touches the other domains' enums; the text
  table mirrors the same nesting.
- call sites that pattern-match `PlaybackError` must go one level deeper; tests already
  observe the rendered messages, so this stayed contained.

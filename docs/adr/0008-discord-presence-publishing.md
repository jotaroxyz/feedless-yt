# 0008: discord presence publishing

## Context

discord renders activity types and assets by its own rules, throttles SET_ACTIVITY,
and treats timestamps as a live progress bar. the app publishes from a worker that
must not block the ui thread.

## Decisions

- activity types: Playing = 0, Watching = 3. older GameSDK docs list Watching = 2,
  which current clients render as Listening.
- state dots cycle every four seconds. discord throttles SET_ACTIVITY (~15 s per
  client in practice), so rapid text-only changes queue behind the throttler and make
  every later swap lag; the dots are cosmetic.
- an immediate send between throttled ones happens only on an identity change:
  type, details, state with dots stripped, assets, timestamps *presence*, or
  instance differ. timestamps *values* and dot-only state changes are cosmetic.
- paused activities omit timestamps entirely. rebuilding the same paused snapshot is
  therefore byte-identical and the dedupe suppresses resends, while play/pause still
  differs by timestamp presence.
- playing anchors keep the progress bar; a finished position ends the bar at report
  time.
- external thumbnails are dropped because current clients reject `mp:external`; the
  static theme logo is the large image and the padded theme logo the small image.
- main-state precedence is Sleeping, then In settings, then Scrolling. the main
  large_text is the theme hover text in every main state; sleeping adds the moon
  small image with `Idle`.
- elapsed time starts when presence is enabled, not when the app or login started.
- activity text is truncated to 128 bytes on char boundaries.
- app-id discovery runs once per enable; retrying file io on the ui thread every 30 s
  is not worth it, and the discovery stamp records the attempt.
- dropping the handle sends a best-effort null; a failed handshake terminates its
  blocked reader thread before retrying, otherwise every attempt leaks a thread.
- discord's ready dispatch arrives as `cmd:"DISPATCH", evt:"READY"`; a bare
  `cmd:"READY"` must not mark the connection ready.
- windows named pipes have no std read timeout, so polling uses `PeekNamedPipe`:
  it reports buffered bytes and fails once the peer closed.

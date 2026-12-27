# 0003: player ipc protocol

## Context

the player page is local html evaluated inside a child webview. ipc carries transport
state both ways, and the child must be treated as untrusted input even though it is
served by the app.

## Decisions

- a trusted page is exactly `http://127.0.0.1:<port>/<40 alnum>/`, compared as the
  full string. no userinfo, query, fragment, other host, or other scheme.
- navigation is confined to the same document (fragment ignored); new windows are
  denied, the webview is incognito, and browser accelerator keys are off.
- page to rust messages are `feedless:*` strings over `window.ipc.postMessage`;
  rust to page messages are `window.feedlessSet*` scripts.
- the wire version is 1 with no version bytes on the wire. unknown versions are
  rejected whole, never partially parsed; bodies are bounded before parsing.
- the flagless `feedless:progress:p:d` form is accepted for compatibility, while
  `encode` always emits the canonical `:1`/`:0` flag the page sends.
- `SetFullscreen` and `SetPopupPaused` are rust-originated only; `decode` never
  yields them.
- `Alt+Enter` is handled on both sides because either may hold focus. whichever side
  receives it syncs the other through `feedlessSetFullscreen`, so both converge on
  one state.
- the ipc handler is the only producer of player events and `Player::drain_events`
  the only consumer, keeping report order.
- user-visible playback failures are fixed strings (`PLAYBACK_ERROR`); page text
  never reaches the user.
- egui rects are in points including app zoom, while wry logical coordinates
  include only os scaling, so bounds and the region conversion multiply by
  `zoom_factor`. the region itself is in physical pixels relative to the view
  origin, scaled by the window dpi.

## page transport

- `feedlessSetPopupPaused` is installed as a webview initialization script and the page
  starts from `window.__feedlessPopupPaused`, so a pause requested before the page
  script runs is not lost.
- a popup holds playback: it pauses the streams and resumes only a stream that was
  wanted. the window is never hidden to stop the video.
- the page dims itself and makes the stage inert under a modal, because egui paint
  cannot cover the native child.
- a cancelled play attempt during pause, seek, or buffering is expected, not a
  failure. a new `loadstart`/`emptied` supersedes any pending seek, and terminal
  `ended`/`error`/`abort` always clear the buffering spinner.
- a rapid second quality switch inherits the first switch's intent instead of
  sampling the aborted load's transient paused state. the separate audio track is
  frozen during the video reload and realigned when the new track seeks; a failed
  load rolls back to the previous track. audio switching follows the same rollback
  rule, and playback speed is reapplied on both elements after any track load.
- quality, audio, subtitle, and speed controls share one menu; the audio, quality,
  and subtitle buttons hide when there is no choice. subtitle tracks are created as
  `<track>` elements and are enabled through their TextTrack mode; the native caption
  display is raised 24px from the player edge so centered captions keep bottom padding.

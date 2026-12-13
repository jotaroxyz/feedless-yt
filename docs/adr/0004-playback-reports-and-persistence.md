# 0004: playback reports and persistence

## Context

the native player reports progress, volume, fullscreen, and errors through one ipc
channel at html5 event rate. the app persists watch progress and drives presence
from those reports, and egui never sees input that lands inside the webview.

## Decisions

- reports are one ordered queue, drained once per app pass. the newest report per
  kind wins and acts; superseded reports in the same pass do not. a playback error
  ends the pass, because later reports belong to a player that no longer exists.
- the progress anchor is seeded paused when a stream starts, so extraction and
  buffering do not run the presence clock; the first playing report anchors elapsed
  time.
- the poll path anchors every report but saves only when the 30 s autosave is due.
  close, video switch, playback error, and app exit always flush. a video switch
  flushes progress and volume from one drain.
- the progress job is kept after its reply is read because its token also guards the
  served media. tearing media down can block on upstream reads, so it is dropped on
  a separate thread instead of joined on the ui thread.
- webview input is invisible to egui, so player progress reports are the only sign
  of watching activity and refresh the afk clock. returning to the feed is activity
  too.
- `PLAYBACK_ERROR` is the fixed user-facing playback failure sent when the page
  reports one.

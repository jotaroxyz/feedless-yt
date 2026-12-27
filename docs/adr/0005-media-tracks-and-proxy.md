# 0005: media tracks and proxy

## Context

yt-dlp offers many formats for one video; the page can only play one video element
and one audio element. googlevideo throttles concurrent range requests from one
client, and reqwest/hyper responses do cleanup work when dropped.

## Decisions

- expose every supported format at a distinct resolution/fps, best first. duplicate
  codecs at one size collapse to the preferred (AVC/mp4) format even against a
  higher-bitrate VP9 track, so the menu stays short.
- fps up to 30 shares one label and therefore one track.
- the default track is the highest at or below the monitor's native short side
  (tracks are best-first, so the first fit wins); if every track exceeds it, the
  lowest; unknown monitor or unknown dimensions fall back to the best track. the
  short side of a portrait track is its width.
- audio formats are grouped by language; descriptive tracks are excluded, the
  original track (preference 10 or an original format note) wins its language and
  sorts first, and the remaining languages sort by normalized label. every language
  track is served with the original as the default (`audio`, then `audioN`); labels
  fall back to the language code when a format note only carries quality words.
- subtitles come from yt-dlp's manual `subtitles` and `automatic_captions`
  entries (vtt with direct https URLs), including auto-translated `tlang`
  languages. manual languages win their language slot, automatic entries are
  labeled auto-generated or auto-translated, duplicate urls collapse, and the
  subtitle control hides only when neither source has captions. the proxy fetches
  them without cookies, bounded and cancellable, and serves `text/vtt` with cue
  placement settings stripped so native captions stay centered at the bottom;
  subtitles start off until selected.
- a 403 is retried once immediately and once more after a six-second
  cancellation-aware cooldown: long streams draw throttling 403s under concurrent
  range requests, the immediate retry covers transient ones, the delayed retry the
  throttled case.
- upstream requests always carry a bounded Range: googlevideo answers open-ended
  (`bytes=n-`) and missing ranges with 403, so the proxy caps open-ended ranges at a
  fixed chunk and requests the first chunk when the page sends none.
- extraction runs yt-dlp with `youtube:player_client=default,-visionos,mweb`: the
  visionos client returns urls without `n` that googlevideo serves only up to 1 MiB
  before 403, so excluding it keeps extraction on playable formats; `mweb` provides a
  playable 360p combined fallback when the tv client is challenged.
- when a cookie-bearing extraction falls back to combined-only formats, retry once
  without cookies and keep the guest result if it restores a separate audio stream:
  rotated account cookies push the tv client into the challenge path while guest
  extraction still returns the adaptive tracks.
- proxy worker threads enter the tokio runtime context, because dropped
  reqwest/hyper responses spawn cleanup (notably HTTP/2 stream resets) that panics
  outside a reactor.
- an error after response headers closes the connection; a second response is never
  appended.
- upstream requests are https-only, no proxy, bounded connect/read with no total
  timeout, with the private cookie jar and a media-url redirect policy. the policy
  lives in `stream` because it needs `tracks::allowed_url`; `platform::net` owns only
  the blocking presets.
- cookie names and the `proxy` request-header names share the http token grammar.

## external tools

- yt-dlp and the windows system tools resolve beside the executable first, then only
  from absolute PATH entries. windows' executable search also includes the working
  directory, which must not be able to supply the binary.
- after the main process exits, its tree is terminated before the reader threads
  join, because descendants can retain pipe handles.
- blocking presets in `platform::net` keep the timeout, connect-timeout, and
  redirect policy of the call sites they replaced; they are not harmonized without
  reviewing every site.

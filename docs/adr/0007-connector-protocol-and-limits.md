# 0007: connector protocol and limits

## Context

the chromium extension and the native host speak length-prefixed json over native
messaging, and both sides enforce the same bounds in different languages.

## Decisions

- `worker.js` mirrors `HOST_NAME`, `COOKIE_COUNT_LIMIT`, and `MESSAGE_LIMIT` from
  `cookies/bridge/protocol.rs`; `worker.test.cjs` parses those rust definitions as
  text and fails when the literals drift.
- `COOKIE_COUNT_LIMIT` is compile-time asserted equal to `netscape::COUNT_LIMIT`, so
  the extension cap and the netscape serializer cannot diverge.
- serialization rejects shapes the cookie store cannot hold: a session cookie with an
  expiry, or a host-only cookie carrying a domain attribute.
- replies from cancelled or timed-out requests are discarded, so they cannot satisfy
  a later request; a partial native frame cannot hold a playback request open beyond
  the request timeout.
- the native host writes only framed json to stdout and never logs or renders text;
  stderr is its diagnostic channel.
- shell launches are detached; windows needs no child reaper for them.
- reading `chrome.runtime.lastError` consumes the browser diagnostic without logging
  it; it must be read to keep the extension log silent.
- a periodic alarm recovers from a native-host crash or machine sleep.
- the shared framing loops (`platform::framing`) retry `WouldBlock`/`TimedOut` after
  the caller's delay and `Interrupted` immediately; `wait` errors propagate and
  `write_exact` does not flush. callers keep their own limits and timeouts.

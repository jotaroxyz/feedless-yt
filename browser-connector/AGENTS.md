# Purpose

- browser-side YouTube cookie acquisition for native playback.

## Ownership

- `manifest.json` fixes the Chromium extension identity and permissions; `worker.js` owns native messaging and fresh cookie snapshots.
- `worker.test.cjs` owns synthetic browser protocol tests; `README.md` owns one-time installation and repair instructions.
- [../src/AGENTS.md](../src/AGENTS.md) owns the native host, registration, cookie validation, and yt-dlp integration.

## Local Contracts

- use only `cookies`, `nativeMessaging`, `alarms`, and YouTube host permissions; no content scripts, remote code, persistent cookies, or browser-wide cookie enumeration.
- keep the manifest public key and native host allowed origin consistent. the private signing key is unnecessary for unpacked installation and is not retained.
- connect to `com.feedless_yt.cookies`, send the versioned hello, and answer only bounded correlated cookie requests with a fresh `cookies.getAll` call. before the first snapshot on each native port, make one best-effort background GET to `https://www.youtube.com/` with included credentials, no-store caching, redirects disabled, and a five-second abort deadline; discard the response body and continue to the cookie read on any preflight failure. keep one active read and the latest pending replacement per connection; cancellation must not drop the next playback request.
- keep connector activity invisible: do not open a YouTube tab, navigate browser UI, play/autoplay video, or create watch/history events. the preflight may initialize existing cookies but cannot sign in or guarantee YouTube accepts a session. users still load the unpacked extension once and sign in to YouTube in the selected profile themselves.
- return only unpartitioned YouTube cookies from this profile's regular cookie store. preserve host scope, path, security flags, session state, and integer expiry; never print cookie values.
- keep the worker's `COOKIE_LIMIT`/`MESSAGE_LIMIT` equal to `cookies/bridge/protocol.rs`; `COOKIE_COUNT_LIMIT` is compile-time asserted against `cookies::netscape::COUNT_LIMIT` and `worker.test.cjs` compares both worker literals to the Rust constants.
- reconnect after browser startup, native-host failure, or extension reload through the alarm and startup hooks. loading the unpacked extension remains a one-time browser action.

## Work Guidance

- use plain JavaScript and built-in Node test tools; no package manager or bundling step.
- code carries no explanatory comments; decisions live in [../docs/adr/README.md](../docs/adr/README.md).

## Verification

- `node --test browser-connector/worker.test.cjs` checks permissions, identity, snapshots, protocol limits (including the numeric mirrors), and reconnection with synthetic cookies.
- real signed-in extraction requires the extension loaded in the user's chosen browser profile and an eligible signed-in session. the preflight only attempts best-effort cookie initialization.

## Child DOX Index

- none.

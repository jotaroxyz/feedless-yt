# Purpose

- browser-side YouTube cookie acquisition for native playback.

## Ownership

- `manifest.json` fixes the Chromium extension identity and permissions; `worker.js` owns native messaging and fresh cookie snapshots.
- `worker.test.cjs` owns synthetic browser protocol tests; `README.md` owns one-time installation and repair instructions.
- [../src/AGENTS.md](../src/AGENTS.md) owns the native host, registration, cookie validation, and yt-dlp integration.

## Local Contracts

- use only `cookies`, `nativeMessaging`, `alarms`, and YouTube host permissions; no content scripts, remote code, persistent cookies, or browser-wide cookie enumeration.
- keep the manifest public key and native host allowed origin consistent. the private signing key is unnecessary for unpacked installation and is not retained.
- connect to `com.feedless_yt.cookies`, send the versioned hello, and answer only bounded correlated cookie requests with a fresh `cookies.getAll` call. keep one active read and the latest pending replacement per connection; cancellation must not drop the next playback request.
- return only unpartitioned YouTube cookies from this profile's regular cookie store. preserve host scope, path, security flags, session state, and integer expiry; never print cookie values.
- reconnect after browser startup, native-host failure, or extension reload through the alarm and startup hooks. loading the unpacked extension remains a one-time browser action.

## Work Guidance

- use plain JavaScript and built-in Node test tools; no package manager or bundling step.

## Verification

- `node --test browser-connector/worker.test.cjs` checks permissions, identity, snapshots, protocol limits, and reconnection with synthetic cookies.
- real signed-in extraction still requires the extension loaded in the user's chosen browser profile.

## Child DOX Index

- none.

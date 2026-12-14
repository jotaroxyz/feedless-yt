# 0016: application state ownership and feature layering

## Context

the application layer grew one flat `FeedlessApp` struct: account data, feed
catalog, playback, presence, modal flags, worker wiring, and paths sat side by side,
and each feature module was an `impl FeedlessApp` block. adding a feature meant
editing many unrelated lifecycle methods, and every module could mutate every field.

## Decisions

- `Workspace` (`app/workspace.rs`) owns account/content state: OAuth client, session,
  profile, subscription catalog, selection, videos, watch history, and progress. its
  `restore`/`local_state`/`reset_account`/`prune_selection` methods are the only
  mapping between that state and `LocalState`, so persisted data changes stay in one
  module.
- `Work` (`app/work.rs`) owns background-work state: active job, event/profile
  receivers, feed cancel token, and coalesced feed-refresh demand. `begin`/`begin_feed`
  install receivers, `finish`/`end` release the active job, `cancel_feed` releases the
  feed job, and the demand helpers keep the rules out of call sites. `CancelToken` and
  `Job` live beside it.
- `Page` (`Login`, `Feed`, `History`, `Player`) is the single navigation state.
  presence, F5 gating, header back affordance, and central-panel margins read it,
  instead of combining `Screen`, `watch_history_open`, and `playback.is_some()`.
- `FeedlessApp` remains the shell that ties the groups together and exposes the
  feature submodules; it does not gain per-feature fields. a new feature adds a group
  or extends an existing one, not the shell.
- host capabilities stay in `platform`: subprocess capture, timeouts, cancellation, and
  system-tool lookup in `platform/process.rs`; the named-browser table and
  default-browser probe in `platform/browser.rs`. `playback` and `cookies::bridge` both
  consume those instead of one domain exporting process helpers to the other.

## Consequences

- groups are visible inside `app` (`pub(super)` fields) for rendering and coordination,
  so this is state ownership, not strict encapsulation. feature modules still cross
  groups deliberately, but the place to add state is unambiguous.
- persistence and job-transition code now has one owner each; new features should
  extend those owners before touching the shell.

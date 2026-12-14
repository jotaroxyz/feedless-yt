# 0013: workers and cancellation

## Context

every network, extraction, and connector operation runs off the ui thread, results
can arrive after the work was replaced, and tests must exercise the production path.

## Decisions

- `Services` holds the subscription, login, and (windows) cookie worker slots as
  `Option<Arc<dyn Fn..>>`. an empty slot starts the real worker at its call site, so
  production and test code paths stay identical; a test fakes only the slot it
  exercises.
- `CancelToken` is a shared atomic flag. dropping the token cancels, and `shared()`
  hands the same flag to the thread so late results stay rejectable after the owner
  is gone.
- `Work` owns the running job set: `begin`/`begin_feed` install the event receiver and
  active job, replacing any previous event receiver and dropping its pending replies;
  `finish`/`end` release it, `cancel_feed` releases only a feed job, and `feed_refresh`
  coalesces refresh demand across login/subscription work.
- `active` tracks the one user-visible login/import/feed/logout job. profile refresh,
  feed enrichment, playback resolution, and cookie probes run independently and are not
  represented there.
- a one-shot reply is a `Job`: cancel token plus reply channel. `take_reply` reads the
  reply once and releases the receiver while the job keeps the token for longer-lived
  work; a worker that stops without replying yields the caller's disconnected value.
- `spawn_worker` wakes the ui when the worker finishes. work that publishes earlier
  results (rss before enrichment) requests its own repaint; cancellation stays with
  the caller's token.
- stale results are rejected by identity: feed results by owner/current selection,
  profile results by current session.
- work with no cancellation passes no flag instead of an inert one.

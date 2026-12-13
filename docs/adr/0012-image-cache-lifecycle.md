# 0012: image cache lifecycle

## Context

thumbnails arrive from the network while the ui must never block, urls come and go
with the feed, and the cache must stay bounded.

## Decisions

- one memory-only cache per egui context. a second cache would duplicate textures and
  workers.
- `get` queues a missing url without blocking. pending, failed, and temporarily
  unqueued urls all return `None`.
- results are matched by job identity, not only url: a removed url may have been
  requested again before its old result arrived.
- the cache is bounded by `MAX_CACHED_IMAGES`, evicting the oldest entries.
- `retain` keeps the current feed/profile urls, including images not presently drawn.
  removed failures become retryable again; removed pending results are discarded.
- the worker is detached: no join on drop, because closed channel endpoints wake it
  and an active fetch times out. if spawning fails, the disconnected job channel
  leaves urls retryable.
- tests inject the channels instead of a worker, so they make no network requests.

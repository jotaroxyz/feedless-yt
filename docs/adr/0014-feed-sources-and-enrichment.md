# 0014: feed sources and enrichment

## Context

a channel's videos-only feed is available through a playlist rss endpoint whose id
differs by one prefix; metadata (duration, views) needs one more request per video.

## Decisions

- read the channel's UULF uploads playlist rss, which contains its videos without
  shorts or live streams. no duration guessing and no mixed-feed fallback. parse the
  entry's `media:statistics` views attribute when present as the initial view count.
- publish rss results before metadata enrichment starts, so a slow enrichment never
  delays the feed. RSS view counts still show on cards when enrichment is unavailable
  or delayed.
- enrichment runs serially behind one gate, is cooperatively cancellable with the
  channel groups, and never reaches the user: a failed enrichment only ends that
  operation. merge metadata by video id.
- subscription objects are required to be objects: serde also accepts positional
  arrays for structs, which is not the data api shape.
- watch history lists most recent first and prefers fresh feed metadata over the
  stored snapshot when the video is still in the feed.
- player recommendations sort latest first (published descending, video id ascending
  on ties, matching `model::sort_videos`): up to two from the current channel, then
  up to ten from other channels, excluding the playing video.
- a page `Refresh` report calls `load_feed` directly; `load_feed` guards its own
  work, so repeated reports are harmless.

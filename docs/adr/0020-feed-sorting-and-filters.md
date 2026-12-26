# 0020: feed sorting and filters

## Context

the cached feed already follows the channels selected in Settings; narrowing what is
shown without changing that selection or refetching needs a separate view state.

## Decisions

- `FeedOptions` in [data/model.rs](../../src/data/model.rs) owns sort, upload-date, and
  excluded-channel state as transient `Workspace` state. it is not persisted; logout
  resets it, channel removal prunes exclusions, and newly selected channels start
  included.
- sorting and filters run client-side over the cached `For you` list only. the watch
  history shelf and page keep their watch order and are not filtered.
- sort comparators are stable: newest/oldest compare timestamps and most-viewed compares
  optional view counts (missing last), preserving feed order on equal keys. source and
  cache ordering still uses `sort_videos` with its video-ID tie breaker.
- upload-date bounds are UTC. the recent presets are rolling windows relative to render
  time, while `Last year` is the previous UTC calendar year (Jan 1 through Dec 31),
  excluding the current year. custom range is a dual-handle day slider bounded by the
  oldest and newest cached video upload dates, inclusive at both ends and clamped so
  from <= to. bounds store optional dates and compare as inclusive day start through
  next-day exclusive end; a handle left at a domain edge stays open so new videos extend
  that side.
- the toolbar controls (`feed_sort`, `feed_channels`, `feed_date`) sit between the
  `For you` heading and grid, wrapping into 1/2/3 fixed-height rows by available width
  so the virtualized feed prefix stays deterministic. channel selection is a
  multi-select exclusion list with an `All channels` reset; filtered-empty state is
  distinct from having no videos and keeps the history shelf visible.

## Consequences

- changing filters never triggers `load_feed`, subscriptions, or metadata enrichment;
  Settings remains the only owner of fetched channel selection.
- filter state disappears on restart by design, matching other transient view state
  rather than growing `preferences.json` or `state.json`.

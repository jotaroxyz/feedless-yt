# architectural decision records

non-obvious decisions that code cannot show. each record states the constraint or
trade-off behind the current implementation. records are the place for *why*; the
code stays free of narration, and [AGENTS.md](../../AGENTS.md) files keep the
*what*.

| record | covers |
| --- | --- |
| [0001](0001-modal-stack-and-page-blocking.md) | modal levels, backdrop ordering, page blocking |
| [0002](0002-native-player-window-clipping.md) | native child region clipping, fullscreen |
| [0003](0003-player-ipc-protocol.md) | trusted page, wire format, fullscreen sync |
| [0004](0004-playback-reports-and-persistence.md) | player event queue, autosave, progress anchors |
| [0005](0005-media-tracks-and-proxy.md) | track and subtitle selection, 403 retries, proxy threading |
| [0006](0006-remembered-cookie-session.md) | DPAPI session cache, probe and fallback rules |
| [0008](0008-discord-presence-publishing.md) | activity types, dots, priority change, timestamps |
| [0009](0009-egui-passes-and-tests.md) | egui pass model and the rendering test harness |
| [0010](0010-persisted-data-and-secrets.md) | serde compatibility, config precedence, private dirs |
| [0011](0011-ui-metrics-and-layout.md) | design tokens, spacing relations, scroll gutters |
| [0012](0012-image-cache-lifecycle.md) | bounded image cache, worker lifetime, test seams |
| [0013](0013-workers-and-cancellation.md) | worker slots, cancel tokens, stale results |
| [0014](0014-feed-sources-and-enrichment.md) | UULF feed source, publish order, enrichment |
| [0015](0015-windows-subprocess-tree-containment.md) | subprocess job objects and their assignment window |
| [0016](0016-app-state-and-feature-layering.md) | `Page`/`Workspace`/`Work` ownership and platform capabilities |
| [0017](0017-nested-playback-errors.md) | nested playback error domains and the text mapping |
| [0018](0018-in-app-youtube-session.md) | WebView2 sign-in popup chrome, cookie snapshot, one-sign-in login |
| [0019](0019-usage-time-limit.md) | opt-in session time limit, reminder modal, re-arm rules |
| [0020](0020-feed-sorting-and-filters.md) | feed sort order, channel and upload-date filters, toolbar layout |
| [0021](0021-diagnostic-logging-boundaries.md) | origin-boundary structured logging and safe diagnostic fields |

adding a comment must mean adding a record here; durable rules belong in the
nearest `AGENTS.md` instead.

# maintenance plan

- [x] batch 1: workflow and data integrity (audit 1, 2, 3, 5, 6)
  - explicit foreground job state and deferred feed refresh after subscription import
  - separate revocation warnings from retryable local logout cleanup
  - validate subscription pages before replacing saved selections
  - one account-data reset; preserve preferences and configuration
  - stop cancelled RSS refreshes before starting another channel group
- [x] batch 2: module boundaries and runtime configuration (audit 4, 10)
  - move models, authentication, youtube access, storage, theme, app coordination, and rendering to cohesive modules with their tests
  - discover the oauth client beside the executable, with a development fallback
- [x] batch 3: ui contracts (audit 7, 8, 9)
  - share card measurements between rendering and virtual layout
  - identify profile menu actions explicitly
  - locate test controls through recorded response identities and rectangles

preserve cache formats, credential boundaries, keyboard access, feed virtualization, player behavior, and stale-result protection. add no dependencies.

each batch: implementation, formatting, locked tests, strict all-target clippy, independent review, commit. final verification also includes a locked release build. live google oauth and interactive WebView2 require manual verification.

batch 1: approved after identifier-validation correction; 103 tests, formatting, and strict clippy passed.
batch 2: independently approved; all 103 prior tests retained, 114 tests passed, formatting, strict clippy, and release build passed.
batch 3: independently approved; all 114 prior tests retained, 118 tests passed, formatting, strict clippy, and release build passed.

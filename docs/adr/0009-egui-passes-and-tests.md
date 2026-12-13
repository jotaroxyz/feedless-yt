# 0009: egui passes and tests

## Context

egui runs a pass, may discard it, and keeps two passes of widget rects. the rendering
tests drive real frames, so they must match that model or they assert stale geometry.

## Decisions

- `read_response` reports the older of the two kept passes while hit-testing uses the
  newer one. the harness replays a frame without its events to move the observed pass
  into the slot reads use. the settings variant also avoids advancing time, so a fade
  does not move.
- geometry changes (card size, scroll clamp) land in the following pass. tests settle
  with repeated passes; the settle helper yields between passes instead of sleeping a
  fixed span.
- one egui context and one app per test where sharing would rebuild the font atlas or
  re-decode the bundled header logo for every combination.
- a freshly focused widget eases into view over several frames, so tab-order tests
  render until the scroll offset settles.
- a sizing pass registers the same widget identities as a rendered one.
- interaction is resolved from the previous pass's widget rectangle
  (`read_response` in the shared button helper), which is why buttons can paint hover
  visuals for the pass that registered them.
- test fixtures use deliberately invalid ids: they keep click tests away from every
  playback backend and worker tests off the network.
- frames whose widget set changed need one settle frame before hover/clip assertions.
- `card_id` is built from the video id alone, independent of the surrounding `Ui`, so
  a test reads the card egui actually laid out.
- `control`/`fully_visible` rely on egui clipping a widget's interaction rect to the
  surrounding clip rect: an untouched interaction rect means the control was fully
  inside it.
- `completed_setup` marks the post-setup state, because the first-run cookie modal
  correctly disables the header and page these tests drive directly.
- the player page tests queue media events and defer play promises to reproduce
  native transport races.

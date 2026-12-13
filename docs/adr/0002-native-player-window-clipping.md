# 0002: native player window clipping

## Context

the player is a child webview window. egui clips by repainting; it cannot clip a
child window, and hiding the child interrupts html5 playback. modals and the profile
menu overlay the app, so parts of the child must disappear without stopping media.

## Decisions

- clip the child with `SetWindowRgn` instead of hiding it: hiding interrupts playback.
- the region is `bounds ∩ clip` minus the popup occlusion rects, converted to
  physical pixels relative to the view origin. multiple pieces are combined with
  `RGN_OR`; an empty intersection becomes a zero-size region.
- `clip` is the app rect below `HEADER_HEIGHT`, or the whole screen while fullscreen,
  so the page slides under the header instead of painting over it.
- popup rects grow by 8 points for frame/shadow edges and are unioned across settings,
  the cookie popup, and the profile menu.
- a modal pauses the media; the profile menu does not. either way the child stays
  visible, so an occluded or hidden webview never interrupts playback.
- fullscreen renders only the player page plus popups; leaving fullscreen restores
  the header and returns the fullscreen flag to the page.
- the page stage keeps `RADIUS_MD` corners (matching the feed thumbnail) outside
  fullscreen and is square inside it.

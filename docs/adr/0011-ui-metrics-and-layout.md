# 0011: ui metrics and layout

## Context

spacing, type, radii, and scroll gutters must agree between the feed, the player page,
and the settings popup; several values are expressed relative to egui defaults so
palette or style changes do not desynchronize them.

## Decisions

- `design/tokens.rs` holds the spacing scale, type scale, component sizes, radii, and
  motion durations shared by `theme` and `app::ui`. their values are the literals they
  replaced, so extracting them changed no layout.
- `MOTION_HOVER` drives hover and control-state interpolation; `MOTION_SETTINGS_FADE`
  is the settings open/close fade and is not shared with hover.
- buttons use twice egui's default padding and three times its default widget
  rounding, with no resting border. hovered and active keep the accent stroke, which
  is also the keyboard focus ring.
- weak text is derived from `widgets.noninteractive.weak_bg_fill`, which egui blends
  toward; it must be set explicitly per palette.
- the feed scroll area spans the full window width, so its scrollbar hugs the window
  edge while the content stays capped and centered with the gutter reserved. the
  player page does the same.
- the player page scrolls as one area, so the player moves with the page. the media
  keeps 16:9 and the title/channel reserve includes a retry button when shown.
- the history shelf holds cards only, without a scrollbar; overflow puts a Show-all
  button in the last visible slot. the feed reserves that row and both headings, the
  full-page history only its own heading. Watch history headings place a compact
  right-aligned Clear history control inside the heading row without moving cards.
- settings toggles use a fixed 44x24 interaction footprint rather than the full
  column width; the right column stacks the Discord switch and the Time limit switch
  with its minutes field.
- the watched bar keeps the thumbnail radius at its bottom corners; the bottom-right
  corner is square only while the bar is partial.
- card text heights round wrapped rows up, because egui rounds a single-row galley to
  the nearest ui point.
- abbreviated counts switch units where rounding at the lower unit would reach
  1000 (999_950 rather than 999_999).
- thumbnails use `mqdefault`: youtube's legacy 4:3 variants can contain padding,
  this one is widescreen.
- a profile-menu row reserves icon space with `leading_space` instead of a separate
  icon widget, so the accessible button label stays the row text.
- the player page's below-media reserve is 58 points (7 gap, title, 9 gap, 42
  channel row) plus 36 when the retry button is shown.
- pointer-driven control changes and menu selections release the control's focus so
  auto-hide re-arms; keyboard changes keep focus and keep the controls visible. the
  player controls fade after 1.5 seconds of playback inactivity.

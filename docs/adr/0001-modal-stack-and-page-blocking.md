# 0001: modal stack and page blocking

## Context

two modal levels can be up at once: settings and, on windows, the connect-your-browser
popup opened from settings. egui paints by layer order, so a naive second backdrop
would dim the page twice and the first window would sit above the second backdrop.

## Decisions

- each level draws a full-screen click-blocking backdrop, then its window above it.
- base level: backdrop `Order::Middle`, window `Order::Foreground`. raised level:
  backdrop `Order::Foreground`, window `Order::Tooltip`. the raised backdrop is
  created after the base window, so it dims that window instead of the page behind
  both, and its own window stays above every foreground shape.
- a popup opened from another visible modal uses the raised level; otherwise base.
- the settings closing fade still counts as modal: the page receives no input until
  `settings_visibility` reaches zero.
- the profile menu is not a modal. it blocks page shortcuts like a modal but never
  pauses playback and never counts as `modal_visible`.
- a raised popup disables settings' controls without egui's disabled-color tint
  (`UiBuilder::disabled`, not `ui.set_enabled`), so the dimmed window does not
  double-dim its own content.
- the page behind a modal keeps painting but receives no input.
- `ModalSizing::Fixed` takes a caller-measured position and size;
  `ModalSizing::Centered` takes a width and lets the content set the height, so the
  popup re-centers when a worker result lands.
- the settings fade animation is seeded closed before the first opening; the update and
  the popup share one animation tick, so the popup never renders a tick behind.

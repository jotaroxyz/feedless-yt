# 0019: usage time limit

## Context

users can opt into a self-imposed usage limit with a reminder to turn the app off.
the limit should stay a reminder rather than an enforced lockout, and it must not
introduce a reset-prone daily ledger or block the existing modal and playback rules.

## Decisions

- `preferences.json` stores `time_limit_minutes: Option<u32>` (absent/null is off);
  enabling in Settings defaults to 30 minutes and values clamp to 1..=1440.
- the timer counts app-open wall time since launch in a `TimeLimitState` group; it is
  not persisted across launches, so each run gets a fresh session window. logout
  resets the preference and reminder state with the rest of the preferences.
- when enabled, the poll schedules one repaint for the remaining time instead of
  polling; reaching the limit opens the reminder once. dismissing records that the
  session was reminded, changing the limit or disabling/re-enabling re-arms it, and
  disabling closes any open reminder.
- the reminder is a modal like Settings: it blocks page input, pauses/dims playback,
  and region-clips the native child. it opens over Settings when Settings is visible
  and offers `Close app` and `Dismiss`. on Windows a visible sign-in session renders
  first and the reminder waits until it closes.
- Settings live-saves the switch and minutes field through the preference worker;
  the reminder cannot be edited away while open because Settings is inert under it.

## Consequences

- the reminder is advisory: `Dismiss` lets the user keep using the app until the next
  launch or threshold change.
- counting wall time keeps the rule predictable and does not require writing usage
  timestamps or handling clock/date rollover.

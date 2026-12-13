// design tokens shared by `theme` and the `app::ui` renderer; point and
// second values, kept identical to the literals they replaced.

// spacing scale.
pub(crate) const SPACE_XS: f32 = 4.0;
pub(crate) const SPACE_SM: f32 = 8.0;
pub(crate) const SPACE_MD: f32 = 12.0;
pub(crate) const SPACE_LG: f32 = 18.0;
pub(crate) const SPACE_XL: f32 = 24.0;

// type scale; `FONT_SECTION` sizes the settings group headings,
// `FONT_HEADING` the feed/player/settings section titles.
pub(crate) const FONT_SMALL: f32 = 12.0;
pub(crate) const FONT_SECTION: f32 = 18.0;
pub(crate) const FONT_HEADING: f32 = 22.0;
pub(crate) const FONT_TITLE: f32 = 24.0;
pub(crate) const FONT_DISPLAY: f32 = 27.0;

// component sizes: avatars, the header logo, and the grid/settings caps.
pub(crate) const AVATAR: f32 = 42.0;
pub(crate) const LOGO_HEIGHT: f32 = 27.0;
pub(crate) const CARD_MIN_WIDTH: f32 = 260.0;
pub(crate) const SETTINGS_MAX_WIDTH: f32 = 720.0;
pub(crate) const SETTINGS_MAX_HEIGHT: f32 = 640.0;

// corner radii; `RADIUS_MD` is the thumbnail and player-stage radius.
pub(crate) const RADIUS_SM: f32 = 6.0;
pub(crate) const RADIUS_MD: f32 = 8.0;

// animation durations: hover and control-state interpolation, and the
// settings open/close fade.
pub(crate) const MOTION_HOVER: f32 = 0.18;
pub(crate) const MOTION_SETTINGS_FADE: f32 = 0.2;

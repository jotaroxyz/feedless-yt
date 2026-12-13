mod card;
mod feed;
mod header;
mod misc;
mod player;
mod settings;
mod support;

#[cfg(windows)]
pub(super) use super::CookieStatus;
pub(super) use super::{
    animated_button, content_rect, player_recommendations, settings_channel_row,
    settings_close_button, settings_window_frame, theme_swatch, with_scroll_hover,
};
#[cfg(windows)]
pub(super) use support::record_cookie_refresh;
#[cfg(not(windows))]
pub(super) use support::record_settings_input;
pub(super) use support::{
    record_card, record_channel, record_close, record_discord_toggle, record_progress_bar,
    record_rows, record_scroll, record_settings_scroll, record_show_all_button, record_theme,
    reset_settings_records,
};

// persisted user settings; `storage` owns their JSON I/O.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::design::theme::Theme;

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
pub(crate) enum CookieSource {
    #[default]
    DefaultBrowser,
    ConnectedBrowser,
    Chrome,
    Edge,
    Firefox,
    Brave,
    File(PathBuf),
    None,
}

#[cfg(windows)]
impl CookieSource {
    pub(crate) fn uses_connector(&self) -> bool {
        matches!(self, Self::ConnectedBrowser)
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) theme: Theme,
    pub(crate) cookies: CookieSource,
    // first-run browser connection setup finished; the popup gates on this.
    pub(crate) cookie_setup_completed: bool,
    // playback volume 0..=100; none until the user sets one in the player.
    pub(crate) volume: Option<u8>,
    pub(crate) discord_presence: bool,
}

impl Preferences {
    pub(crate) fn volume_percent(&self) -> u8 {
        self.volume.map_or(100, |volume| volume.min(100))
    }
}

#[cfg(test)]
mod tests {
    use super::{CookieSource, Preferences};
    use crate::design::theme::Theme;

    #[test]
    fn persisted_shape_and_defaults_are_stable() {
        assert_eq!(
            serde_json::to_string(&Preferences::default()).unwrap(),
            r#"{"theme":"dark-violet","cookies":"DefaultBrowser","cookie_setup_completed":false,"volume":null,"discord_presence":false}"#
        );
        // `#serde(default)` keeps older or partial files readable.
        let partial: Preferences = serde_json::from_str(r#"{"theme":"light-rose"}"#).unwrap();
        assert_eq!(partial.theme, Theme::LightRose);
        assert_eq!(partial.cookies, CookieSource::DefaultBrowser);
        assert_eq!(partial.volume_percent(), 100);
        let file: Preferences = serde_json::from_str(
            r#"{"cookies":{"File":"C:\\cookies\\synthetic.txt"},"volume":140}"#,
        )
        .unwrap();
        assert_eq!(
            file.cookies,
            CookieSource::File("C:\\cookies\\synthetic.txt".into())
        );
        assert_eq!(file.volume_percent(), 100);
        let lowered: Preferences = serde_json::from_str(r#"{"volume":37}"#).unwrap();
        assert_eq!(lowered.volume_percent(), 37);
    }
}

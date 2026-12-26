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

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) theme: Theme,
    pub(crate) cookies: CookieSource,
    pub(crate) volume: Option<u8>,
    pub(crate) discord_presence: bool,
    pub(crate) time_limit_minutes: Option<u32>,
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
            r#"{"theme":"dark-violet","cookies":"DefaultBrowser","volume":null,"discord_presence":false,"time_limit_minutes":null}"#
        );
        let partial: Preferences = serde_json::from_str(r#"{"theme":"light-rose"}"#).unwrap();
        assert_eq!(partial.theme, Theme::LightRose);
        assert_eq!(partial.cookies, CookieSource::DefaultBrowser);
        assert_eq!(partial.volume_percent(), 100);
        assert_eq!(partial.time_limit_minutes, None);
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
        let limited: Preferences = serde_json::from_str(r#"{"time_limit_minutes":45}"#).unwrap();
        assert_eq!(limited.time_limit_minutes, Some(45));
    }
}

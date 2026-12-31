//! What the user can change. Stored as JSON beside the history.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Keep watching from the notification area when the window is closed.
    pub keep_in_tray: bool,
    pub alerts: bool,
    pub gpu_warn_c: u32,
    pub drive_warn_c: u32,
    pub disk_free_percent: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { theme: Theme::System, keep_in_tray: false, alerts: true, gpu_warn_c: 85, drive_warn_c: 70, disk_free_percent: 10 }
    }
}

impl Settings {
    /// A damaged or hand-edited file must not stop the app from starting.
    pub fn from_json(text: &str) -> Self {
        let mut settings: Settings = serde_json::from_str(text).unwrap_or_default();
        settings.gpu_warn_c = settings.gpu_warn_c.clamp(60, 105);
        settings.drive_warn_c = settings.drive_warn_c.clamp(45, 90);
        settings.disk_free_percent = settings.disk_free_percent.clamp(1, 50);
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_files_fall_back_and_wild_values_are_limited() {
        assert_eq!(Settings::from_json("not json"), Settings::default());
        let s = Settings::from_json(r#"{"gpu_warn_c": 9000, "theme": "dark", "unknown": 1}"#);
        assert_eq!((s.gpu_warn_c, s.theme, s.alerts), (105, Theme::Dark, true));
    }
}

//! The fixed list of system commands. There is no way to pass a program, a
//! script or an address through it.
use async_trait::async_trait;

use crate::{ActOutcome, PlatformError};

/// A page of the system settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    /// Screens and scaling.
    Display,
    /// Sound.
    Sound,
    /// Bluetooth and devices.
    Bluetooth,
    /// Network overview.
    Network,
    /// Wi-Fi.
    Wifi,
    /// Installed apps.
    Apps,
    /// Notifications.
    Notifications,
    /// Power and sleep.
    Power,
    /// Storage.
    Storage,
    /// Background, colours and themes.
    Personalization,
    /// Privacy.
    Privacy,
    /// System updates.
    Update,
    /// Date and time.
    DateTime,
    /// Language and region.
    Language,
    /// About this computer.
    About,
}

impl SettingsPage {
    /// Every page with the name the agent uses for it.
    pub const ALL: [(&'static str, Self); 15] = [
        ("display", Self::Display),
        ("sound", Self::Sound),
        ("bluetooth", Self::Bluetooth),
        ("network", Self::Network),
        ("wifi", Self::Wifi),
        ("apps", Self::Apps),
        ("notifications", Self::Notifications),
        ("power", Self::Power),
        ("storage", Self::Storage),
        ("personalization", Self::Personalization),
        ("privacy", Self::Privacy),
        ("update", Self::Update),
        ("date_time", Self::DateTime),
        ("language", Self::Language),
        ("about", Self::About),
    ];
}

/// One system command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemCommand {
    /// Minimize the front window.
    Minimize,
    /// Maximize the front window.
    Maximize,
    /// Restore the front window.
    Restore,
    /// Put the front window on the left half of its screen.
    LeftHalf,
    /// Put the front window on the right half of its screen.
    RightHalf,
    /// Open a settings page.
    OpenSettings(SettingsPage),
    /// Set the volume, 0 to 100.
    SetVolume(u8),
    /// Mute the sound.
    Mute,
    /// Unmute the sound.
    Unmute,
    /// Play or pause media.
    PlayPause,
    /// Next track.
    NextTrack,
    /// Previous track.
    PreviousTrack,
}

impl SystemCommand {
    /// The names [`SystemCommand::parse`] accepts.
    pub const NAMES: [&'static str; 12] = [
        "minimize",
        "maximize",
        "restore",
        "left_half",
        "right_half",
        "open_settings",
        "set_volume",
        "mute",
        "unmute",
        "play_pause",
        "next_track",
        "previous_track",
    ];

    /// Reads a command and its value.
    ///
    /// # Errors
    /// Returns a message for the agent if the command, page or volume is not
    /// on the fixed list, or if a value is missing or not wanted.
    ///
    /// # Examples
    /// ```
    /// use hamnava_platform::SystemCommand;
    /// assert_eq!(SystemCommand::parse("set_volume", Some("30")), Ok(SystemCommand::SetVolume(30)));
    /// assert!(SystemCommand::parse("close", None).is_err());
    /// ```
    pub fn parse(command: &str, value: Option<&str>) -> Result<Self, String> {
        let plain = match command {
            "open_settings" => {
                let page = value.unwrap_or_default();
                return SettingsPage::ALL
                    .iter()
                    .find(|(name, _)| *name == page)
                    .map(|(_, page)| Self::OpenSettings(*page))
                    .ok_or_else(|| {
                        let names: Vec<_> =
                            SettingsPage::ALL.iter().map(|(name, _)| *name).collect();
                        format!("open_settings needs one of: {}", names.join(", "))
                    });
            }
            "set_volume" => {
                return value
                    .and_then(|value| value.parse::<u8>().ok())
                    .filter(|volume| *volume <= 100)
                    .map(Self::SetVolume)
                    .ok_or_else(|| "set_volume needs a whole number from 0 to 100".into());
            }
            "minimize" => Self::Minimize,
            "maximize" => Self::Maximize,
            "restore" => Self::Restore,
            "left_half" => Self::LeftHalf,
            "right_half" => Self::RightHalf,
            "mute" => Self::Mute,
            "unmute" => Self::Unmute,
            "play_pause" => Self::PlayPause,
            "next_track" => Self::NextTrack,
            "previous_track" => Self::PreviousTrack,
            _ => {
                return Err(format!(
                    "unknown system command; use one of: {}",
                    Self::NAMES.join(", ")
                ))
            }
        };
        // Models send an empty string for a value they leave out.
        if value.is_some_and(|value| !value.is_empty()) {
            return Err(format!("{command} takes no value"));
        }
        Ok(plain)
    }

    /// Whether the command acts on the front window.
    ///
    /// # Examples
    /// ```
    /// use hamnava_platform::SystemCommand;
    /// assert!(SystemCommand::Maximize.needs_window());
    /// assert!(!SystemCommand::Mute.needs_window());
    /// ```
    #[must_use]
    pub const fn needs_window(self) -> bool {
        matches!(
            self,
            Self::Minimize | Self::Maximize | Self::Restore | Self::LeftHalf | Self::RightHalf
        )
    }
}

/// Runs system commands.
#[async_trait]
pub trait SystemControl: Send + Sync {
    /// Runs `command`. Window commands act on `window_id`.
    ///
    /// # Errors
    /// Returns an error if the command needs a window and has none, or if the
    /// system refuses it.
    async fn run(
        &self,
        command: SystemCommand,
        window_id: Option<&str>,
    ) -> Result<ActOutcome, PlatformError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_name_parses() {
        for name in SystemCommand::NAMES {
            let value = match name {
                "open_settings" => Some("display"),
                "set_volume" => Some("100"),
                _ => None,
            };
            assert!(SystemCommand::parse(name, value).is_ok(), "{name}");
        }
        for (name, page) in SettingsPage::ALL {
            assert_eq!(
                SystemCommand::parse("open_settings", Some(name)),
                Ok(SystemCommand::OpenSettings(page))
            );
        }
    }

    #[test]
    fn unknown_commands_pages_and_values_are_refused() {
        for (command, value) in [
            ("close", None),
            ("shutdown", None),
            ("open_settings", None),
            ("open_settings", Some("ms-settings:display")),
            ("set_volume", None),
            ("set_volume", Some("101")),
            ("set_volume", Some("-1")),
            ("mute", Some("now")),
        ] {
            assert!(
                SystemCommand::parse(command, value).is_err(),
                "{command} {value:?}"
            );
        }
        assert_eq!(
            SystemCommand::parse("mute", Some("")),
            Ok(SystemCommand::Mute)
        );
    }
}

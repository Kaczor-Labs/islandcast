//! Paired Bluetooth accessories: when a low battery is worth a notice in the island, and which
//! noise control mode a pair of headphones switches to.

pub mod battery;
pub mod noise;
pub mod registry;

use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use battery::{LowBattery, Watch};
pub use noise::{NoiseControl, Refusal, Switch};

/// A notice goes once the battery climbs this far above the threshold, so a level that hovers
/// at the threshold does not post it again and again.
pub const CLEAR_MARGIN: u8 = 5;
/// Where the notice settings are saved in the app's data folder.
pub const SETTINGS_FILE_NAME: &str = "bluetooth-settings.json";
/// How long a dismissed notice stays away while the battery is still low.
pub const SNOOZE: Duration = Duration::from_secs(4 * 60 * 60);
/// The thresholds Settings offers, in percent.
pub const THRESHOLDS: [u8; 5] = [10, 15, 20, 25, 30];
const DEFAULT_THRESHOLD: u8 = 20;

/// Battery levels in percent, each only when the accessory reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Levels {
    pub single: Option<u8>,
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
}

impl Levels {
    /// Reads levels as macOS reports them, where 0 means unknown.
    pub fn from_reported(single: u8, left: u8, right: u8, case: u8) -> Self {
        let known = |level: u8| (1..=100).contains(&level).then_some(level);
        Self {
            single: known(single),
            left: known(left),
            right: known(right),
            case: known(case),
        }
    }

    /// The level that runs out first: the device's own or an earbud's. The case is not worn,
    /// so it does not count.
    pub fn lowest(&self) -> Option<u8> {
        [self.single, self.left, self.right]
            .into_iter()
            .flatten()
            .min()
    }
}

/// A paired accessory. `id` is its address in the form [`address`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accessory {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub levels: Levels,
}

/// A Bluetooth address as six lowercase hex pairs joined by colons, from either the dash or the
/// colon form macOS writes; `None` for anything else.
pub fn address(text: &str) -> Option<String> {
    let pairs: Vec<&str> = text.split(['-', ':']).collect();
    let valid = pairs.len() == 6
        && pairs
            .iter()
            .all(|pair| pair.len() == 2 && pair.bytes().all(|byte| byte.is_ascii_hexdigit()));
    valid.then(|| pairs.join(":").to_ascii_lowercase())
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub bluetooth_battery_notice_enabled: bool,
    pub bluetooth_battery_notice_threshold: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bluetooth_battery_notice_enabled: true,
            bluetooth_battery_notice_threshold: DEFAULT_THRESHOLD,
        }
    }
}

impl Settings {
    /// A value that cannot be read costs only its own setting.
    pub fn decode(text: &str) -> Self {
        crate::settings::from_json_by_key(text)
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("Bluetooth settings serialize")
    }

    /// The threshold in force: the saved one held to the range Settings offers.
    pub fn threshold(&self) -> u8 {
        self.bluetooth_battery_notice_threshold
            .clamp(THRESHOLDS[0], THRESHOLDS[THRESHOLDS.len() - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_levels_read_as_none_and_the_case_never_counts_as_lowest() {
        let buds = Levels::from_reported(0, 40, 12, 3);
        assert_eq!(
            buds,
            Levels {
                single: None,
                left: Some(40),
                right: Some(12),
                case: Some(3)
            }
        );
        assert_eq!(buds.lowest(), Some(12));
        assert_eq!(Levels::from_reported(0, 0, 0, 9).lowest(), None);
        assert_eq!(Levels::from_reported(64, 0, 0, 0).lowest(), Some(64));
        assert_eq!(Levels::from_reported(101, 0, 0, 0).single, None);
    }

    #[test]
    fn addresses_read_in_either_form() {
        assert_eq!(
            address("F0-B3-EC-01-a2-3c").as_deref(),
            Some("f0:b3:ec:01:a2:3c")
        );
        assert_eq!(
            address("f0:b3:ec:01:a2:3c").as_deref(),
            Some("f0:b3:ec:01:a2:3c")
        );
        assert_eq!(address("f0-b3-ec-01-a2"), None);
        assert_eq!(address("g0-b3-ec-01-a2-3c"), None);
        assert_eq!(address("f0b3-ec-01-a2-3c-11"), None);
    }

    #[test]
    fn settings_default_to_on_at_twenty_and_hold_the_threshold_in_range() {
        let settings = Settings::decode("");
        assert!(settings.bluetooth_battery_notice_enabled);
        assert_eq!(settings.threshold(), 20);
        let saved = Settings::decode(
            r#"{"bluetooth_battery_notice_enabled": false, "bluetooth_battery_notice_threshold": "x"}"#,
        );
        assert!(!saved.bluetooth_battery_notice_enabled);
        assert_eq!(saved.threshold(), 20);
        let mut settings = Settings {
            bluetooth_battery_notice_threshold: 90,
            ..Settings::default()
        };
        assert_eq!(settings.threshold(), 30);
        settings.bluetooth_battery_notice_threshold = 0;
        assert_eq!(settings.threshold(), 10);
        assert_eq!(Settings::decode(&settings.encode()), settings);
    }
}

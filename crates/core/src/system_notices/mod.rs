//! Low disk space and low battery notices: thresholds, hysteresis and dismissal.
//!
//! The app feeds readings in when macOS reports them; nothing here keeps time on its own.
//! A dismissed notice stays away until its condition clears or the snooze runs out, whichever
//! comes first, and the snooze is only checked when the next reading or redraw arrives.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

const GB: u64 = 1_000_000_000;

/// How far above the disk floor free space must climb before a low disk notice clears.
pub const DISK_CLEAR_MARGIN_GB: u32 = 2;
/// How many points above the battery threshold the charge must climb before the notice clears.
pub const BATTERY_CLEAR_MARGIN: u8 = 5;
/// How long a dismissed notice stays away while its condition holds, in seconds.
pub const SNOOZE_SECONDS: u64 = 4 * 60 * 60;

/// The free disk floors the Settings page offers, in GB.
pub const DISK_FLOORS_GB: [u32; 6] = [5, 10, 20, 30, 50, 100];
/// The battery thresholds the Settings page offers, in percent.
pub const BATTERY_THRESHOLDS: [u8; 6] = [5, 10, 15, 20, 25, 30];

/// The user's choices for both notices, stored with the app-wide preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub disk_enabled: bool,
    /// A notice shows when the startup volume has less free space than this, in GB.
    pub disk_floor_gb: u32,
    pub battery_enabled: bool,
    /// A notice shows when the battery is at or below this percentage and not charging.
    pub battery_percent: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            disk_enabled: true,
            disk_floor_gb: 20,
            battery_enabled: true,
            battery_percent: 15,
        }
    }
}

impl Settings {
    /// The same settings with each threshold inside the range the Settings page offers.
    pub fn clamped(self) -> Self {
        Self {
            disk_floor_gb: self
                .disk_floor_gb
                .clamp(DISK_FLOORS_GB[0], DISK_FLOORS_GB[DISK_FLOORS_GB.len() - 1]),
            battery_percent: self.battery_percent.clamp(
                BATTERY_THRESHOLDS[0],
                BATTERY_THRESHOLDS[BATTERY_THRESHOLDS.len() - 1],
            ),
            ..self
        }
    }
}

/// What macOS says about the Mac's power.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    /// A desktop Mac, or a Mac whose battery macOS does not report.
    NoBattery,
    /// Plugged in or charging, at this percentage.
    External { percent: u8 },
    /// Running on its battery, at this percentage.
    Battery { percent: u8 },
}

/// Which notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    LowDisk,
    LowBattery,
}

/// A notice to show, with the reading that raised it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    LowDisk { free_bytes: u64 },
    LowBattery { percent: u8 },
}

impl Notice {
    pub fn kind(self) -> Kind {
        match self {
            Self::LowDisk { .. } => Kind::LowDisk,
            Self::LowBattery { .. } => Kind::LowBattery,
        }
    }

    /// The island's line for this notice.
    pub fn text(self) -> String {
        match self {
            Self::LowDisk { free_bytes } => {
                let gb = free_bytes as f64 / GB as f64;
                if gb < 10.0 {
                    format!("Low disk space: {gb:.1} GB free")
                } else {
                    format!("Low disk space: {gb:.0} GB free")
                }
            }
            Self::LowBattery { percent } => format!("Low battery: {percent}%"),
        }
    }

    /// The SF Symbol drawn before the text.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::LowDisk { .. } => "internaldrive",
            Self::LowBattery { .. } => "battery.25percent",
        }
    }
}

/// Where a reading sits against a threshold and its clear margin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Low,
    /// Above the trigger, below the clear point: the alert keeps whatever state it had.
    Between,
    Recovered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Alert {
    #[default]
    Clear,
    Active,
    /// Hidden by the user until this Unix time while the condition holds.
    Dismissed {
        until: u64,
    },
}

impl Alert {
    fn observe(&mut self, level: Level) {
        *self = match (level, *self) {
            (Level::Recovered, _) => Self::Clear,
            (Level::Low, Self::Clear) => Self::Active,
            (_, current) => current,
        };
    }

    fn shows(self, now: u64) -> bool {
        match self {
            Self::Clear => false,
            Self::Active => true,
            Self::Dismissed { until } => now >= until,
        }
    }
}

/// Both notices' state, fed with readings and settings as they change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    settings: Settings,
    power: Option<Power>,
    free_bytes: Option<u64>,
    disk: Alert,
    battery: Alert,
}

impl Monitor {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings: settings.clamped(),
            ..Self::default()
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Applies new settings and re-reads the last readings against them.
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings.clamped();
        self.reevaluate();
    }

    /// Records the power state macOS just reported.
    pub fn set_power(&mut self, power: Power) {
        self.power = Some(power);
        self.battery.observe(self.battery_level());
    }

    /// Records the startup volume's free space, in bytes.
    pub fn set_free_bytes(&mut self, free_bytes: u64) {
        self.free_bytes = Some(free_bytes);
        self.disk.observe(self.disk_level());
    }

    /// Hides the notice of `kind` for [`SNOOZE_SECONDS`] from `now`, or until it clears.
    pub fn dismiss(&mut self, kind: Kind, now: u64) {
        let alert = match kind {
            Kind::LowDisk => &mut self.disk,
            Kind::LowBattery => &mut self.battery,
        };
        if *alert != Alert::Clear {
            *alert = Alert::Dismissed {
                until: now.saturating_add(SNOOZE_SECONDS),
            };
        }
    }

    /// The notice to show at `now`, battery first because it runs out sooner.
    pub fn notice(&self, now: u64) -> Option<Notice> {
        let battery = match self.power {
            Some(Power::Battery { percent }) if self.battery.shows(now) => {
                Some(Notice::LowBattery { percent })
            }
            _ => None,
        };
        let disk = self
            .free_bytes
            .filter(|_| self.disk.shows(now))
            .map(|free_bytes| Notice::LowDisk { free_bytes });
        battery.or(disk)
    }

    fn reevaluate(&mut self) {
        self.battery.observe(self.battery_level());
        self.disk.observe(self.disk_level());
    }

    fn battery_level(&self) -> Level {
        if !self.settings.battery_enabled {
            return Level::Recovered;
        }
        match self.power {
            Some(Power::Battery { percent }) => {
                let threshold = self.settings.battery_percent;
                if percent <= threshold {
                    Level::Low
                } else if percent >= threshold.saturating_add(BATTERY_CLEAR_MARGIN) {
                    Level::Recovered
                } else {
                    Level::Between
                }
            }
            Some(Power::External { .. } | Power::NoBattery) | None => Level::Recovered,
        }
    }

    fn disk_level(&self) -> Level {
        let Some(free) = self.free_bytes.filter(|_| self.settings.disk_enabled) else {
            return Level::Recovered;
        };
        let floor = u64::from(self.settings.disk_floor_gb) * GB;
        if free < floor {
            Level::Low
        } else if free >= floor + u64::from(DISK_CLEAR_MARGIN_GB) * GB {
            Level::Recovered
        } else {
            Level::Between
        }
    }
}

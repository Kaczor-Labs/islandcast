//! Plain models of the D-Bus services the Linux host listens to: MPRIS players, UPower's
//! display device, BlueZ devices and UDisks2 filesystems. The host's bus client turns each
//! variant into a [`Value`]; everything here is decoding, with no bus connection.

use std::collections::BTreeMap;
use std::time::Duration;

use islandcast_core::system_monitor::{Volume, VolumeFlags};

/// A D-Bus value as the host hands it over. `a{sv}` is a `Dict`, `ay` may be `Bytes`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Byte(u8),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    ObjectPath(String),
    Bytes(Vec<u8>),
    Array(Vec<Value>),
    Dict(Props),
    Variant(Box<Value>),
}

/// The properties of one interface, `a{sv}`.
pub type Props = BTreeMap<String, Value>;
/// An object's interfaces, `a{sa{sv}}`, as `InterfacesAdded` carries them.
pub type Interfaces = BTreeMap<String, Props>;
/// Every object of a service, `a{oa{sa{sv}}}`, as `GetManagedObjects` answers.
pub type Objects = BTreeMap<String, Interfaces>;

impl Value {
    fn inner(&self) -> &Self {
        match self {
            Self::Variant(value) => value.inner(),
            value => value,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.inner() {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self.inner() {
            Self::Byte(value) => Some(value.into()),
            Self::I16(value) => Some(value.into()),
            Self::U16(value) => Some(value.into()),
            Self::I32(value) => Some(value.into()),
            Self::U32(value) => Some(value.into()),
            Self::I64(value) => Some(value),
            Self::U64(value) => i64::try_from(value).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self.inner() {
            Self::F64(value) => Some(*value),
            value => value.as_i64().map(|value| value as f64),
        }
    }

    /// A string or an object path.
    pub fn as_str(&self) -> Option<&str> {
        match self.inner() {
            Self::Str(value) | Self::ObjectPath(value) => Some(value),
            _ => None,
        }
    }

    /// An `ay` holding a path, as UDisks2 sends them: NUL-terminated, not always UTF-8.
    pub fn as_bytestring(&self) -> Option<String> {
        let bytes: Vec<u8> = match self.inner() {
            Self::Bytes(bytes) => bytes.clone(),
            Self::Array(items) => items
                .iter()
                .map(|item| match item.inner() {
                    Self::Byte(byte) => Some(*byte),
                    _ => None,
                })
                .collect::<Option<_>>()?,
            _ => return None,
        };
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// Strings from an `as`, or a lone string as a list of one.
    fn as_strings(&self) -> Vec<String> {
        match self.inner() {
            Self::Array(items) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
            value => value.as_str().map(str::to_owned).into_iter().collect(),
        }
    }
}

fn text(props: &Props, key: &str) -> String {
    props
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn flag(props: &Props, key: &str) -> bool {
    props.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn micros(value: &Value) -> Option<Duration> {
    u64::try_from(value.as_i64()?)
        .ok()
        .map(Duration::from_micros)
}

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";

/// True for a bus name an MPRIS player owns, such as `org.mpris.MediaPlayer2.spotify`.
pub fn is_mpris_name(name: &str) -> bool {
    name.strip_prefix(MPRIS_PREFIX)
        .is_some_and(|player| !player.is_empty())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    /// Also any status the specification does not name.
    #[default]
    Stopped,
}

/// `Metadata` of `org.mpris.MediaPlayer2.Player`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub art_url: String,
    pub length: Option<Duration>,
}

impl Track {
    fn from_metadata(metadata: &Props) -> Self {
        Self {
            id: text(metadata, "mpris:trackid"),
            title: text(metadata, "xesam:title"),
            artists: metadata
                .get("xesam:artist")
                .map(Value::as_strings)
                .unwrap_or_default(),
            album: text(metadata, "xesam:album"),
            art_url: text(metadata, "mpris:artUrl"),
            length: metadata.get("mpris:length").and_then(micros),
        }
    }
}

/// The properties of `org.mpris.MediaPlayer2.Player` the Now Playing page uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub status: PlaybackStatus,
    pub track: Track,
    /// At the last property read; MPRIS sends no change for a running position.
    pub position: Option<Duration>,
    pub rate: f64,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub can_control: bool,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            track: Track::default(),
            position: None,
            rate: 1.0,
            can_go_next: false,
            can_go_previous: false,
            can_play: false,
            can_pause: false,
            can_seek: false,
            can_control: false,
        }
    }
}

impl Player {
    /// From `GetAll`.
    pub fn from_props(props: &Props) -> Self {
        let mut player = Self::default();
        player.apply(props, &[]);
        player
    }

    /// Takes one `PropertiesChanged`: changed values first, then invalidated names reset.
    pub fn apply(&mut self, changed: &Props, invalidated: &[String]) {
        for (key, value) in changed {
            self.set(key, Some(value));
        }
        for key in invalidated {
            self.set(key, None);
        }
    }

    fn set(&mut self, key: &str, value: Option<&Value>) {
        let on = || value.and_then(Value::as_bool).unwrap_or(false);
        match key {
            "PlaybackStatus" => {
                self.status = match value.and_then(Value::as_str) {
                    Some("Playing") => PlaybackStatus::Playing,
                    Some("Paused") => PlaybackStatus::Paused,
                    _ => PlaybackStatus::Stopped,
                }
            }
            "Metadata" => {
                self.track = match value.map(Value::inner) {
                    Some(Value::Dict(metadata)) => Track::from_metadata(metadata),
                    _ => Track::default(),
                }
            }
            "Position" => self.position = value.and_then(micros),
            "Rate" => self.rate = value.and_then(Value::as_f64).unwrap_or(1.0),
            "CanGoNext" => self.can_go_next = on(),
            "CanGoPrevious" => self.can_go_previous = on(),
            "CanPlay" => self.can_play = on(),
            "CanPause" => self.can_pause = on(),
            "CanSeek" => self.can_seek = on(),
            "CanControl" => self.can_control = on(),
            _ => {}
        }
    }

    /// The position `elapsed` after it was read: it moves at `rate` only while playing and
    /// never passes the track's length.
    pub fn position_after(&self, elapsed: Duration) -> Option<Duration> {
        let position = self.position?;
        if self.status != PlaybackStatus::Playing || !(self.rate.is_finite() && self.rate > 0.0) {
            return Some(position);
        }
        let advanced =
            Duration::try_from_secs_f64(elapsed.as_secs_f64() * self.rate).unwrap_or(Duration::MAX);
        let moved = position.saturating_add(advanced);
        Some(self.track.length.map_or(moved, |length| moved.min(length)))
    }
}

/// UPower's `State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatteryState {
    #[default]
    Unknown,
    Charging,
    Discharging,
    Empty,
    FullyCharged,
    PendingCharge,
    PendingDischarge,
}

/// UPower's `WarningLevel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WarningLevel {
    #[default]
    Unknown,
    None,
    Discharging,
    Low,
    Critical,
    Action,
}

/// `org.freedesktop.UPower.Device` at `/org/freedesktop/UPower/devices/DisplayDevice`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    /// UPower's `Type`; 2 is a battery.
    pub kind: u32,
    pub present: bool,
    pub percentage: f64,
    pub state: BatteryState,
    pub time_to_empty: Option<Duration>,
    pub time_to_full: Option<Duration>,
    pub warning: WarningLevel,
    pub icon_name: String,
}

impl Battery {
    /// From `GetAll`.
    pub fn from_props(props: &Props) -> Self {
        let mut battery = Self::default();
        battery.apply(props, &[]);
        battery
    }

    /// Takes one `PropertiesChanged`.
    pub fn apply(&mut self, changed: &Props, invalidated: &[String]) {
        for (key, value) in changed {
            self.set(key, Some(value));
        }
        for key in invalidated {
            self.set(key, None);
        }
    }

    fn set(&mut self, key: &str, value: Option<&Value>) {
        let number = value.and_then(Value::as_i64);
        let seconds = || {
            number
                .and_then(|value| u64::try_from(value).ok())
                .filter(|value| *value > 0)
                .map(Duration::from_secs)
        };
        match key {
            "Type" => {
                self.kind = number
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0)
            }
            "IsPresent" => self.present = value.and_then(Value::as_bool).unwrap_or(false),
            "Percentage" => self.percentage = value.and_then(Value::as_f64).unwrap_or(0.0),
            "State" => {
                self.state = match number {
                    Some(1) => BatteryState::Charging,
                    Some(2) => BatteryState::Discharging,
                    Some(3) => BatteryState::Empty,
                    Some(4) => BatteryState::FullyCharged,
                    Some(5) => BatteryState::PendingCharge,
                    Some(6) => BatteryState::PendingDischarge,
                    _ => BatteryState::Unknown,
                }
            }
            "TimeToEmpty" => self.time_to_empty = seconds(),
            "TimeToFull" => self.time_to_full = seconds(),
            "WarningLevel" => {
                self.warning = match number {
                    Some(1) => WarningLevel::None,
                    Some(2) => WarningLevel::Discharging,
                    Some(3) => WarningLevel::Low,
                    Some(4) => WarningLevel::Critical,
                    Some(5) => WarningLevel::Action,
                    _ => WarningLevel::Unknown,
                }
            }
            "IconName" => {
                self.icon_name = value.and_then(Value::as_str).unwrap_or_default().to_owned();
            }
            _ => {}
        }
    }

    /// The display device stands for a battery, not for a line-powered desktop.
    pub fn is_battery(&self) -> bool {
        self.kind == 2
    }
}

const BLUEZ_DEVICE: &str = "org.bluez.Device1";
const BLUEZ_BATTERY: &str = "org.bluez.Battery1";

/// A BlueZ device with `org.bluez.Device1` and, when it reports one, `org.bluez.Battery1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub path: String,
    pub address: String,
    /// `Alias`, else `Name`, else the address.
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub icon: String,
    pub battery: Option<u8>,
    device: Props,
}

impl Device {
    /// From `InterfacesAdded` or one `GetManagedObjects` entry; `None` without `Device1`.
    pub fn from_interfaces(path: &str, interfaces: &Interfaces) -> Option<Self> {
        let mut device = Self {
            path: path.to_owned(),
            device: interfaces.get(BLUEZ_DEVICE)?.clone(),
            ..Self::default()
        };
        device.refresh();
        if let Some(battery) = interfaces.get(BLUEZ_BATTERY) {
            device.apply(BLUEZ_BATTERY, battery, &[]);
        }
        Some(device)
    }

    /// Takes one `PropertiesChanged` for `interface`.
    pub fn apply(&mut self, interface: &str, changed: &Props, invalidated: &[String]) {
        match interface {
            BLUEZ_DEVICE => {
                self.device
                    .extend(changed.iter().map(|(k, v)| (k.clone(), v.clone())));
                for key in invalidated {
                    self.device.remove(key);
                }
                self.refresh();
            }
            BLUEZ_BATTERY => {
                if let Some(value) = changed.get("Percentage") {
                    self.battery = value.as_i64().and_then(|value| u8::try_from(value).ok());
                }
                if invalidated.iter().any(|key| key == "Percentage") {
                    self.battery = None;
                }
            }
            _ => {}
        }
    }

    /// Takes `InterfacesRemoved` for this object.
    pub fn remove_interfaces(&mut self, interfaces: &[String]) {
        if interfaces.iter().any(|name| name == BLUEZ_BATTERY) {
            self.battery = None;
        }
    }

    fn refresh(&mut self) {
        let props = &self.device;
        self.address = text(props, "Address");
        self.name = [text(props, "Alias"), text(props, "Name")]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| self.address.clone());
        self.connected = flag(props, "Connected");
        self.paired = flag(props, "Paired");
        self.icon = text(props, "Icon");
    }
}

const UDISKS_BLOCK: &str = "org.freedesktop.UDisks2.Block";
const UDISKS_FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const UDISKS_DRIVE: &str = "org.freedesktop.UDisks2.Drive";

/// A mounted filesystem the System page may eject: unmount through `block`, then power off
/// `drive` when `can_power_off`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UdisksMount {
    pub block: String,
    pub drive: Option<String>,
    pub device: String,
    pub can_power_off: bool,
    pub volume: Volume,
}

/// The mounted filesystems that pass core's eject rule, in name order. A block UDisks2 hints
/// to ignore is left out; `HintSystem` marks it internal or not, and without it only the
/// drive's flags count; the drive's `Removable` or
/// `Ejectable` makes it ejectable. The name is the label, else the mount folder's name.
pub fn udisks_mounts(objects: &Objects) -> Vec<UdisksMount> {
    let mut mounts: Vec<UdisksMount> = objects
        .iter()
        .filter_map(|(path, interfaces)| {
            let block = interfaces.get(UDISKS_BLOCK)?;
            if flag(block, "HintIgnore") {
                return None;
            }
            let mount_point = interfaces
                .get(UDISKS_FILESYSTEM)?
                .get("MountPoints")
                .and_then(|value| match value.inner() {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_bytestring)
                        .find(|mount| !mount.is_empty()),
                    _ => None,
                })?;
            let drive_path = text(block, "Drive");
            let drive = objects
                .get(&drive_path)
                .and_then(|interfaces| interfaces.get(UDISKS_DRIVE));
            let drive_flag = |key| drive.is_some_and(|drive| flag(drive, key));
            let label = text(block, "IdLabel");
            let name = if label.is_empty() {
                mount_point
                    .rsplit('/')
                    .find(|part| !part.is_empty())
                    .unwrap_or("/")
                    .to_owned()
            } else {
                label
            };
            Some(UdisksMount {
                block: path.clone(),
                drive: drive.map(|_| drive_path.clone()),
                device: block
                    .get("Device")
                    .and_then(Value::as_bytestring)
                    .unwrap_or_default(),
                can_power_off: drive_flag("CanPowerOff"),
                volume: Volume {
                    flags: VolumeFlags {
                        ejectable: Some(drive_flag("Removable") || drive_flag("Ejectable")),
                        internal: block.get("HintSystem").and_then(Value::as_bool),
                        local: Some(true),
                        root: Some(mount_point == "/"),
                    },
                    path: mount_point,
                    name,
                },
            })
        })
        .filter(|mount| mount.volume.flags.is_ejectable())
        .collect();
    mounts.sort_by(|left, right| {
        left.volume
            .name
            .cmp(&right.volume.name)
            .then_with(|| left.block.cmp(&right.block))
    });
    mounts
}

#[cfg(test)]
mod tests;

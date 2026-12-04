// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Display/BrightnessService.swift
// and Sources/Vorssaint/Services/Display/BrightnessSupport.swift, 89d2626, GPL-3.0-or-later.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    time::Duration,
};

use crate::Rect;

use super::{
    ASSUMED_MAXIMUM, Ddc, Direction, Fraction, Level, Step, Switch, Vcp, ddc, ddc_share, ddc_value,
    ddc_write,
};

const EXTRA_RANGE: f64 = 0.25;
const SIGNAL_FLOOR: f64 = 0.05;
const RECONNECT_FLOOR: f64 = 0.25;
const RETRIES: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
];

/// Live display number paired with a physical display UUID.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DisplayId {
    pub number: u32,
    pub uuid: String,
}

/// A display in system enumeration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub id: DisplayId,
    pub name: String,
    /// Quartz coordinates, with the primary display's top-left as the origin.
    pub bounds: Rect,
    pub built_in: bool,
}

impl Screen {
    /// Returns the display name or its UUID when the name is absent.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            &self.id.uuid
        } else {
            &self.name
        }
    }
}

/// The current brightness route.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrightnessControl {
    System,
    Ddc,
    WriteOnlyDdc,
    Software,
}

/// The combined hardware and picture level, with the range for this display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrightnessLevel {
    value: f64,
    software: bool,
    extra: bool,
}

impl BrightnessLevel {
    /// Clamps a value to the current display range.
    pub fn new(value: f64, control: BrightnessControl, extra: Switch) -> Self {
        let mut level = Self {
            value,
            software: control == BrightnessControl::Software,
            extra: extra.enabled(),
        };
        let floor = if level.software && !level.extra {
            1.0
        } else {
            level.minimum()
        };
        level.value = if value.is_nan() {
            0.0
        } else {
            value.clamp(floor, 1.0)
        };
        level
    }

    /// Returns the full-scale value in the display's range.
    pub fn value(self) -> f64 {
        self.value
    }

    /// Returns the bottom of the combined slider range.
    pub fn minimum(self) -> f64 {
        if !self.software && self.extra {
            -EXTRA_RANGE
        } else {
            0.0
        }
    }

    /// Normalizes the full slider range for island feedback.
    pub fn fraction(self) -> Fraction {
        Fraction(((self.value - self.minimum()) / (1.0 - self.minimum())) as f32)
    }

    /// Returns the gamma multiplier for the picture portion of this level.
    pub fn picture(self) -> f64 {
        let position = if self.software {
            self.value
        } else {
            1.0 + self.value.min(0.0) / EXTRA_RANGE
        };
        SIGNAL_FLOOR + (1.0 - SIGNAL_FLOOR) * position
    }

    fn hardware(self) -> f64 {
        self.value.max(0.0)
    }

    fn reconnect(self) -> f64 {
        if self.software {
            self.value
                .max((RECONNECT_FLOOR - SIGNAL_FLOOR) / (1.0 - SIGNAL_FLOOR))
        } else {
            self.hardware()
        }
    }
}

/// The three original gamma ramps, restored bit-for-bit when relinquishing ownership.
#[derive(Clone, Debug, PartialEq)]
pub struct Gamma {
    pub red: Vec<f32>,
    pub green: Vec<f32>,
    pub blue: Vec<f32>,
}

impl Gamma {
    /// Scales all three ramps from the original values.
    pub fn scaled(&self, factor: f64) -> Self {
        if factor >= 1.0 {
            return self.clone();
        }
        let scale = |ramp: &[f32]| {
            ramp.iter()
                .map(|value| value * factor.max(0.0) as f32)
                .collect()
        };
        Self {
            red: scale(&self.red),
            green: scale(&self.green),
            blue: scale(&self.blue),
        }
    }
}

/// The hardware operations used by brightness transactions.
pub trait DisplayHardware: Ddc {
    /// Returns the number-to-UUID mapping for currently online displays.
    fn online_displays(&self) -> Option<Vec<DisplayId>>;

    /// Confirms that this display number still belongs to the identity and is awake and active.
    fn available(&self, id: &DisplayId) -> bool;

    /// Reads the DisplayServices backlight level.
    fn read_system(&self, id: &DisplayId) -> Option<f64>;

    /// Writes the DisplayServices backlight level.
    fn write_system(&mut self, id: &DisplayId, level: f64) -> bool;

    /// Reads a display's current gamma tables.
    fn read_gamma(&self, id: &DisplayId) -> Option<Gamma>;

    /// Writes a display's gamma tables.
    fn write_gamma(&mut self, id: &DisplayId, gamma: &Gamma) -> bool;
}

/// A request that could not be applied to a display.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrightnessError {
    InvalidLevel,
    Unavailable,
    Disabled,
    NotResponding,
}

impl fmt::Display for BrightnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidLevel => "Brightness must be finite",
            Self::Unavailable => "Display unavailable",
            Self::Disabled => "Brightness controls disabled",
            Self::NotResponding => "Not responding",
        })
    }
}

impl std::error::Error for BrightnessError {}

/// Controls whether the shared key tap owns brightness shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrightnessKeys {
    Native,
    #[default]
    Enabled,
}

/// A Settings row and its confirmed or optimistic slider value.
#[derive(Debug)]
pub struct BrightnessRow {
    pub screen: Screen,
    pub control: BrightnessControl,
    confirmed: BrightnessLevel,
    active: Option<(u64, f64)>,
    pending: Option<f64>,
    failed: bool,
}

impl BrightnessRow {
    /// Returns the newest requested value, or the last confirmed value.
    pub fn level(&self) -> BrightnessLevel {
        let value = self
            .pending
            .or(self.active.map(|(_, level)| level))
            .unwrap_or(self.confirmed.value);
        BrightnessLevel::new(
            value,
            self.control,
            if self.confirmed.extra {
                Switch::On
            } else {
                Switch::Off
            },
        )
    }

    /// Returns the current control caption used by Settings.
    pub fn caption(&self) -> &'static str {
        match self.control {
            BrightnessControl::System => "Built-in",
            BrightnessControl::Ddc => "DDC",
            BrightnessControl::WriteOnlyDdc => "DDC, no reply",
            BrightnessControl::Software if !self.confirmed.extra => "Needs Extra dimming",
            BrightnessControl::Software => "Software dimming",
        }
    }

    /// Reports whether this row has a writable slider.
    pub fn slider_enabled(&self) -> bool {
        !self.confirmed.software || self.confirmed.extra
    }

    /// Returns whether the last finished write failed.
    pub fn failed(&self) -> bool {
        self.failed
    }
}

/// An ordered write returned by a slider change.
#[derive(Debug)]
pub struct SliderWrite {
    id: DisplayId,
    sequence: u64,
    level: f64,
}

#[derive(Debug, Default)]
struct Curve {
    baseline: Option<Gamma>,
    written: Option<Gamma>,
    relinquished: bool,
}

#[derive(Debug)]
struct Retry {
    deadline: Duration,
    since: u64,
    index: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Probe {
    Live(u16, u16),
    WriteOnly,
    Dead,
}

/// Per-display brightness, gamma ownership and event-driven recovery on a serial worker.
#[derive(Debug, Default)]
pub struct Brightness {
    enabled: Switch,
    extra: Switch,
    sleeping: bool,
    settling: Option<(Duration, bool)>,
    listed: bool,
    rows: Vec<BrightnessRow>,
    remembered: HashMap<String, BrightnessLevel>,
    online: HashSet<String>,
    channels: HashSet<String>,
    curves: HashMap<String, Curve>,
    write_only: HashSet<String>,
    replied: HashSet<String>,
    maxima: HashMap<String, u16>,
    last_write: HashMap<String, u64>,
    retries: BTreeMap<String, Retry>,
    sequence: u64,
    serial: u64,
}

impl Brightness {
    pub const DISPLAY_SETTLE: Duration = Duration::from_millis(500);
    pub const WAKE_SETTLE: Duration = Duration::from_secs(3);
    pub const QUIT_WAIT: Duration = Duration::from_millis(500);

    /// Returns managed rows in enumeration order when brightness controls are visible.
    pub fn rows(&self) -> Option<&[BrightnessRow]> {
        (self.enabled.enabled() && self.listed).then_some(&self.rows)
    }

    /// Queues a display refresh, preserving the longer wake settle across screen changes.
    pub fn schedule_refresh(&mut self, now: Duration, woke: bool) {
        if (self.enabled.enabled() || self.has_restore_debt())
            && (woke || (!self.sleeping && !self.settling.is_some_and(|(_, wake)| wake)))
        {
            let delay = if woke {
                Self::WAKE_SETTLE
            } else {
                Self::DISPLAY_SETTLE
            };
            self.settling = Some((now.saturating_add(delay), woke));
        }
    }

    /// Returns the earliest one-shot deadline for a display refresh or a recovery attempt.
    pub fn next_deadline(&self) -> Option<Duration> {
        if self.sleeping {
            return self.settling.map(|(deadline, _)| deadline);
        }
        self.settling
            .map(|(deadline, _)| deadline)
            .into_iter()
            .chain(self.retries.values().map(|retry| retry.deadline))
            .min()
    }

    /// Runs due recovery operations with a snapshot of the active screens.
    pub fn recover(
        &mut self,
        now: Duration,
        screens: Option<Vec<Screen>>,
        hardware: &mut impl DisplayHardware,
    ) {
        if self.settling.is_some_and(|(deadline, _)| deadline <= now) {
            self.settling = None;
            self.sleeping = false;
            if !self.enabled.enabled() {
                self.restore_all(hardware);
            } else if let Some(screens) = screens {
                self.refresh(screens, now, hardware);
            }
        }
        if self.sleeping {
            return;
        }
        let due: Vec<_> = self
            .retries
            .iter()
            .filter(|(_, retry)| retry.deadline <= now)
            .map(|(uuid, _)| uuid.clone())
            .collect();
        for uuid in due {
            let Some(retry) = self.retries.remove(&uuid) else {
                continue;
            };
            if self.retry(&uuid, retry.since, hardware) {
                continue;
            }
            if let Some(&delay) = RETRIES.get(retry.index + 1) {
                self.retries.insert(
                    uuid,
                    Retry {
                        deadline: now.saturating_add(delay),
                        since: self.serial,
                        index: retry.index + 1,
                    },
                );
            }
        }
    }

    /// Applies both toggles, restoring owned gamma on switch-off.
    pub fn set_switches(
        &mut self,
        enabled: Switch,
        extra: Switch,
        now: Duration,
        hardware: &mut impl DisplayHardware,
    ) {
        if self.enabled.enabled() && !enabled.enabled() {
            self.restore_all(hardware);
        }
        self.enabled = enabled;
        if self.extra != extra {
            self.extra = extra;
            if enabled.enabled() {
                self.relevel(false, now, hardware);
            }
        }
    }

    /// Reports whether a disconnected or unresponsive display still owes a gamma restore.
    pub fn has_restore_debt(&self) -> bool {
        self.curves.values().any(|curve| curve.baseline.is_some())
    }

    /// Offers each active display its original gamma table, retaining outstanding restore debt.
    pub fn restore_all(&mut self, hardware: &mut impl DisplayHardware) -> bool {
        if self.has_restore_debt() {
            for id in hardware.online_displays().unwrap_or_default() {
                if hardware.available(&id) {
                    self.dim(&id, 1.0, hardware);
                }
            }
        }
        self.rows.clear();
        self.online.clear();
        self.channels.clear();
        self.remembered.clear();
        self.replied.clear();
        self.write_only.clear();
        self.last_write.clear();
        self.retries.clear();
        self.settling = None;
        self.listed = false;
        self.sleeping = false;
        self.curves.retain(|_, curve| curve.baseline.is_some());
        self.curves.is_empty()
    }

    /// Returns every active display's gamma before sleep and clears ownership comparisons.
    pub fn sleep(&mut self, now: Duration, hardware: &mut impl DisplayHardware) {
        self.sleeping = true;
        self.settling = None;
        self.relevel(true, now, hardware);
        for curve in self.curves.values_mut() {
            curve.written = None;
            curve.relinquished = false;
        }
    }

    /// Rediscovers hardware routes and refreshes the current display levels.
    pub fn refresh(
        &mut self,
        screens: Vec<Screen>,
        now: Duration,
        hardware: &mut impl DisplayHardware,
    ) {
        if !self.enabled.enabled() || self.sleeping {
            return;
        }
        let Some(online) = hardware.online_displays() else {
            return;
        };
        let mut discovered = false;
        self.channels.clear();
        let mut previous = std::mem::take(&mut self.rows);
        for screen in screens {
            if !hardware.available(&screen.id) {
                continue;
            }
            let uuid = &screen.id.uuid;
            let old = self.remembered.get(uuid).copied();
            let mut control = BrightnessControl::Software;
            let mut reading = hardware.read_system(&screen.id);
            if reading.is_some() {
                control = BrightnessControl::System;
            } else if !screen.built_in {
                if !discovered {
                    hardware.discover();
                    discovered = true;
                }
                if hardware.has_link(uuid) {
                    self.channels.insert(uuid.clone());
                    let result = if self.write_only.contains(uuid) {
                        Probe::WriteOnly
                    } else {
                        self.probe(uuid, hardware, &|| false)
                    };
                    match result {
                        Probe::Live(current, maximum) => {
                            control = BrightnessControl::Ddc;
                            reading = Some(ddc_share(current, maximum));
                            self.retries.remove(uuid);
                        }
                        Probe::WriteOnly => {
                            control = BrightnessControl::WriteOnlyDdc;
                            self.write_only.insert(uuid.clone());
                        }
                        Probe::Dead => {}
                    }
                    if !matches!(result, Probe::Live(..)) && self.replied.contains(uuid) {
                        self.schedule_retry(uuid, now);
                    }
                }
            }
            let value = match control {
                BrightnessControl::System | BrightnessControl::Ddc => {
                    hardware_level(reading.unwrap_or_default(), old)
                }
                BrightnessControl::WriteOnlyDdc => old
                    .filter(|level| !level.software)
                    .map_or(1.0, |level| level.value),
                BrightnessControl::Software => old
                    .filter(|level| level.software)
                    .map_or(1.0, |level| level.value),
            };
            let mut level = BrightnessLevel::new(value, control, Switch::On);
            if old.is_some() && !self.online.contains(uuid) {
                level = BrightnessLevel::new(level.reconnect(), control, Switch::On);
                if let Some(curve) = self.curves.get_mut(uuid) {
                    curve.written = None;
                    curve.relinquished = false;
                }
            }
            level = BrightnessLevel::new(level.value, control, self.extra);
            if !self.dim(&screen.id, level.picture(), hardware) && level.picture() < 1.0 {
                level = BrightnessLevel::new(
                    if level.software { 1.0 } else { 0.0 },
                    control,
                    self.extra,
                );
            }
            self.remembered.insert(uuid.clone(), level);
            let earlier = previous
                .iter()
                .position(|row| row.screen.id == screen.id)
                .map(|index| previous.swap_remove(index));
            let (active, pending, failed) = earlier.map_or((None, None, false), |row| {
                (
                    row.active,
                    row.pending,
                    row.failed && row.confirmed == level,
                )
            });
            self.rows.push(BrightnessRow {
                screen,
                control,
                confirmed: level,
                active,
                pending,
                failed,
            });
        }
        self.online = online.into_iter().map(|id| id.uuid).collect();
        self.listed = true;
    }

    /// Returns the first display under the pointer, including the built-in display.
    pub fn target_at(&self, x: f64, y: f64) -> Option<&DisplayId> {
        self.rows()?
            .iter()
            .find(|row| {
                let b = row.screen.bounds;
                x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height
            })
            .map(|row| &row.screen.id)
    }

    /// Queues a raw slider value in the range from `BrightnessLevel::minimum` to 1.
    pub fn request_slider(
        &mut self,
        id: &DisplayId,
        value: f64,
    ) -> Result<Option<SliderWrite>, BrightnessError> {
        if !value.is_finite() {
            return Err(BrightnessError::InvalidLevel);
        }
        let index = self.index(id)?;
        if self.sleeping || !self.rows[index].slider_enabled() {
            return Err(BrightnessError::Disabled);
        }
        if self.rows[index].active.is_some() {
            self.rows[index].pending = Some(value);
            return Ok(None);
        }
        Ok(Some(self.begin_write(index, value)))
    }

    /// Applies the current slider write and returns the newest queued write, if any.
    pub fn apply_slider(
        &mut self,
        write: SliderWrite,
        hardware: &mut impl DisplayHardware,
    ) -> Option<SliderWrite> {
        self.apply_slider_while_active(write, hardware, &|| false)
    }

    /// Applies slider work while its setting and Settings row still own the operation.
    pub fn apply_slider_while_active(
        &mut self,
        write: SliderWrite,
        hardware: &mut impl DisplayHardware,
        cancelled: &impl Fn() -> bool,
    ) -> Option<SliderWrite> {
        let index = self.index(&write.id).ok()?;
        if self.rows[index].active != Some((write.sequence, write.level)) {
            return None;
        }
        if !cancelled() {
            let result = self.change(index, |_| write.level, hardware, cancelled);
            if !cancelled() {
                self.rows[index].failed = result.is_err();
            }
        }
        self.rows[index].active = None;
        let pending = self.rows[index].pending.take()?;
        (!cancelled()).then(|| self.begin_write(index, pending))
    }

    /// Steps from freshly read hardware brightness and returns combined island feedback.
    pub fn step(
        &mut self,
        id: &DisplayId,
        direction: Direction,
        step: Step,
        hardware: &mut impl DisplayHardware,
    ) -> Result<Level, BrightnessError> {
        self.step_while_active(id, direction, step, hardware, &|| false)
    }

    pub(super) fn step_while_active(
        &mut self,
        id: &DisplayId,
        direction: Direction,
        step: Step,
        hardware: &mut impl DisplayHardware,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Level, BrightnessError> {
        if cancelled() || self.sleeping || !self.enabled.enabled() {
            return Err(BrightnessError::Disabled);
        }
        let index = self.index(id)?;
        if !self.rows[index].slider_enabled() {
            return Err(BrightnessError::Unavailable);
        }
        let level = self.change(
            index,
            |previous| {
                let grid = f64::from(step.grid());
                let position = previous.value * grid;
                let next = match direction {
                    Direction::Up => (position + 0.000_001).floor() + 1.0,
                    Direction::Down => (position - 0.000_001).ceil() - 1.0,
                };
                next / grid
            },
            hardware,
            cancelled,
        )?;
        Ok(Level::Brightness { level })
    }

    fn index(&self, id: &DisplayId) -> Result<usize, BrightnessError> {
        self.rows
            .iter()
            .position(|row| row.screen.id == *id)
            .ok_or(BrightnessError::Unavailable)
    }

    fn begin_write(&mut self, index: usize, level: f64) -> SliderWrite {
        self.sequence = self.sequence.wrapping_add(1);
        let row = &mut self.rows[index];
        row.active = Some((self.sequence, level));
        SliderWrite {
            id: row.screen.id.clone(),
            sequence: self.sequence,
            level,
        }
    }

    fn probe(
        &mut self,
        uuid: &str,
        hardware: &mut impl DisplayHardware,
        cancelled: &impl Fn() -> bool,
    ) -> Probe {
        let (sent, reply) = ddc::read_while(hardware, uuid, Vcp::Luminance, 3, cancelled);
        if let Some((current, maximum)) = reply {
            self.maxima.insert(uuid.to_owned(), maximum);
            self.replied.insert(uuid.to_owned());
            self.write_only.remove(uuid);
            Probe::Live(current, maximum)
        } else if sent {
            Probe::WriteOnly
        } else {
            Probe::Dead
        }
    }

    fn schedule_retry(&mut self, uuid: &str, now: Duration) {
        self.retries.entry(uuid.to_owned()).or_insert(Retry {
            deadline: now.saturating_add(RETRIES[0]),
            since: self.serial,
            index: 0,
        });
    }

    fn retry(&mut self, uuid: &str, since: u64, hardware: &mut impl DisplayHardware) -> bool {
        if self
            .last_write
            .get(uuid)
            .is_some_and(|&write| write > since)
        {
            return false;
        }
        let Some(index) = self.rows.iter().position(|row| row.screen.id.uuid == uuid) else {
            return false;
        };
        let id = self.rows[index].screen.id.clone();
        let previous = self.rows[index].confirmed;
        if !hardware.available(&id) {
            return false;
        }
        if previous.picture() >= 1.0
            && self
                .curves
                .get(uuid)
                .is_some_and(|curve| curve.baseline.is_some())
        {
            if !self.dim(&id, 1.0, hardware) {
                return false;
            }
            if !self.channels.contains(uuid) {
                return true;
            }
        }
        if !self.channels.contains(uuid) {
            return false;
        }
        let Probe::Live(current, maximum) = self.probe(uuid, hardware, &|| false) else {
            return false;
        };
        let value = hardware_level(ddc_share(current, maximum), Some(previous));
        let level = BrightnessLevel::new(value, BrightnessControl::Ddc, self.extra);
        if !self.dim(&id, level.picture(), hardware) {
            return false;
        }
        self.rows[index].control = BrightnessControl::Ddc;
        self.confirm(index, level);
        true
    }

    fn relevel(&mut self, restore: bool, now: Duration, hardware: &mut impl DisplayHardware) {
        for index in 0..self.rows.len() {
            let row = &mut self.rows[index];
            let id = row.screen.id.clone();
            let previous = row.confirmed;
            let value = if restore && !previous.software {
                previous.hardware()
            } else {
                previous.value
            };
            let level = BrightnessLevel::new(value, row.control, self.extra);
            row.active = None;
            row.pending = None;
            let picture = if restore { 1.0 } else { level.picture() };
            if !self.dim(&id, picture, hardware) {
                if picture < 1.0 {
                    continue;
                }
                self.schedule_retry(&id.uuid, now);
            }
            self.confirm(index, level);
        }
    }

    fn change(
        &mut self,
        index: usize,
        transform: impl FnOnce(BrightnessLevel) -> f64,
        hardware: &mut impl DisplayHardware,
        cancelled: &impl Fn() -> bool,
    ) -> Result<BrightnessLevel, BrightnessError> {
        let row = &self.rows[index];
        let id = row.screen.id.clone();
        let control = row.control;
        let mut previous = row.confirmed;
        if !hardware.available(&id) {
            return Err(BrightnessError::Unavailable);
        }
        let failure = BrightnessError::NotResponding;
        if control == BrightnessControl::System {
            let value = hardware.read_system(&id).ok_or(failure)?;
            previous =
                BrightnessLevel::new(hardware_level(value, Some(previous)), control, self.extra);
            if cancelled() {
                return Err(BrightnessError::Disabled);
            }
            if previous.picture() >= 1.0 && !self.dim_while_active(&id, 1.0, hardware, cancelled) {
                return Err(failure);
            }
            self.rows[index].confirmed = previous;
        } else if control == BrightnessControl::Ddc {
            let Probe::Live(current, maximum) = self.probe(&id.uuid, hardware, cancelled) else {
                return Err(failure);
            };
            let value = hardware_level(ddc_share(current, maximum), Some(previous));
            previous = BrightnessLevel::new(value, control, self.extra);
        }
        if cancelled() {
            return Err(BrightnessError::Disabled);
        }
        let level = BrightnessLevel::new(transform(previous), control, self.extra);
        let ddc_control = matches!(
            control,
            BrightnessControl::Ddc | BrightnessControl::WriteOnlyDdc
        );
        let maximum = self
            .maxima
            .get(&id.uuid)
            .copied()
            .unwrap_or(ASSUMED_MAXIMUM);
        let packet = |value| ddc_write(Vcp::Luminance, ddc_value(value, maximum));
        let wrote = match control {
            BrightnessControl::System => hardware.write_system(&id, level.hardware()),
            _ if ddc_control && level.hardware() != previous.hardware() => {
                hardware.send(&id.uuid, &packet(level.hardware()))
            }
            _ => true,
        };
        if !wrote {
            return Err(failure);
        }
        if !self.dim_while_active(&id, level.picture(), hardware, cancelled) {
            if control == BrightnessControl::System {
                hardware.write_system(&id, previous.hardware());
            }
            if ddc_control {
                hardware.send(&id.uuid, &packet(previous.hardware()));
            }
            return Err(failure);
        }
        self.confirm(index, level);
        self.serial = self.serial.wrapping_add(1);
        self.last_write.insert(id.uuid, self.serial);
        Ok(level)
    }

    fn confirm(&mut self, index: usize, level: BrightnessLevel) {
        let row = &mut self.rows[index];
        self.remembered.insert(row.screen.id.uuid.clone(), level);
        row.confirmed = level;
        row.failed = false;
    }

    fn dim(&mut self, id: &DisplayId, factor: f64, hardware: &mut impl DisplayHardware) -> bool {
        self.dim_while_active(id, factor, hardware, &|| false)
    }

    fn dim_while_active(
        &mut self,
        id: &DisplayId,
        factor: f64,
        hardware: &mut impl DisplayHardware,
        cancelled: &impl Fn() -> bool,
    ) -> bool {
        if cancelled() {
            return false;
        }
        let curve = self.curves.entry(id.uuid.clone()).or_default();
        if let Some(written) = &curve.written {
            let Some(current) = hardware.read_gamma(id) else {
                return false;
            };
            if current != *written {
                *curve = Curve {
                    relinquished: true,
                    ..Curve::default()
                };
            }
        }
        if curve.relinquished {
            return factor >= 1.0;
        }
        if factor >= 1.0 {
            if let Some(baseline) = &curve.baseline {
                if cancelled() || !hardware.write_gamma(id, baseline) {
                    return false;
                }
                *curve = Curve::default();
            }
            return true;
        }
        let sampled;
        let baseline = if let Some(baseline) = &curve.baseline {
            baseline
        } else {
            let Some(gamma) = hardware.read_gamma(id) else {
                return false;
            };
            sampled = gamma;
            &sampled
        };
        let scaled = baseline.scaled(factor);
        if cancelled() || !hardware.write_gamma(id, &scaled) {
            return false;
        }
        if curve.baseline.is_none() {
            curve.baseline = Some(baseline.clone());
        }
        curve.written = Some(scaled);
        true
    }
}

fn hardware_level(reading: f64, previous: Option<BrightnessLevel>) -> f64 {
    if reading == 0.0 {
        previous
            .filter(|level| !level.software)
            .map_or(0.0, |level| level.value.min(0.0))
    } else {
        reading
    }
}

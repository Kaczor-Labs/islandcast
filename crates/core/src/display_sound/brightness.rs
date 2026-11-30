// Ported recovery and slider rules from Vorssaint Utils,
// Sources/Vorssaint/Services/Display/BrightnessService.swift and BrightnessSupport.swift,
// 89d2626, GPL-3.0-or-later. Software dimming uses a shade.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use crate::Rect;

use super::{Fraction, Level, Switch};

const SIGNAL_FLOOR: f32 = 0.05;
const RECONNECT_FLOOR: f32 = 0.25;

/// Live display number paired with a physical display UUID.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DisplayId {
    pub number: u32,
    pub uuid: String,
}

/// A connected, awake display in system enumeration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub id: DisplayId,
    pub name: String,
    /// Global Quartz coordinates, with the primary display's top-left as the origin.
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
            Self::Disabled => "Needs Extra dimming",
            Self::NotResponding => "Not responding",
        })
    }
}

impl std::error::Error for BrightnessError {}

/// Picture dimming operations supplied by the platform.
pub trait PictureDimming {
    /// Draws a static shade for this identity, or removes it at full picture output.
    ///
    /// # Errors
    ///
    /// Return a failure if the display disappeared or the platform rejected the change.
    fn set_picture_output(
        &mut self,
        display: &DisplayId,
        output: Fraction,
    ) -> Result<(), BrightnessError>;

    /// Removes every shade owned by the platform adapter.
    fn clear_shades(&mut self);
}

/// Whether to let external brightness keys adjust picture dimming.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrightnessKeys {
    #[default]
    Native,
    ExternalPicture,
}

/// A Settings row and its confirmed or optimistic slider value.
#[derive(Debug)]
pub struct BrightnessRow {
    pub screen: Screen,
    confirmed: Fraction,
    active: Option<(u64, Fraction)>,
    pending: Option<Fraction>,
    failed: bool,
}

impl BrightnessRow {
    /// Returns the newest requested value, or the last confirmed value.
    pub fn level(&self) -> Fraction {
        self.pending
            .or(self.active.map(|(_, level)| level))
            .unwrap_or(self.confirmed)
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
    level: Fraction,
}

/// Per-display brightness state with in-flight slider writes and session-only recovery.
#[derive(Debug)]
pub struct Brightness {
    enabled: Switch,
    extra_dimming: Switch,
    sleeping: bool,
    listed: bool,
    rows: Vec<BrightnessRow>,
    remembered: HashMap<String, Fraction>,
    sequence: u64,
}

impl Default for Brightness {
    fn default() -> Self {
        Self {
            enabled: Switch::On,
            extra_dimming: Switch::On,
            sleeping: false,
            listed: false,
            rows: Vec::new(),
            remembered: HashMap::new(),
            sequence: 0,
        }
    }
}

impl Brightness {
    pub const DISPLAY_SETTLE: Duration = Duration::from_millis(500);
    pub const WAKE_SETTLE: Duration = Duration::from_secs(3);

    /// Returns controlled rows in enumeration order when brightness controls are visible.
    pub fn rows(&self) -> Option<&[BrightnessRow]> {
        (self.enabled.enabled() && self.listed).then_some(&self.rows)
    }

    /// Returns the Settings caption for the currently supported picture dimming route.
    pub fn caption(&self) -> &'static str {
        match self.extra_dimming {
            Switch::On => "Software dimming",
            Switch::Off => "Needs Extra dimming",
        }
    }

    /// Reports whether the software brightness sliders are enabled.
    pub fn sliders_enabled(&self) -> bool {
        self.enabled.enabled() && self.extra_dimming.enabled() && !self.sleeping
    }

    /// Applies both toggles, clearing shades and queued writes when the controls turn off.
    pub fn set_switches(
        &mut self,
        enabled: Switch,
        extra_dimming: Switch,
        platform: &mut impl PictureDimming,
    ) {
        let was_enabled = self.sliders_enabled();
        self.enabled = enabled;
        self.extra_dimming = extra_dimming;
        if !enabled.enabled() || !extra_dimming.enabled() {
            if was_enabled {
                platform.clear_shades();
            }
            self.remembered.clear();
            for row in &mut self.rows {
                row.confirmed = Fraction::FULL;
                row.active = None;
                row.pending = None;
                row.failed = false;
            }
        }
    }

    /// Refreshes the list after display changes, restoring remembered shades at a safe reconnect floor.
    pub fn refresh(&mut self, screens: Vec<Screen>, platform: &mut impl PictureDimming) {
        self.update_screens(screens, self.sleeping, platform);
    }

    /// Hides the shades immediately and cancels writes before sleep.
    pub fn sleep(&mut self, platform: &mut impl PictureDimming) {
        self.sleeping = true;
        platform.clear_shades();
        for row in &mut self.rows {
            row.confirmed = Fraction::FULL;
            row.active = None;
            row.pending = None;
            row.failed = false;
        }
    }

    /// Reapplies remembered shades after wake using the same safety floor as reconnect.
    pub fn wake(&mut self, screens: Vec<Screen>, platform: &mut impl PictureDimming) {
        self.sleeping = false;
        self.update_screens(screens, true, platform);
    }

    fn update_screens(
        &mut self,
        screens: Vec<Screen>,
        recovering: bool,
        platform: &mut impl PictureDimming,
    ) {
        self.listed = true;
        let mut previous = std::mem::take(&mut self.rows);
        for row in &previous {
            if !screens.iter().any(|screen| screen.id == row.screen.id) {
                let _ = platform.set_picture_output(&row.screen.id, Fraction::FULL);
            }
        }
        let enabled = self.sliders_enabled();
        self.rows = screens
            .into_iter()
            .map(|screen| {
                let old = previous
                    .iter()
                    .position(|row| row.screen.id == screen.id)
                    .map(|index| previous.swap_remove(index));
                let reconnect = recovering || old.is_none();
                let mut row = old.unwrap_or_else(|| BrightnessRow {
                    screen: screen.clone(),
                    confirmed: Fraction::FULL,
                    active: None,
                    pending: None,
                    failed: false,
                });
                row.screen = screen;

                if enabled && let Some(&stored) = self.remembered.get(&row.screen.id.uuid) {
                    let level = if reconnect {
                        Fraction(stored.get().max(reconnect_level().get()))
                    } else {
                        stored
                    };
                    let result = platform.set_picture_output(&row.screen.id, picture_output(level));
                    if result.is_ok() {
                        let changed = row.confirmed != level;
                        row.confirmed = level;
                        if changed || reconnect {
                            row.failed = false;
                        }
                        self.remembered.insert(row.screen.id.uuid.clone(), level);
                    } else {
                        row.failed = true;
                    }
                }

                row
            })
            .collect();
    }

    /// Returns the first display under a key event that Islandcast may control.
    pub fn target_at(&self, x: f64, y: f64, keys: BrightnessKeys) -> Option<&DisplayId> {
        if keys != BrightnessKeys::ExternalPicture || !self.sliders_enabled() {
            return None;
        }
        let row = self
            .rows
            .iter()
            .find(|row| contains(row.screen.bounds, x, y))?;
        (!row.screen.built_in).then_some(&row.screen.id)
    }

    /// Queues a Settings slider value and returns a write when none is already in progress.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite value, an unavailable display, or disabled sliders.
    pub fn request_slider(
        &mut self,
        id: &DisplayId,
        value: f32,
    ) -> Result<Option<SliderWrite>, BrightnessError> {
        let level = Fraction::new(value).ok_or(BrightnessError::InvalidLevel)?;
        if !self.sliders_enabled() {
            return Err(BrightnessError::Disabled);
        }
        let index = self.index(id)?;
        if self.rows[index].active.is_some() {
            self.rows[index].pending = Some(level);
            return Ok(None);
        }
        Ok(Some(self.begin_write(index, level)))
    }

    /// Applies the current slider write and returns the newest queued write, if any.
    pub fn apply_slider(
        &mut self,
        write: SliderWrite,
        platform: &mut impl PictureDimming,
    ) -> Option<SliderWrite> {
        let index = self.index(&write.id).ok()?;
        if self.rows[index].active != Some((write.sequence, write.level)) {
            return None;
        }
        let _ = self.set_level(index, write.level, platform);
        self.rows[index].active = None;
        self.rows[index]
            .pending
            .take()
            .map(|next| self.begin_write(index, next))
    }

    /// Moves a display to the next grid point and returns brightness feedback on success.
    ///
    /// # Errors
    ///
    /// Replay on an unavailable display or a refused write. Discard work cancelled by a switch-off
    /// or sleep.
    pub fn step(
        &mut self,
        id: &DisplayId,
        direction: super::Direction,
        step: super::Step,
        platform: &mut impl PictureDimming,
    ) -> Result<Level, BrightnessError> {
        if !self.sliders_enabled() {
            return Err(BrightnessError::Disabled);
        }
        let index = self.index(id)?;
        let current = self.rows[index].confirmed.get();
        let grid = step.grid();
        let on_grid = current * grid;
        let next = match direction {
            super::Direction::Up => (on_grid + 0.000001).floor() + 1.0,
            super::Direction::Down => (on_grid - 0.000001).ceil() - 1.0,
        };
        let level = Fraction((next / grid).clamp(0.0, 1.0));
        self.set_level(index, level, platform)?;
        Ok(Level::Brightness { picture: level })
    }

    fn index(&self, id: &DisplayId) -> Result<usize, BrightnessError> {
        self.rows
            .iter()
            .position(|row| row.screen.id == *id)
            .ok_or(BrightnessError::Unavailable)
    }

    fn begin_write(&mut self, index: usize, level: Fraction) -> SliderWrite {
        self.sequence = self.sequence.wrapping_add(1);
        let row = &mut self.rows[index];
        row.active = Some((self.sequence, level));
        SliderWrite {
            id: row.screen.id.clone(),
            sequence: self.sequence,
            level,
        }
    }

    fn set_level(
        &mut self,
        index: usize,
        level: Fraction,
        platform: &mut impl PictureDimming,
    ) -> Result<(), BrightnessError> {
        let row = &mut self.rows[index];
        let result = platform.set_picture_output(&row.screen.id, picture_output(level));
        row.failed = result.is_err();
        if result.is_ok() {
            self.remembered.insert(row.screen.id.uuid.clone(), level);
            row.confirmed = level;
        }
        result
    }
}

fn picture_output(level: Fraction) -> Fraction {
    Fraction((1.0 - SIGNAL_FLOOR).mul_add(level.get(), SIGNAL_FLOOR))
}

fn reconnect_level() -> Fraction {
    Fraction((RECONNECT_FLOOR - SIGNAL_FLOOR) / (1.0 - SIGNAL_FLOOR))
}

fn contains(bounds: Rect, x: f64, y: f64) -> bool {
    x >= bounds.x && x < bounds.x + bounds.width && y >= bounds.y && y < bounds.y + bounds.height
}

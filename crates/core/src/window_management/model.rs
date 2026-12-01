// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/WindowCommand.swift @ 876b61dc64397444a8f1c45629530e5657552d3e
// Tinycast/Features/WindowManagement/Model/CustomWindowSize.swift @ 63f29fd06813e8ddf4d32b14ad200accec1f543d
// Tinycast/Features/WindowManagement/Model/WindowLayoutAnchor.swift @ 784a35b61893e430be6a3c7ea91113e294f0ac11
// Tinycast/Features/DeepLinks/Model/CustomWindowSize+DeepLink.swift @ 788237c12519a29b27635d2c1b8e18a4b7cdcbec

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A command group in Settings order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandGroup {
    Halves,
    Quarters,
    Fourths,
    Thirds,
    Sizing,
    Moving,
    Fullscreen,
    Spaces,
}

impl CommandGroup {
    pub const ALL: [Self; 8] = [
        Self::Halves,
        Self::Quarters,
        Self::Fourths,
        Self::Thirds,
        Self::Sizing,
        Self::Moving,
        Self::Fullscreen,
        Self::Spaces,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Halves => "Halves",
            Self::Quarters => "Quarters",
            Self::Fourths => "Fourths",
            Self::Thirds => "Thirds",
            Self::Sizing => "Sizing",
            Self::Moving => "Moving",
            Self::Fullscreen => "Fullscreen",
            Self::Spaces => "Spaces",
        }
    }
}

macro_rules! built_ins {
    ($($variant:ident, $id:literal, $title:literal, $group:ident;)*) => {
        /// A built-in window command available for binding.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum BuiltIn { $($variant,)* }

        impl BuiltIn {
            /// The active catalogue in Settings order.
            pub const ALL: [Self; 39] = [$(Self::$variant,)*];

            /// The stable command identifier.
            pub const fn id(self) -> &'static str {
                match self { $(Self::$variant => $id,)* }
            }

            /// The display name for this command.
            pub const fn title(self) -> &'static str {
                match self { $(Self::$variant => $title,)* }
            }

            /// The group this command belongs to in Settings.
            pub const fn group(self) -> CommandGroup {
                match self { $(Self::$variant => CommandGroup::$group,)* }
            }

            /// Resolves an identifier from the active catalogue.
            pub fn from_id(id: &str) -> Option<Self> {
                match id { $($id => Some(Self::$variant),)* _ => None }
            }
        }
    };
}

built_ins! {
    LeftHalf, "left-half", "Left Half", Halves;
    RightHalf, "right-half", "Right Half", Halves;
    TopHalf, "top-half", "Top Half", Halves;
    BottomHalf, "bottom-half", "Bottom Half", Halves;
    TopLeftQuarter, "top-left-quarter", "Top Left Quarter", Quarters;
    TopRightQuarter, "top-right-quarter", "Top Right Quarter", Quarters;
    BottomLeftQuarter, "bottom-left-quarter", "Bottom Left Quarter", Quarters;
    BottomRightQuarter, "bottom-right-quarter", "Bottom Right Quarter", Quarters;
    FirstThreeFourths, "first-three-fourths", "First Three Fourths", Fourths;
    LastThreeFourths, "last-three-fourths", "Last Three Fourths", Fourths;
    FirstThird, "first-third", "First Third", Thirds;
    CenterThird, "center-third", "Center Third", Thirds;
    LastThird, "last-third", "Last Third", Thirds;
    FirstTwoThirds, "first-two-thirds", "First Two Thirds", Thirds;
    LastTwoThirds, "last-two-thirds", "Last Two Thirds", Thirds;
    Maximize, "maximize", "Maximize", Sizing;
    AlmostMaximize, "almost-maximize", "Almost Maximize", Sizing;
    ReasonableSize, "reasonable-size", "Reasonable Size", Sizing;
    MaximizeHeight, "maximize-height", "Maximize Height", Sizing;
    MaximizeWidth, "maximize-width", "Maximize Width", Sizing;
    Center, "center", "Center", Sizing;
    CenterHalf, "center-half", "Center Half", Sizing;
    CenterTwoThirds, "center-two-thirds", "Center Two Thirds", Sizing;
    MakeLarger, "make-larger", "Make Larger", Sizing;
    MakeSmaller, "make-smaller", "Make Smaller", Sizing;
    Restore, "restore", "Restore Window", Sizing;
    MoveLeft, "move-left", "Move Left", Moving;
    MoveRight, "move-right", "Move Right", Moving;
    MoveUp, "move-up", "Move Up", Moving;
    MoveDown, "move-down", "Move Down", Moving;
    MoveToLeftEdge, "move-to-left-edge", "Move to Left Edge", Moving;
    MoveToRightEdge, "move-to-right-edge", "Move to Right Edge", Moving;
    MoveToTopEdge, "move-to-top-edge", "Move to Top Edge", Moving;
    MoveToBottomEdge, "move-to-bottom-edge", "Move to Bottom Edge", Moving;
    NextDisplay, "next-display", "Move to Next Display", Moving;
    PreviousDisplay, "previous-display", "Move to Previous Display", Moving;
    ToggleFullscreen, "toggle-fullscreen", "Toggle Fullscreen", Fullscreen;
    PreviousSpace, "previous-space", "Switch to Previous Space", Spaces;
    NextSpace, "next-space", "Switch to Next Space", Spaces;
}

/// The permanent identifier of a saved size.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct SizeId(pub(super) Uuid);

impl fmt::Display for SizeId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(out)
    }
}

/// The input was not a UUID.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("invalid custom size ID")]
pub struct ParseSizeIdError;

impl FromStr for SizeId {
    type Err = ParseSizeIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(text)
            .map(Self)
            .map_err(|_| ParseSizeIdError)
    }
}

/// The shared identity for Settings, links and shortcut dispatch.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ActionId {
    BuiltIn(BuiltIn),
    Custom(SizeId),
}

impl ActionId {
    /// Resolves a canonical entry identifier.
    pub fn from_entry_id(entry: &str) -> Option<Self> {
        if let Some(id) = entry.strip_prefix("window-command:") {
            BuiltIn::from_id(id).map(Self::BuiltIn)
        } else {
            entry
                .strip_prefix("window-size:")?
                .parse()
                .ok()
                .map(Self::Custom)
        }
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn(command) => write!(out, "window-command:{}", command.id()),
            Self::Custom(id) => write!(out, "window-size:{id}"),
        }
    }
}

/// An editable dimension unit.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DimensionUnit {
    Points,
    Percent,
}

impl DimensionUnit {
    /// The inclusive upper bound for an authored dimension.
    pub const fn max(self) -> i32 {
        match self {
            Self::Points => 16_000,
            Self::Percent => 100,
        }
    }
}

/// An integer dimension with a point or percent unit.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Dimension {
    pub value: i32,
    pub unit: DimensionUnit,
}

impl fmt::Display for Dimension {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.unit {
            DimensionUnit::Points => write!(out, "{} pt", self.value),
            DimensionUnit::Percent => write!(out, "{}%", self.value),
        }
    }
}

impl Dimension {
    /// Commits an editor value within the selected unit's bounds.
    pub fn clamped(value: i32, unit: DimensionUnit) -> Self {
        Self {
            value: value.clamp(1, unit.max()),
            unit,
        }
    }

    /// Converts units using the editor's visible reference axis, when available.
    pub fn converted(self, unit: DimensionUnit, reference: Option<f64>) -> Self {
        let Some(reference) = reference.filter(|size| size.is_finite() && *size > 0.0) else {
            return Self::clamped(self.value, unit);
        };
        let value = f64::from(self.value);
        let converted = match (self.unit, unit) {
            (DimensionUnit::Points, DimensionUnit::Percent) => value / reference * 100.0,
            (DimensionUnit::Percent, DimensionUnit::Points) => value / 100.0 * reference,
            _ => value,
        };
        Self::clamped(converted.round() as i32, unit)
    }

    /// Commits a number field, clamping whole numbers and keeping the last valid value otherwise.
    pub fn commit(self, input: &str) -> Self {
        input.trim().parse::<i64>().map_or(self, |value| {
            Self::clamped(value.clamp(1, i64::from(self.unit.max())) as i32, self.unit)
        })
    }

    fn from_link(input: &str) -> Option<Self> {
        let input = input.trim();
        let (digits, unit) = input
            .strip_suffix('%')
            .map_or((input, DimensionUnit::Points), |digits| {
                (digits, DimensionUnit::Percent)
            });
        let value = digits.parse().ok()?;
        (1..=unit.max())
            .contains(&value)
            .then_some(Self { value, unit })
    }

    #[cfg(feature = "storage")]
    pub(super) fn length(self, available: f64) -> f64 {
        let value = f64::from(self.value.clamp(1, self.unit.max()));
        let length = match self.unit {
            DimensionUnit::Points => value,
            DimensionUnit::Percent => available * value / 100.0,
        };
        length.max(1.0).min(available)
    }
}

/// One of the nine positions used to anchor a custom size.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    #[default]
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    /// Returns the position name for the custom-size editor and summary.
    pub const fn title(self) -> &'static str {
        use Anchor::*;
        match self {
            TopLeft => "Top Left",
            Top => "Top",
            TopRight => "Top Right",
            Left => "Left",
            Center => "Center",
            Right => "Right",
            BottomLeft => "Bottom Left",
            Bottom => "Bottom",
            BottomRight => "Bottom Right",
        }
    }

    #[cfg(feature = "storage")]
    pub(super) const fn fractions(self) -> (f64, f64) {
        use Anchor::*;
        match self {
            TopLeft => (0.0, 0.0),
            Top => (0.5, 0.0),
            TopRight => (1.0, 0.0),
            Left => (0.0, 0.5),
            Center => (0.5, 0.5),
            Right => (1.0, 0.5),
            BottomLeft => (0.0, 1.0),
            Bottom => (0.5, 1.0),
            BottomRight => (1.0, 1.0),
        }
    }

    fn from_link(input: &str) -> Option<Self> {
        use Anchor::*;
        Some(match input.to_ascii_lowercase().as_str() {
            "top-left" => TopLeft,
            "top" => Top,
            "top-right" => TopRight,
            "left" => Left,
            "center" => Center,
            "right" => Right,
            "bottom-left" => BottomLeft,
            "bottom" => Bottom,
            "bottom-right" => BottomRight,
            _ => return None,
        })
    }
}

/// A point offset to the right and down from a size's anchor.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Offset {
    pub x: i32,
    pub y: i32,
}

impl Offset {
    const LIMIT: i32 = 4_000;

    /// Commits an offset field, clamping whole numbers and keeping the last valid value otherwise.
    pub fn commit_axis(input: &str, previous: i32) -> i32 {
        let limit = i64::from(Self::LIMIT);
        input
            .trim()
            .parse::<i64>()
            .map_or(previous, |value| value.clamp(-limit, limit) as i32)
    }

    fn from_link(input: Option<&str>) -> Option<i32> {
        let value = input.map_or(Some(0), |text| text.parse().ok())?;
        (-Self::LIMIT..=Self::LIMIT)
            .contains(&value)
            .then_some(value)
    }

    #[cfg(feature = "storage")]
    fn clamped(self) -> Self {
        Self {
            x: self.x.clamp(-Self::LIMIT, Self::LIMIT),
            y: self.y.clamp(-Self::LIMIT, Self::LIMIT),
        }
    }
}

/// A size and its placement, usable with or without a library entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct SizeSpec {
    pub width: Dimension,
    pub height: Dimension,
    pub anchor: Anchor,
    #[serde(default, deserialize_with = "offset_or_default")]
    pub offset: Offset,
}

fn offset_or_default<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Offset, D::Error> {
    Ok(Option::<Offset>::deserialize(input)?.unwrap_or_default())
}

impl Default for SizeSpec {
    fn default() -> Self {
        let size = Dimension {
            value: 60,
            unit: DimensionUnit::Percent,
        };
        Self {
            width: size,
            height: size,
            anchor: Anchor::Center,
            offset: Offset::default(),
        }
    }
}

impl SizeSpec {
    #[cfg(feature = "storage")]
    pub(super) fn clamped(self) -> Self {
        Self {
            width: Dimension::clamped(self.width.value, self.width.unit),
            height: Dimension::clamped(self.height.value, self.height.unit),
            offset: self.offset.clamped(),
            ..self
        }
    }
}

/// The editable values for a custom size.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SizeDraft {
    pub name: String,
    #[serde(flatten)]
    pub spec: SizeSpec,
}

#[cfg(feature = "storage")]
impl SizeDraft {
    pub(super) fn cleaned(self) -> Result<Self, super::StoreError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(super::StoreError::EmptyName);
        }
        if name.contains('\0') {
            return Err(super::StoreError::InvalidName);
        }
        Ok(Self {
            name: name.to_owned(),
            spec: self.spec.clamped(),
        })
    }
}

/// A named size with a stable shortcut and link identity.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomSize {
    pub id: SizeId,
    #[serde(flatten)]
    pub draft: SizeDraft,
}

impl CustomSize {
    /// Formats the dimensions, position and any nonzero offset for a Settings row.
    pub fn summary(&self) -> String {
        use fmt::Write as _;

        let spec = self.draft.spec;
        let mut summary = format!("{} × {} · {}", spec.width, spec.height, spec.anchor.title());
        if spec.offset != Offset::default() {
            let _ = write!(summary, " · Offset {}, {} pt", spec.offset.x, spec.offset.y);
        }
        summary
    }
}

/// Window Management preferences independent of the launcher.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub gap: u8,
    pub wraps_displays: bool,
    pub keeps_proportions: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            gap: 0,
            wraps_displays: true,
            keeps_proportions: true,
        }
    }
}

impl Settings {
    /// Clamps the stored gap to 0–64 points.
    pub fn with_gap(self, points: i32) -> Self {
        Self {
            gap: points.clamp(0, 64) as u8,
            ..self
        }
    }
}

/// A validated route from the shared deeplink handler.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WindowLink {
    Saved(ActionId),
    OneOff(OneOffSize),
}

/// A one-off geometry specification validated by the deeplink parser.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct OneOffSize(pub(super) SizeSpec);

impl WindowLink {
    /// Recognizes an active built-in or a custom size identifier.
    pub fn saved(entry: &str) -> Option<Self> {
        ActionId::from_entry_id(entry).map(Self::Saved)
    }

    /// Validates dimensions, anchor and offsets for a one-off size.
    pub fn one_off(
        width: &str,
        height: &str,
        anchor: Option<&str>,
        offsets: (Option<&str>, Option<&str>),
    ) -> Option<Self> {
        let anchor = anchor.map_or(Some(Anchor::Center), Anchor::from_link)?;
        Some(Self::OneOff(OneOffSize(SizeSpec {
            width: Dimension::from_link(width)?,
            height: Dimension::from_link(height)?,
            anchor,
            offset: Offset {
                x: Offset::from_link(offsets.0)?,
                y: Offset::from_link(offsets.1)?,
            },
        })))
    }
}

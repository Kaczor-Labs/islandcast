// Ported from Tinycast, Tinycast/Features/Emoji/Model/EmojiCatalog.swift and Tinycast/Features/Emoji/UI/EmojiCoordinator.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
//! Offline emoji and symbol catalog, picker rules, and persistence.

mod catalog;
mod grid;
mod search;
#[cfg(feature = "storage")]
mod store;

pub use catalog::{Catalog, Entry, KEYWORD_LANGUAGES};
pub use grid::{
    Direction, Filter, Group, Results, Section, SelectionAnchor, move_selection,
    reconcile_selection, results,
};
#[cfg(feature = "storage")]
pub use store::{Store, StoreError};

use std::time::Duration;

/// Catalog categories in browse order.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Category {
    SmileysAndPeople,
    AnimalsAndNature,
    FoodAndDrink,
    Activity,
    TravelAndPlaces,
    Objects,
    Symbols,
    Flags,
    Arrows,
    Currency,
    Math,
    ShapesAndPunctuation,
    CjkSymbols,
    KeysAndTechnical,
}

impl Category {
    /// Categories in menu and browse order.
    pub const ALL: [Self; 14] = [
        Self::SmileysAndPeople,
        Self::AnimalsAndNature,
        Self::FoodAndDrink,
        Self::Activity,
        Self::TravelAndPlaces,
        Self::Objects,
        Self::Symbols,
        Self::Flags,
        Self::Arrows,
        Self::Currency,
        Self::Math,
        Self::ShapesAndPunctuation,
        Self::CjkSymbols,
        Self::KeysAndTechnical,
    ];

    /// English label for the category.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::SmileysAndPeople => "Smileys & People",
            Self::AnimalsAndNature => "Animals & Nature",
            Self::FoodAndDrink => "Food & Drink",
            Self::Activity => "Activity",
            Self::TravelAndPlaces => "Travel & Places",
            Self::Objects => "Objects",
            Self::Symbols => "Symbols",
            Self::Flags => "Flags",
            Self::Arrows => "Arrows",
            Self::Currency => "Currency",
            Self::Math => "Math",
            Self::ShapesAndPunctuation => "Shapes & Punctuation",
            Self::CjkSymbols => "CJK Symbols",
            Self::KeysAndTechnical => "Keys & Technical",
        }
    }

    /// Whether picker actions label entries in this category as symbols.
    #[must_use]
    pub const fn is_symbol(self) -> bool {
        matches!(
            self,
            Self::Symbols
                | Self::Arrows
                | Self::Currency
                | Self::Math
                | Self::ShapesAndPunctuation
                | Self::CjkSymbols
                | Self::KeysAndTechnical
        )
    }
}

/// Five supported column counts, with eight as the preference default.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum Columns {
    Six = 6,
    Seven,
    #[default]
    Eight,
    Nine,
    Ten,
}

impl Columns {
    /// All five density choices.
    pub const ALL: [Self; 5] = [Self::Six, Self::Seven, Self::Eight, Self::Nine, Self::Ten];

    /// Number of cells in a full row.
    #[must_use]
    pub const fn count(self) -> usize {
        self as usize
    }

    /// Applies a bounded zoom change to the session's column count.
    #[must_use]
    pub fn zoom(self, command: Zoom, preferred: Self) -> Self {
        match command {
            Zoom::ActualSize => preferred,
            Zoom::In => Self::from_count(self as u8 - 1).unwrap_or(self),
            Zoom::Out => Self::from_count(self as u8 + 1).unwrap_or(self),
        }
    }

    fn from_count(count: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|&choice| choice as u8 == count)
    }
}

/// A session-only grid density action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Zoom {
    ActualSize,
    In,
    Out,
}

/// The configured skin tone for display and delivery.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum Tone {
    #[default]
    Default,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl Tone {
    /// All six skin tone choices.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Light,
        Self::MediumLight,
        Self::Medium,
        Self::MediumDark,
        Self::Dark,
    ];

    /// English label for the tone.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Light => "Light",
            Self::MediumLight => "Medium Light",
            Self::Medium => "Medium",
            Self::MediumDark => "Medium Dark",
            Self::Dark => "Dark",
        }
    }
}

/// Settings used when a new picker opens.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Preferences {
    pub columns: Columns,
    pub tone: Tone,
}

/// One base glyph's tally, ordered by an externally supplied timestamp when imported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Usage {
    pub glyph: String,
    pub count: i64,
    /// Unix time in milliseconds of the latest use.
    pub last_used: i64,
}

/// A consistent snapshot for the picker or backup.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Library {
    pub pins: Vec<String>,
    /// Usage ordered from most to least recently used.
    pub usage: Vec<Usage>,
}

/// Direction for moving a pin relative to its visible neighbors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PinMove {
    Up,
    Down,
}

/// The behavior requested when a picker glyph is activated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Copy,
    Paste(Paste),
}

impl Action {
    /// Whether to dismiss the picker before completing this action.
    #[must_use]
    pub const fn closes_picker(self) -> bool {
        matches!(self, Self::Copy | Self::Paste(Paste::Close))
    }
}

/// Paste behavior after the clipboard has been written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Paste {
    Close,
    KeepOpen,
}

impl Paste {
    /// Minimum time to settle the clipboard write and any requested activation.
    #[must_use]
    pub const fn delay(self) -> Duration {
        Duration::from_millis(match self {
            Self::Close => 80,
            Self::KeepOpen => 50,
        })
    }
}

#[cfg(test)]
mod tests;

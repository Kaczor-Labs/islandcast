//! Input rules and persistent preferences for Keyboard & Mouse.

pub mod hide_command_m;
pub mod middle_click;
pub mod quit_protection;
mod settings;
pub mod show_desktop;
#[cfg(feature = "storage")]
mod store;
pub mod tap_policy;

pub use settings::{Feature, QuitMode, Settings, Switch};
#[cfg(feature = "storage")]
pub use store::{Store, StoreError};

/// Support for a feature whose platform entry points are loaded at runtime.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeSupport {
    /// All required entry points are available.
    Available,
    /// A required entry point is missing.
    Unsupported,
}

impl RuntimeSupport {
    /// Decides support from the host's lookup results for one feature.
    #[must_use]
    pub fn from_symbols<T>(symbols: impl IntoIterator<Item = Option<T>>) -> Self {
        if symbols.into_iter().all(|symbol| symbol.is_some()) {
            Self::Available
        } else {
            Self::Unsupported
        }
    }
}

/// The modifier bits of an input event, laid out as Core Graphics lays out its event flags.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EventFlags(pub u64);

impl EventFlags {
    /// Either Shift key.
    pub const SHIFT: Self = Self(0x0002_0000);
    /// Either Control key.
    pub const CONTROL: Self = Self(0x0004_0000);
    /// Either Option key.
    pub const ALTERNATE: Self = Self(0x0008_0000);
    /// Either Command key.
    pub const COMMAND: Self = Self(0x0010_0000);
    /// The Fn key.
    pub const SECONDARY_FN: Self = Self(0x0080_0000);

    /// The flags set in either value.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The flags set in both values.
    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Whether the two values share no flag.
    #[must_use]
    pub const fn is_disjoint(self, other: Self) -> bool {
        self.0 & other.0 == 0
    }
}

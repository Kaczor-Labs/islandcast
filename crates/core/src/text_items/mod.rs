//! Saved destinations, reusable text and their shared placeholder language.

use caseless::Caseless as _;
use unicode_normalization::UnicodeNormalization as _;

#[cfg(feature = "storage")]
pub(crate) mod database;

pub mod launcher;
pub mod placeholders;
pub mod quicklinks;
pub mod snippets;
pub mod transfer;

fn fold(text: &str) -> String {
    text.chars().nfd().default_case_fold().nfc().collect()
}

/// Shared switch value for an item whose saved identity survives disabling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Enabled {
    /// Accept activation.
    On,
    /// Keep the record while suppressing activation.
    Off,
}

impl Enabled {
    fn is_on(self) -> bool {
        self == Self::On
    }
}

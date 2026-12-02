// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Model/{HIDKeyMapping,HyperKeyConflictPolicy}.swift and
// the recovery records in Tinycast/Features/HotKeys/Service/KeyboardRemapper.swift.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::PhysicalKey;

pub const SOURCE_KEY: &str = "HIDKeyboardModifierMappingSrc";
pub const DESTINATION_KEY: &str = "HIDKeyboardModifierMappingDst";
pub const MAPPING_PREFIX: &str = "com.apple.keyboard.modifiermapping.";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Mapping {
    pub source: u64,
    pub destination: u64,
}

impl Mapping {
    pub const CAPS_LOCK: u64 = 0x7_0000_0039;
    pub const CAPS_TO_F18: Self = Self {
        source: Self::CAPS_LOCK,
        destination: 0x7_0000_006d,
    };
    pub const CAPS_TO_RIGHT_CONTROL: Self = Self {
        source: Self::CAPS_LOCK,
        destination: 0x7_0000_00e4,
    };

    pub fn replacing(self, existing: &[Self]) -> Vec<Self> {
        existing
            .iter()
            .copied()
            .filter(|entry| entry.source != self.source)
            .chain(std::iter::once(self))
            .collect()
    }

    pub fn restoring(self, original: &[Self], existing: &[Self]) -> Vec<Self> {
        if !self.is_only_mapping_in(existing) {
            return existing.to_vec();
        }
        existing
            .iter()
            .copied()
            .filter(|entry| entry.source != self.source)
            .chain(original.iter().copied())
            .collect()
    }

    pub fn is_only_mapping_in(self, existing: &[Self]) -> bool {
        existing
            .iter()
            .filter(|entry| entry.source == self.source)
            .eq([&self])
    }

    pub fn conflicts(self, existing: &[Self]) -> bool {
        existing
            .iter()
            .any(|entry| entry.source == self.source && *entry != self)
    }

    pub fn parse(value: &Value) -> Vec<Self> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                Some(Self {
                    source: entry.get(SOURCE_KEY)?.as_u64()?,
                    destination: entry.get(DESTINATION_KEY)?.as_u64()?,
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMapping {
    pub original: Vec<Mapping>,
    pub installed: Mapping,
    pub pending: Option<Mapping>,
}

impl SavedMapping {
    /// Prepares a record to persist before changing the keyboard's mapping.
    ///
    /// An already-installed route needs no write. When replacing an owned route, the
    /// record preserves the original mapping and recognizes both sides of the write.
    #[must_use]
    pub fn before_write(
        mapping: Mapping,
        existing: &[Mapping],
        previous: Option<&Self>,
    ) -> Option<Self> {
        if mapping.is_only_mapping_in(existing) {
            return None;
        }
        if let Some(previous) = previous
            && let Some(owned) = previous.owned(existing)
            && owned.source == mapping.source
        {
            return Some(Self {
                original: previous.original.clone(),
                installed: owned,
                pending: Some(mapping),
            });
        }
        Some(Self {
            original: existing
                .iter()
                .copied()
                .filter(|entry| entry.source == mapping.source)
                .collect(),
            installed: mapping,
            pending: None,
        })
    }

    /// Returns a restoration write only while the keyboard still has an owned route.
    #[must_use]
    pub fn restoration(&self, existing: &[Mapping]) -> Option<Vec<Mapping>> {
        let owned = self.owned(existing)?;
        Some(owned.restoring(&self.original, existing))
    }

    pub fn owned(&self, existing: &[Mapping]) -> Option<Mapping> {
        [Some(self.installed), self.pending]
            .into_iter()
            .flatten()
            .find(|entry| entry.is_only_mapping_in(existing))
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    pub boot_session_id: String,
    pub keyboards: BTreeMap<u64, SavedMapping>,
}

impl Recovery {
    pub fn decode(text: &str, boot_session: &str) -> BTreeMap<u64, SavedMapping> {
        serde_json::from_str::<Self>(text)
            .ok()
            .filter(|data| data.boot_session_id == boot_session)
            .map_or_else(BTreeMap::new, |data| data.keyboards)
    }

    pub fn encode(&self) -> String {
        serde_json::json!(self).to_string()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct KeyboardIdentity {
    pub vendor: i64,
    pub product: i64,
}

impl KeyboardIdentity {
    pub fn is_default(self) -> bool {
        self.vendor == 0 && self.product == 0
    }
}

pub fn caps_lock_remaps<'a>(
    preferences: impl IntoIterator<Item = (&'a str, &'a [Mapping])>,
) -> Vec<KeyboardIdentity> {
    let mut identities: Vec<_> = preferences
        .into_iter()
        .filter_map(|(key, mappings)| {
            let suffix = key.strip_prefix(MAPPING_PREFIX)?;
            if !mappings.iter().any(|entry| {
                entry.source == Mapping::CAPS_LOCK && entry.destination != entry.source
            }) {
                return None;
            }
            if suffix.is_empty() {
                return Some(KeyboardIdentity {
                    vendor: 0,
                    product: 0,
                });
            }
            let mut parts = suffix.split('-').filter(|part| !part.is_empty());
            Some(KeyboardIdentity {
                vendor: parts.next()?.parse().ok()?,
                product: parts.next()?.parse().ok()?,
            })
        })
        .collect();
    identities.sort_unstable();
    identities
}

pub fn karabiner_remaps(key: PhysicalKey, config: &[u8]) -> bool {
    if key == PhysicalKey::None {
        return false;
    }
    let Ok(config) = serde_json::from_slice::<Value>(config) else {
        return false;
    };
    let Some(profiles) = config["profiles"].as_array() else {
        return false;
    };
    let selected = |profile: &Value| profile["selected"].as_bool() == Some(true);
    let has_selection = profiles.iter().any(selected);
    fn array(value: &Value) -> &[Value] {
        value.as_array().map_or(&[], Vec::as_slice)
    }
    let maps = |entries: &[Value]| {
        entries
            .iter()
            .any(|entry| entry["from"]["key_code"].as_str() == Some(key.karabiner_name()))
    };
    profiles
        .iter()
        .filter(|profile| !has_selection || selected(profile))
        .any(|profile| {
            maps(array(&profile["simple_modifications"]))
                || array(&profile["devices"])
                    .iter()
                    .any(|device| maps(array(&device["simple_modifications"])))
                || array(&profile["complex_modifications"]["rules"])
                    .iter()
                    .any(|rule| maps(array(&rule["manipulators"])))
        })
}

pub fn is_karabiner_keyboard(name: &str) -> bool {
    name.starts_with("Karabiner DriverKit VirtualHIDKeyboard")
}

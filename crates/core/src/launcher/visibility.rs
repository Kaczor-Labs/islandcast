// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Service/VisibilityStore.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source keeps both sets in `UserDefaults`; here the app stores them.
// Hotkey gating lives with the hot keys (`app_hotkeys.rs`): a hidden row keeps its hot key.

//! Which entries and categories the launcher lists.

use std::collections::BTreeSet;

use super::index::{Entry, Kind};

/// A category that is off lists nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visibility {
    hidden_item_keys: BTreeSet<String>,
    disabled_kinds: BTreeSet<String>,
    /// Moves when the visible set moves, so a cached list knows it is stale.
    revision: u64,
}

impl Visibility {
    pub fn new(hidden_items: Vec<String>, disabled_kinds: Vec<String>) -> Self {
        Self {
            hidden_item_keys: hidden_items.into_iter().collect(),
            disabled_kinds: disabled_kinds.into_iter().collect(),
            revision: 0,
        }
    }

    pub fn hidden_item_keys(&self) -> &BTreeSet<String> {
        &self.hidden_item_keys
    }

    pub fn disabled_kinds(&self) -> &BTreeSet<String> {
        &self.disabled_kinds
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the entry appears in the launcher: its category and the item itself must be on.
    pub fn is_visible(&self, entry: &Entry) -> bool {
        self.is_kind_enabled(entry.kind) && self.is_item_visible(entry.preference_key())
    }

    pub fn is_item_visible(&self, key: &str) -> bool {
        !self.hidden_item_keys.contains(key)
    }

    pub fn set_item_visible(&mut self, visible: bool, key: &str) {
        if self.is_item_visible(key) == visible {
            return;
        }
        if visible {
            self.hidden_item_keys.remove(key);
        } else {
            self.hidden_item_keys.insert(key.to_owned());
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn is_kind_enabled(&self, kind: Kind) -> bool {
        !self.disabled_kinds.contains(kind.id())
    }

    pub fn set_kind_enabled(&mut self, enabled: bool, kind: Kind) {
        if self.is_kind_enabled(kind) == enabled {
            return;
        }
        if enabled {
            self.disabled_kinds.remove(kind.id());
        } else {
            self.disabled_kinds.insert(kind.id().to_owned());
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

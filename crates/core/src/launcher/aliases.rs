// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Service/AliasStore.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source keeps the table in `UserDefaults`; here the app stores it.

//! The user's per-entry aliases, keyed like favorites and ranking by preference key.

use std::collections::BTreeMap;

/// A short name the user gave an entry, by the entry's key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Aliases {
    aliases: BTreeMap<String, String>,
    /// Moves when an alias changes, so a cached ranking knows it is stale.
    revision: u64,
}

impl Aliases {
    /// A stored table obeys the same rule as typing: blank means none.
    pub fn new(aliases: BTreeMap<String, String>) -> Self {
        Self {
            aliases: aliases
                .into_iter()
                .filter(|(_, alias)| !alias.trim().is_empty())
                .collect(),
            revision: 0,
        }
    }

    pub fn all(&self) -> &BTreeMap<String, String> {
        &self.aliases
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn alias(&self, entry_key: &str) -> Option<&str> {
        self.aliases.get(entry_key).map(String::as_str)
    }

    /// Stored as typed, since trimming here would eat the space mid-word, but blank still
    /// means none.
    pub fn set_alias(&mut self, alias: &str, entry_key: &str) {
        let value = (!alias.trim().is_empty()).then_some(alias);
        if self.alias(entry_key) == value {
            return;
        }
        match value {
            Some(alias) => self.aliases.insert(entry_key.to_owned(), alias.to_owned()),
            None => self.aliases.remove(entry_key),
        };
        self.revision = self.revision.wrapping_add(1);
    }
}

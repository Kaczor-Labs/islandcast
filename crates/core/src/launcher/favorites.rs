// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Service/FavoritesStore.swift and
// Tinycast/Features/Launcher/Model/FavoriteSlots.swift, with the tests from
// Tests/FavoritesTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source keeps the keys in `UserDefaults`; here the app stores them.
// Favorite files are not ported, because Islandcast has no file search.

//! The entries pinned to the top of the launcher, and the ⌘-digit each one answers to.

use std::collections::{HashMap, HashSet};

/// The pinned entries' keys, in the order they are shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Favorites {
    keys: Vec<String>,
    /// Moves when the pinning changes, so a cached list knows it is stale.
    revision: u64,
}

impl Favorites {
    pub fn new(keys: Vec<String>) -> Self {
        Self { keys, revision: 0 }
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.keys.iter().any(|stored| stored == key)
    }

    pub fn replace(&mut self, keys: Vec<String>) {
        self.keys = keys;
        self.commit();
    }

    pub fn remove(&mut self, removed: &HashSet<String>) {
        let before = self.keys.len();
        self.keys.retain(|key| !removed.contains(key));
        if self.keys.len() != before {
            self.commit();
        }
    }

    pub fn toggle(&mut self, key: &str) {
        if let Some(index) = self.keys.iter().position(|stored| stored == key) {
            self.keys.remove(index);
        } else {
            self.keys.push(key.to_owned());
        }
        self.commit();
    }

    /// The pair comes from the visible order, so hidden entries keep their slots.
    pub fn exchange(&mut self, first: &str, second: &str) {
        let position = |key: &str| self.keys.iter().position(|stored| stored == key);
        if let (Some(a), Some(b)) = (position(first), position(second))
            && a != b
        {
            self.keys.swap(a, b);
            self.commit();
        }
    }

    fn commit(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Splits `entries` into favorites (in stored order) and the rest (order preserved).
    pub fn ordered<'key, Item: Copy>(
        &self,
        entries: &[Item],
        key: impl Fn(Item) -> &'key str,
    ) -> (Vec<Item>, Vec<Item>) {
        if self.keys.is_empty() {
            return (Vec::new(), entries.to_vec());
        }
        let mut by_key: HashMap<&str, Item> = HashMap::new();
        for &entry in entries {
            by_key.entry(key(entry)).or_insert(entry);
        }
        let favorites = self
            .keys
            .iter()
            .filter_map(|stored| by_key.get(stored.as_str()).copied())
            .collect();
        let rest = entries
            .iter()
            .copied()
            .filter(|&entry| !self.is_favorite(key(entry)))
            .collect();
        (favorites, rest)
    }
}

/// ⌘1…⌘9 then ⌘0 for the tenth; favorites past it are listed but carry no chord.
pub const SLOT_DIGITS: [char; 10] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0'];

/// ANSI number-row key codes in visual order 1…9,0. This is layout-independent.
const NUMBER_ROW_KEY_CODES: [u16; 10] = [18, 19, 20, 21, 23, 22, 26, 28, 25, 29];

/// The favorite a digit launches, or `None` when that key is not a slot.
pub fn slot_for_digit(digit: char) -> Option<usize> {
    SLOT_DIGITS.iter().position(|&slot| slot == digit)
}

/// The favorite a physical number-row key launches, or `None` when that key is not a slot.
pub fn slot_for_key_code(key_code: u16) -> Option<usize> {
    NUMBER_ROW_KEY_CODES
        .iter()
        .position(|&code| code == key_code)
}

pub fn slot_digit(index: usize) -> Option<char> {
    SLOT_DIGITS.get(index).copied()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ten_slots_map_digits_and_key_codes() {
        // Ten digit keys is the ceiling: there is no ⌘10, so the eleventh favorite gets no chord.
        assert_eq!(SLOT_DIGITS.len(), 10);
        assert_eq!(SLOT_DIGITS.iter().collect::<HashSet<_>>().len(), 10);
        assert_eq!(slot_for_digit('1'), Some(0));
        assert_eq!(slot_for_digit('9'), Some(8));
        assert_eq!(slot_for_digit('0'), Some(9));
        assert_eq!(slot_for_digit('a'), None);
        for (index, key_code) in [18, 19, 20, 21, 23, 22, 26, 28, 25, 29]
            .into_iter()
            .enumerate()
        {
            assert_eq!(slot_for_key_code(key_code), Some(index));
        }
        assert_eq!(slot_for_key_code(0), None);
        assert_eq!(slot_digit(0), Some('1'));
        assert_eq!(slot_digit(9), Some('0'));
        assert_eq!(slot_digit(10), None);
        // The row overlay and the key handler must agree, or a row advertises another's chord.
        for index in 0..SLOT_DIGITS.len() {
            assert_eq!(slot_digit(index).and_then(slot_for_digit), Some(index));
        }
    }

    #[test]
    fn a_toggle_appends_and_an_exchange_swaps() {
        let mut favorites = Favorites::default();
        for key in ["a", "b", "c"] {
            favorites.toggle(key);
        }
        assert_eq!(favorites.keys(), ["a", "b", "c"]);
        favorites.exchange("a", "c");
        assert_eq!(favorites.keys(), ["c", "b", "a"]);
        let revision = favorites.revision();
        favorites.exchange("a", "a");
        favorites.exchange("a", "missing");
        assert_eq!(favorites.revision(), revision);
        favorites.toggle("b");
        assert_eq!(favorites.keys(), ["c", "a"]);

        let entries = ["a", "x", "c", "y"];
        let (pinned, rest) = favorites.ordered(&entries, |entry| entry);
        assert_eq!(pinned, ["c", "a"]);
        assert_eq!(rest, ["x", "y"]);
    }
}

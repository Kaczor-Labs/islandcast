//! Caches that hand back what they let go of, so a view can free decoded pictures, and the
//! page-cache limit every SQLite store opens with.

use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// The page cache each small store's connection keeps, in KiB. SQLite's default is 2 MiB.
#[cfg(feature = "storage")]
pub(crate) const SMALL_STORE_KIB: u32 = 256;

/// Caps the connection's page cache at `kib`. SQLite keeps it per connection, never on disk.
#[cfg(feature = "storage")]
pub(crate) fn limit_page_cache(db: &rusqlite::Connection, kib: u32) -> rusqlite::Result<()> {
    db.pragma_update(None, "cache_size", -i64::from(kib))
}

/// A map that holds at most `capacity` values and drops the oldest first. Every value it lets
/// go of is returned, so its owner can release what the value holds.
#[derive(Debug)]
pub struct BoundedCache<K, V> {
    capacity: usize,
    order: VecDeque<K>,
    values: HashMap<K, V>,
}

impl<K: Clone + Eq + Hash, V> BoundedCache<K, V> {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::new(),
            values: HashMap::new(),
        }
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.values.get(key)
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.values.contains_key(key)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Stores `value`, returning the value it replaced and any evicted past the capacity.
    #[must_use]
    pub fn insert(&mut self, key: K, value: V) -> Vec<V> {
        let mut released: Vec<V> = Vec::new();
        match self.values.insert(key.clone(), value) {
            Some(replaced) => released.push(replaced),
            None => self.order.push_back(key),
        }
        while self.values.len() > self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            released.extend(self.values.remove(&oldest));
        }
        released
    }

    /// Empties the cache, returning every value it held.
    #[must_use]
    pub fn clear(&mut self) -> Vec<V> {
        self.order.clear();
        self.values.drain().map(|(_, value)| value).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_cache_returns_every_value_on_clear_and_evicts_past_the_cap() {
        let mut cache = BoundedCache::new(2);
        assert!(cache.insert("a", 1).is_empty());
        assert!(cache.insert("b", 2).is_empty());
        assert_eq!(cache.insert("a", 10), [1], "a replaced value comes back");
        assert_eq!(cache.insert("c", 3), [10], "the oldest key goes first");
        assert_eq!((cache.get("a"), cache.get("b")), (None, Some(&2)));
        assert_eq!(cache.len(), 2);
        let mut cleared = cache.clear();
        cleared.sort_unstable();
        assert_eq!(cleared, [2, 3]);
        assert!(cache.is_empty());
        assert!(
            cache.insert("a", 4).is_empty(),
            "a cleared cache starts over"
        );
    }

    #[cfg(feature = "storage")]
    #[test]
    fn each_store_opens_with_a_small_page_cache() {
        use rusqlite::Connection;

        fn kib(db: &Connection) -> i64 {
            -db.pragma_query_value(None, "cache_size", |row| row.get::<_, i64>(0))
                .unwrap()
        }
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let small = i64::from(SMALL_STORE_KIB);
        let history = crate::clipboard::History::open(&dir.join("clipboard"), 0).unwrap();
        assert_eq!(kib(history.connection().unwrap()), 1_024, "clipboard");
        let stores = [
            (
                "downloads",
                kib(&crate::downloads_extras::Store::open(dir).unwrap().0),
            ),
            (
                "windows",
                kib(&crate::window_management::WindowStore::open(dir).unwrap().db),
            ),
            ("capture", kib(&crate::capture::Store::open(dir).unwrap().0)),
            (
                "keyboard",
                kib(&crate::keyboard_mouse::Store::open(dir).unwrap().0),
            ),
            (
                "display",
                kib(&crate::display_sound::Preferences::open(dir).unwrap().0),
            ),
            (
                "emoji",
                kib(&crate::emoji::Store::open(dir).unwrap().connection),
            ),
            (
                "text",
                kib(&crate::text_items::database::open(dir).unwrap()),
            ),
        ];
        for (store, cache) in stores {
            assert_eq!(cache, small, "{store}");
        }
    }
}

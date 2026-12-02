//! What the island keeps of the pushes: at most `MAX_ENTRIES`, one per id, oldest first.
//! Time is passed in, so nothing here runs on a timer; the caller expires entries when it
//! looks and may wake once at `next_expiry`.

use std::time::Duration;

use super::{PushEvent, Tone};

/// The most entries up at once; a new id beyond this takes the oldest one's place.
pub const MAX_ENTRIES: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Notice {
        title: String,
        detail: Option<String>,
        tone: Tone,
    },
    Progress {
        title: String,
        fraction: f64,
        detail: Option<String>,
    },
    Alert {
        source: String,
        title: String,
        detail: Option<String>,
        target_url: Option<String>,
        tone: Tone,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub item: Item,
    /// When it comes down by itself, on the caller's clock.
    pub expires: Option<Duration>,
}

/// What the closed island shows: alerts first, then progress, then a notice.
#[derive(Clone, Debug, PartialEq)]
pub enum Badge {
    Alerts(usize),
    Progress { title: String, fraction: f64 },
    Notice { title: String, tone: Tone },
}

impl Badge {
    pub fn label(&self) -> String {
        match self {
            Self::Alerts(count) => format!("{count} waiting"),
            Self::Progress { title, fraction } => {
                format!("{title} · {:.0}%", fraction * 100.0)
            }
            Self::Notice { title, .. } => title.clone(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Board(Vec<Entry>);

impl Board {
    /// Applies `event` at `now`, after taking down what has expired. True when anything
    /// changed.
    pub fn apply(&mut self, event: PushEvent, now: Duration) -> bool {
        let expired = self.expire(now);
        let deadline = |ttl: Option<u64>| ttl.map(|secs| now + Duration::from_secs(secs));
        let (id, item, expires) = match event {
            PushEvent::Clear { id } => return self.dismiss(&id) || expired,
            PushEvent::ClearAll => {
                let had = !self.0.is_empty();
                self.0.clear();
                return had || expired;
            }
            PushEvent::Notice {
                id,
                title,
                detail,
                tone,
                ttl_secs,
            } => (
                id,
                Item::Notice {
                    title,
                    detail,
                    tone,
                },
                deadline(ttl_secs),
            ),
            PushEvent::Progress {
                id,
                title,
                fraction,
                detail,
            } => (
                id,
                Item::Progress {
                    title,
                    fraction: fraction.clamp(0.0, 1.0),
                    detail,
                },
                None,
            ),
            PushEvent::Alert {
                id,
                source,
                title,
                detail,
                target_url,
                tone,
                ttl_secs,
            } => (
                id,
                Item::Alert {
                    source,
                    title,
                    detail,
                    target_url,
                    tone,
                },
                deadline(ttl_secs),
            ),
        };
        if let Some(entry) = self.0.iter_mut().find(|entry| entry.id == id) {
            entry.item = item;
            entry.expires = expires;
        } else {
            if self.0.len() >= MAX_ENTRIES {
                self.0.remove(0);
            }
            self.0.push(Entry { id, item, expires });
        }
        true
    }

    /// Takes down the entry with `id`. True when there was one.
    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|entry| entry.id != id);
        self.0.len() != before
    }

    /// Takes down every entry whose time is up at `now`. True when any was.
    pub fn expire(&mut self, now: Duration) -> bool {
        let before = self.0.len();
        self.0
            .retain(|entry| entry.expires.is_none_or(|expires| now < expires));
        self.0.len() != before
    }

    /// The earliest moment an entry comes down by itself.
    pub fn next_expiry(&self) -> Option<Duration> {
        self.0.iter().filter_map(|entry| entry.expires).min()
    }

    /// The entries, newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.0.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn alert_count(&self) -> usize {
        self.0
            .iter()
            .filter(|entry| matches!(entry.item, Item::Alert { .. }))
            .count()
    }

    pub fn badge(&self) -> Option<Badge> {
        let alerts = self.alert_count();
        if alerts > 0 {
            return Some(Badge::Alerts(alerts));
        }
        let newest = |progress: bool| {
            self.entries()
                .find(|entry| matches!(entry.item, Item::Progress { .. }) == progress)
        };
        match newest(true).or_else(|| newest(false))?.item.clone() {
            Item::Progress {
                title, fraction, ..
            } => Some(Badge::Progress { title, fraction }),
            Item::Notice { title, tone, .. } => Some(Badge::Notice { title, tone }),
            Item::Alert { .. } => None,
        }
    }
}

// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/LauncherSuggestions.swift. AGPL-3.0-or-later.

//! What the user reaches for, offered while the search field is empty.

use super::order::{Signals, by_usage};

pub const LIMIT: usize = 5;
/// A just-installed app is offered before it has ever been opened.
pub const RECENT_INSTALL_LIMIT: usize = 2;
/// Seconds an install stays fresh.
pub const RECENT_INSTALL_WINDOW: f64 = 5.0 * 60.0;

/// What decides whether an entry is suggested.
#[derive(Clone, Debug)]
pub struct Traits {
    pub signals: Signals,
    /// Seconds since the Unix epoch.
    pub installed_at: Option<f64>,
    /// A bound shortcut is already a faster way in than this section.
    pub has_hot_key: bool,
    /// A built-in command worth offering someone with no history yet; higher first.
    pub priority: Option<i32>,
}

/// `items` holds only what may be suggested: no favorites and not Islandcast itself.
pub fn select<Item: Copy>(items: &[Item], now: f64, traits: impl Fn(Item) -> Traits) -> Vec<Item> {
    let all: Vec<Traits> = items.iter().map(|&item| traits(item)).collect();
    let signals = |index: usize| all[index].signals.clone();
    let indices = |keep: &dyn Fn(usize) -> bool| -> Vec<usize> {
        (0..all.len()).filter(|&index| keep(index)).collect()
    };
    let mut fresh = by_usage(
        &indices(&|index| is_fresh_install(&all[index], now)),
        signals,
    );
    fresh.truncate(RECENT_INSTALL_LIMIT);
    let used = by_usage(
        &indices(&|index| {
            !fresh.contains(&index)
                && all[index].signals.usage.frecency > 1.0
                && !all[index].has_hot_key
        }),
        signals,
    );
    let mut picked = [fresh, used].concat();
    if picked.len() < LIMIT {
        let mut fill: Vec<(usize, i32)> = indices(&|index| {
            !picked.contains(&index)
                && all[index].signals.alias.is_none()
                && !all[index].has_hot_key
        })
        .into_iter()
        .filter_map(|index| all[index].priority.map(|priority| (index, priority)))
        .collect();
        fill.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        picked.extend(fill.into_iter().map(|(index, _)| index));
    }
    picked.truncate(LIMIT);
    picked.into_iter().map(|index| items[index]).collect()
}

fn is_fresh_install(traits: &Traits, now: f64) -> bool {
    traits.signals.usage.frecency <= 1.0
        && traits
            .installed_at
            .is_some_and(|installed| now - installed < RECENT_INSTALL_WINDOW)
}

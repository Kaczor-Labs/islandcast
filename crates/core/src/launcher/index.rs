// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Service/AppIndex.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the kinds Islandcast lists are kept (applications, commands and
// system actions), so the rules for meetings, extensions, snippets and the other kinds are
// left out. Only an application's hot key is kept here; each other feature keeps its own and
// reports the key caps. The palette caches the results for its current query.
// `localizedCaseInsensitiveCompare` has no Rust counterpart, so names sort by their folded
// form. Reading bundles from disk is in the `mac` crate; `scan` takes what it read.

//! The launcher's entries and the order they are listed in.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use super::aliases::Aliases;
use super::app_hotkeys::AppHotkeys;
use super::command::Command;
use super::favorites::Favorites;
use super::naming::{self, SearchProfile, Sources};
use super::order::{self, CategoryQuery, Query, Signals};
use super::ranking::RankingStore;
use super::search_text::{SearchSensitivity, SearchText};
use super::suggestions::{self, Traits};
use super::system_action;
use super::visibility::Visibility;
use crate::fuzzy;

/// What an entry is; the order here is the order the kinds are listed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Application,
    SystemAction,
    Command,
    WindowCommand,
    Quicklink,
    Snippet,
}

/// Fixed per kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindDescriptor {
    pub label: &'static str,
    pub section_title: &'static str,
    pub open_verb: &'static str,
    /// Only where Settings lists a per-item checkbox to put it back: a hide is never one-way.
    pub can_hide_from_search: bool,
    pub can_reveal_in_finder: bool,
    pub is_symbol_icon: bool,
    /// Breaks a full tie, apps first.
    pub rank_priority: i32,
}

impl Kind {
    // Publication order of supported kinds in Tinycast v0.17.0, Launcher/UI/LauncherList.swift:138.
    fn publication_order(self) -> u8 {
        match self {
            Self::Application => 0,
            Self::Quicklink => 1,
            Self::Snippet => 2,
            Self::SystemAction => 3,
            Self::WindowCommand => 4,
            Self::Command => 5,
        }
    }

    pub const ALL: [Self; 6] = [
        Self::Application,
        Self::SystemAction,
        Self::Command,
        Self::WindowCommand,
        Self::Quicklink,
        Self::Snippet,
    ];

    /// The value stored in settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::SystemAction => "systemAction",
            Self::Command => "command",
            Self::WindowCommand => "windowCommand",
            Self::Quicklink => "quicklink",
            Self::Snippet => "snippet",
        }
    }

    pub fn descriptor(self) -> KindDescriptor {
        match self {
            Self::Application => KindDescriptor {
                label: "Application",
                section_title: "Applications",
                open_verb: "Open Application",
                can_hide_from_search: true,
                can_reveal_in_finder: true,
                is_symbol_icon: false,
                rank_priority: 4,
            },
            Self::SystemAction => KindDescriptor {
                label: "System Action",
                section_title: "System Actions",
                open_verb: "Run System Action",
                can_hide_from_search: true,
                can_reveal_in_finder: false,
                is_symbol_icon: true,
                rank_priority: 3,
            },
            Self::Command => KindDescriptor {
                label: "Command",
                section_title: "Commands",
                open_verb: "Run Command",
                // Settings has no page that lists the commands, so nothing could put one back.
                can_hide_from_search: false,
                can_reveal_in_finder: false,
                is_symbol_icon: true,
                rank_priority: 3,
            },
            Self::WindowCommand => KindDescriptor {
                label: "Window Command",
                section_title: "Window Management",
                open_verb: "Move Window",
                can_hide_from_search: true,
                can_reveal_in_finder: false,
                is_symbol_icon: true,
                rank_priority: 3,
            },
            Self::Quicklink => KindDescriptor {
                label: "Quicklink",
                section_title: "Quicklinks",
                open_verb: "Open Quicklink",
                can_hide_from_search: false,
                can_reveal_in_finder: false,
                is_symbol_icon: true,
                rank_priority: 2,
            },
            Self::Snippet => KindDescriptor {
                label: "Snippet",
                section_title: "Snippets",
                open_verb: "Paste Snippet",
                can_hide_from_search: false,
                can_reveal_in_finder: false,
                is_symbol_icon: true,
                rank_priority: 2,
            },
        }
    }

    fn category_names(self) -> [&'static str; 2] {
        let descriptor = self.descriptor();
        [descriptor.section_title, descriptor.label]
    }

    /// The kind a query names outright.
    pub fn named(query: &CategoryQuery) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| {
            kind.category_names()
                .iter()
                .any(|name| fuzzy::normalized(name) == query.name)
        })
    }

    /// The kinds a query starts to name.
    pub fn matching(query: &CategoryQuery) -> HashSet<Self> {
        if let Some(kind) = Self::named(query) {
            return HashSet::from([kind]);
        }
        Self::ALL
            .into_iter()
            .filter(|kind| {
                kind.category_names()
                    .iter()
                    .any(|name| query.matches(&fuzzy::Candidate::new(name)))
            })
            .collect()
    }
}

/// One row the launcher can list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// A file path, or a `command:…` or `system-action:…` id. Always unique.
    pub id: String,
    /// The clean display name, never with `.app`.
    pub name: String,
    pub bundle_id: Option<String>,
    pub kind: Kind,
    pub primary_installation_id: Option<String>,
    /// Secondary label beside the name, for an entry whose name alone can't say what it is.
    pub subtitle: Option<String>,
    /// A per-item SF Symbol where the kind supports authored icons.
    pub symbol: Option<String>,
    pub text_item_menu: Option<crate::text_items::launcher::TextItemMenu>,
    /// Ordered argument fields for a quicklink selected in root search.
    pub arguments: Vec<crate::text_items::placeholders::Argument>,
    /// Ranked like the name: a translation, a rename, `CFBundleAlternateNames`.
    pub alternate_titles: Vec<String>,
    /// Found by, never ranked by: a declared name.
    pub keywords: Vec<String>,
    /// When it landed on disk, in seconds since the Unix epoch, so a fresh install can be
    /// suggested before its first open.
    pub installed_at: Option<f64>,
    pub search: SearchProfile,
    pub shortcut_keycaps: Vec<String>,
}

impl Entry {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: Kind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            ..Self::default()
        }
    }

    /// Stable identity for learned ranking, favorites, and other per-entry preferences.
    pub fn preference_key(&self) -> &str {
        self.bundle_id.as_deref().unwrap_or(&self.id)
    }

    pub fn is_primary_installation(&self) -> bool {
        self.primary_installation_id
            .as_ref()
            .is_none_or(|primary| *primary == self.id)
    }

    /// Entries with a Settings visibility control can also be hidden from the launcher.
    pub fn can_hide_from_search(&self) -> bool {
        self.kind.descriptor().can_hide_from_search
            || matches!(
                super::command::Command::for_entry_id(&self.id),
                Some(super::command::Command::SearchEmoji | super::command::Command::SearchFiles)
            )
    }

    pub fn kind_label(&self) -> &'static str {
        self.kind.descriptor().label
    }

    /// Built once per index change, never per keystroke.
    pub fn build_search_profile(&mut self) {
        self.search = naming::profile(&Sources {
            name: self.name.clone(),
            alternate_titles: self.alternate_titles.clone(),
            subtitle: self.subtitle.clone(),
            keywords: self.keywords.clone(),
        });
    }

    pub fn add_alternate_title(&mut self, candidate: &str) {
        let folded = fuzzy::normalized(candidate);
        let exists = std::iter::once(&self.name)
            .chain(&self.alternate_titles)
            .any(|existing| fuzzy::normalized(existing) == folded);
        if !candidate.is_empty() && !exists {
            self.alternate_titles.push(candidate.to_owned());
        }
    }
}

/// What the scan read from one application bundle on disk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScannedBundle {
    /// The bundle's resolved path.
    pub path: String,
    pub bundle_id: Option<String>,
    /// The names the bundle carries, the display name first; empty when it carries none.
    pub names: Vec<String>,
    /// `CFBundleAlternateNames`, raw.
    pub alternate_names: Vec<String>,
    /// The name the Info.plist declares.
    pub declared_name: Option<String>,
    /// `CFBundleShortVersionString`.
    pub version: Option<String>,
    pub installed_at: Option<f64>,
}

/// Turns the bundles found, in scan order, into the application entries, sorted by name.
///
/// `abbreviate` shortens a folder's path for a subtitle, as the tilde does.
pub fn scan(bundles: Vec<ScannedBundle>, abbreviate: impl Fn(&str) -> String) -> Vec<Entry> {
    let mut index_by_bundle_id: HashMap<String, usize> = HashMap::new();
    let mut paths = HashSet::new();
    let mut result: Vec<Entry> = Vec::new();
    for bundle in bundles {
        if !paths.insert(bundle.path.clone()) {
            continue;
        }
        let file_name = naming::stripping_app_extension(file_name(&bundle.path)).to_owned();
        let mut names = bundle.names.into_iter();
        let mut entry = Entry::new(
            bundle.path,
            names.next().unwrap_or_else(|| file_name.clone()),
            Kind::Application,
        );
        entry.bundle_id = bundle.bundle_id;
        entry.subtitle = bundle.version;
        entry.alternate_titles = names.chain(bundle.alternate_names).collect();
        entry.keywords = bundle.declared_name.into_iter().collect();
        entry.installed_at = bundle.installed_at;
        entry.add_alternate_title(&file_name);
        if let Some(bundle_id) = &entry.bundle_id {
            if let Some(&first) = index_by_bundle_id.get(bundle_id) {
                entry.primary_installation_id = Some(result[first].id.clone());
                result[first].primary_installation_id = Some(result[first].id.clone());
            } else {
                index_by_bundle_id.insert(bundle_id.clone(), result.len());
            }
        }
        result.push(entry);
    }

    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, entry) in result.iter().enumerate() {
        by_name
            .entry(fuzzy::normalized(&entry.name))
            .or_default()
            .push(index);
    }
    for group in by_name.values() {
        let mut by_version: HashMap<String, usize> = HashMap::new();
        for &index in group {
            *by_version
                .entry(result[index].subtitle.clone().unwrap_or_default())
                .or_default() += 1;
        }
        for &index in group {
            let entry = &mut result[index];
            if group.len() == 1 && entry.primary_installation_id.is_none() {
                entry.subtitle = None;
                continue;
            }
            let shared = by_version[entry.subtitle.as_deref().unwrap_or_default()] > 1;
            if entry.subtitle.is_none() || shared {
                let folder = abbreviate(parent_folder(&entry.id));
                entry.subtitle = Some(match entry.subtitle.take() {
                    Some(version) => format!("{version} · {folder}"),
                    None => folder,
                });
            }
        }
    }
    result.sort_by(|a, b| {
        caseless_compare(&a.name, &b.name)
            .then(
                b.is_primary_installation()
                    .cmp(&a.is_primary_installation()),
            )
            .then(a.id.cmp(&b.id))
    });
    named(result)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent_folder(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(end) => &path[..end],
    }
}

/// Case-blind, as the lists sort their names.
pub fn caseless_compare(left: &str, right: &str) -> Ordering {
    fuzzy::normalized(left).cmp(&fuzzy::normalized(right))
}

fn named(mut entries: Vec<Entry>) -> Vec<Entry> {
    for entry in &mut entries {
        entry.build_search_profile();
    }
    entries
}

/// The system actions as entries, sorted by name.
pub fn system_action_entries() -> Vec<Entry> {
    let mut entries: Vec<Entry> = system_action::ALL
        .iter()
        .map(|action| {
            let mut entry = Entry::new(action.entry_id(), action.name(), Kind::SystemAction);
            entry.alternate_titles = vec![action.name().to_owned()];
            entry
        })
        .collect();
    entries.sort_by(|a, b| caseless_compare(&a.name, &b.name));
    entries
}

/// The stored state one ordering pass reads.
#[derive(Clone, Copy, Debug)]
pub struct Stores<'stores> {
    pub visibility: &'stores Visibility,
    pub favorites: &'stores Favorites,
    pub ranking: &'stores RankingStore,
    pub aliases: &'stores Aliases,
    pub hotkeys: &'stores AppHotkeys,
    /// The hot keys the other features reported, by entry id.
    pub hotkey_caps: &'stores HashMap<String, Vec<String>>,
    pub shows_suggestions: bool,
    pub sensitivity: SearchSensitivity,
    /// Seconds since the Unix epoch, read once for the whole pass.
    pub now: f64,
}

/// The launcher's rows in order, with the size of each leading section at their head.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Results {
    /// Positions in [`Index::entries`].
    pub entries: Vec<usize>,
    pub favorite_count: usize,
    pub suggestion_count: usize,
    pub match_count: usize,
}

/// Islandcast opening itself goes nowhere, so it is never suggested.
const OWN_BUNDLE_PREFIX: &str = "com.kaczor-labs.islandcast";

/// Every entry the launcher can list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    search_entries: Arc<Vec<Entry>>,
}

impl Index {
    /// Each slice arrives in its own display order; the slice order is the section order.
    pub fn new(applications: Vec<Entry>, commands: Vec<Entry>) -> Self {
        let mut search_entries = applications;
        search_entries.extend(named(system_action_entries()));
        search_entries.extend(named(commands));
        Self {
            search_entries: Arc::new(search_entries),
        }
    }

    /// Replaces one feature's slice without disturbing the other kinds.
    pub fn replace_kind(&mut self, kind: Kind, entries: Vec<Entry>) {
        let indexed = Arc::make_mut(&mut self.search_entries);
        indexed.retain(|entry| entry.kind != kind);
        let start = indexed
            .partition_point(|entry| entry.kind.publication_order() < kind.publication_order());
        indexed.splice(start..start, named(entries));
    }

    /// Replaces the commands one feature owns, and keeps the commands sorted by name.
    pub fn replace_commands(
        &mut self,
        owns: impl Fn(&str) -> bool,
        entries: impl IntoIterator<Item = Entry>,
    ) {
        let indexed = Arc::make_mut(&mut self.search_entries);
        indexed.retain(|entry| entry.kind != Kind::Command || !owns(&entry.id));
        let start = indexed.partition_point(|entry| entry.kind != Kind::Command);
        indexed.splice(start..start, named(entries.into_iter().collect()));
        let end = start
            + indexed[start..]
                .iter()
                .take_while(|entry| entry.kind == Kind::Command)
                .count();
        indexed[start..end].sort_by(|left, right| caseless_compare(&left.name, &right.name));
    }

    /// Replaces the scanned application slice after the launcher closes.
    pub fn replace_applications(&mut self, scanned: Self) {
        let indexed = Arc::make_mut(&mut self.search_entries);
        indexed.retain(|entry| entry.kind != Kind::Application);
        indexed.splice(
            0..0,
            Arc::unwrap_or_clone(scanned.search_entries)
                .into_iter()
                .filter(|entry| entry.kind == Kind::Application),
        );
    }

    pub(super) fn snapshot(&self) -> Weak<Vec<Entry>> {
        Arc::downgrade(&self.search_entries)
    }

    pub(super) fn matches_snapshot(&self, snapshot: &Weak<Vec<Entry>>) -> bool {
        std::ptr::eq(Arc::as_ptr(&self.search_entries), snapshot.as_ptr())
    }

    pub fn entries(&self) -> &[Entry] {
        &self.search_entries
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.search_entries.iter().find(|entry| entry.id == id)
    }

    /// What a query finds, each application once: a second installation stands behind the
    /// first.
    pub fn matches(&self, query: &str, stores: Stores<'_>) -> Vec<usize> {
        let matched = self.search_results(query.trim(), stores).entries;
        let entries = &self.search_entries;
        if matched
            .iter()
            .all(|&index| entries[index].is_primary_installation())
        {
            return matched;
        }
        let mut seen = HashSet::new();
        matched
            .into_iter()
            .filter_map(|index| {
                let representative = entries[index]
                    .primary_installation_id
                    .as_deref()
                    .and_then(|id| entries.iter().position(|entry| entry.id == id))
                    .unwrap_or(index);
                seen.insert(representative).then_some(representative)
            })
            .collect()
    }

    /// One kind's list in Settings, in index order. It never filters by visibility, so a hidden
    /// row stays listed, and a query only narrows it: ranking order would move the row being
    /// edited out from under the caret.
    /// Only an app's primary installation is listed, since every copy shares its settings
    /// (Tinycast/Features/Launcher/Service/AppIndex.swift:694-706).
    pub fn settings_items(&self, kind: Kind, query: &str, stores: Stores<'_>) -> Vec<usize> {
        let scoped = (0..self.search_entries.len()).filter(|&index| {
            let entry = &self.search_entries[index];
            entry.kind == kind && entry.is_primary_installation()
        });
        if query.is_empty() {
            return scoped.collect();
        }
        let matched: HashSet<usize> = self.matches(query, stores).into_iter().collect();
        scoped.filter(|index| matched.contains(index)).collect()
    }

    pub fn ordered_results(&self, query: &str, stores: Stores<'_>) -> Results {
        let q = query.trim();
        let entries = &self.search_entries;
        let is_visible = |&index: &usize| stores.visibility.is_visible(&entries[index]);
        // Filtering stays downstream of the match, so a hidden entry never shifts a ranking.
        let matched = self.search_results(q, stores);
        let visible: Vec<usize> = matched.entries.iter().copied().filter(is_visible).collect();
        if !q.is_empty() {
            let match_count = matched.entries[..matched.match_count]
                .iter()
                .filter(|index| is_visible(index))
                .count();
            return Results {
                entries: visible,
                match_count,
                ..Results::default()
            };
        }
        let primary: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|&index| entries[index].is_primary_installation())
            .collect();
        let (favorites, rest) = stores
            .favorites
            .ordered(&primary, |index| entries[index].preference_key());
        let suggested = if stores.shows_suggestions {
            self.suggestions(&rest, stores)
        } else {
            Vec::new()
        };
        let shown: HashSet<usize> = favorites.iter().chain(&suggested).copied().collect();
        let remaining: Vec<usize> = visible
            .into_iter()
            .filter(|index| !shown.contains(index))
            .collect();
        let rest = self.by_usage(&remaining, stores);
        Results {
            favorite_count: favorites.len(),
            suggestion_count: suggested.len(),
            match_count: 0,
            entries: [favorites, suggested, rest].concat(),
        }
    }

    /// Ranked matches lead so Return still opens the best one; a started category only appends.
    fn search_results(&self, q: &str, stores: Stores<'_>) -> Results {
        let all: Vec<usize> = (0..self.search_entries.len()).collect();
        if q.is_empty() {
            return Results {
                entries: all,
                ..Results::default()
            };
        }
        let category = CategoryQuery::new(q);
        if let Some(kind) = Kind::named(&category) {
            // Slice order is section order, so filtering keeps sections and selection aligned.
            let listed: Vec<usize> = all
                .into_iter()
                .filter(|&index| {
                    let entry = &self.search_entries[index];
                    entry.kind == kind || fuzzy::normalized(&entry.name) == category.name
                })
                .collect();
            return Results {
                entries: self.by_usage(&listed, stores),
                ..Results::default()
            };
        }
        let ranked = order::ranked(
            &all,
            &Query::new(q),
            stores.sensitivity,
            RESULT_LIMIT,
            |index| &self.search_entries[index].search,
            |index| self.signals(index, stores),
        );
        let kinds = Kind::matching(&category);
        let listed: Vec<usize> = if kinds.is_empty() {
            Vec::new()
        } else {
            let remainder: Vec<usize> = all
                .into_iter()
                .filter(|index| {
                    kinds.contains(&self.search_entries[*index].kind) && !ranked.contains(index)
                })
                .collect();
            self.by_usage(&remainder, stores)
        };
        Results {
            match_count: ranked.len(),
            entries: [ranked, listed].concat(),
            ..Results::default()
        }
    }

    /// Orders each run of one kind by use, keeping the runs where they are.
    fn by_usage(&self, entries: &[usize], stores: Stores<'_>) -> Vec<usize> {
        let mut ordered = Vec::with_capacity(entries.len());
        for run in
            entries.chunk_by(|&a, &b| self.search_entries[a].kind == self.search_entries[b].kind)
        {
            ordered.extend(order::by_usage(run, |index| self.signals(index, stores)));
        }
        ordered
    }

    fn suggestions(&self, entries: &[usize], stores: Stores<'_>) -> Vec<usize> {
        let eligible: Vec<usize> = entries
            .iter()
            .copied()
            .filter(|&index| {
                !self.search_entries[index]
                    .bundle_id
                    .as_deref()
                    .is_some_and(|bundle_id| bundle_id.starts_with(OWN_BUNDLE_PREFIX))
            })
            .collect();
        suggestions::select(&eligible, stores.now, |index| Traits {
            signals: self.signals(index, stores),
            installed_at: self.search_entries[index].installed_at,
            has_hot_key: self.has_hot_key(index, stores),
            priority: Command::for_entry_id(&self.search_entries[index].id)
                .and_then(Command::suggestion_priority),
        })
    }

    /// Whichever feature holds it: an application's, a window command's on its entry, or one
    /// a feature reported.
    fn has_hot_key(&self, index: usize, stores: Stores<'_>) -> bool {
        let entry = &self.search_entries[index];
        !entry.shortcut_keycaps.is_empty()
            || stores.hotkey_caps.contains_key(&entry.id)
            || stores.hotkeys.chord_of(entry).is_some()
    }

    fn signals(&self, index: usize, stores: Stores<'_>) -> Signals {
        let entry = &self.search_entries[index];
        let key = entry.preference_key();
        Signals {
            alias: stores.aliases.alias(key).map(SearchText::folded),
            usage: stores.ranking.usage(key, stores.now),
            priority: entry.kind.descriptor().rank_priority,
            title: entry.name.clone(),
            boosted_terms: HashSet::new(),
        }
    }
}

/// How many ranked matches one query lists.
const RESULT_LIMIT: usize = 200;

// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileIndex.swift.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicBool, Ordering},
};

use islandcast_core::file_search::{Filter, Hit, Policy, Query, Ranking};
use objc2::rc::autoreleasepool;

use super::crawler::{Child, Lister, NoMaterialization};
use super::snapshot::Snapshot;
use super::watcher::{Events, Watcher};
use super::workspace::TypeFilter;

const REBUILD_THRESHOLD: usize = 100_000;

#[derive(Default)]
struct Overlay {
    removed: HashSet<usize>,
    folders: BTreeMap<PathBuf, BTreeMap<String, Child>>,
    count: usize,
    recent_revision: usize,
}

impl Overlay {
    fn remove_tree(&mut self, snapshot: &Snapshot, index: usize) {
        let mut pending = vec![index];
        while let Some(index) = pending.pop() {
            if !self.removed.insert(index) {
                continue;
            }
            let row = snapshot.row(index);
            if row.directory {
                pending.extend(row.children());
            } else if row.prior == 2 {
                self.recent_revision += 1;
            }
        }
    }

    fn remove_live_tree(&mut self, path: &Path) {
        let paths: Vec<_> = self
            .folders
            .range(path.to_owned()..)
            .map(|(folder, _)| folder)
            .take_while(|folder| folder.starts_with(path))
            .cloned()
            .collect();
        for folder in paths {
            if let Some(children) = self.folders.remove(&folder) {
                self.count -= children.len();
                self.recent_revision += children
                    .values()
                    .filter(|child| !child.directory && child.prior == 2)
                    .count();
            }
        }
    }
}

struct IndexData {
    snapshot: Snapshot,
    policy: Policy,
    roots: Vec<PathBuf>,
    live: RwLock<Overlay>,
    lister: Mutex<Option<Lister>>,
}

/// A mapped snapshot and the event-driven changes since it was built.
#[derive(Clone)]
pub struct Index(Arc<IndexData>);

#[derive(Clone, Copy, Debug)]
pub enum Change {
    Updated { items: usize, recent_changed: bool },
    Rebuild,
}

impl Index {
    pub fn load(path: &Path, policy: Policy) -> Option<Self> {
        let snapshot = Snapshot::open(path, &policy)?;
        let roots = snapshot.roots();
        Some(Self(Arc::new(IndexData {
            snapshot,
            policy,
            roots,
            live: RwLock::default(),
            lister: Mutex::default(),
        })))
    }

    pub fn items(&self) -> usize {
        let live = self.0.live.read().expect("file overlay lock");
        self.0.snapshot.entries().len() - live.removed.len() + live.count
    }

    pub fn built_at(&self) -> u64 {
        self.0.snapshot.built_at
    }

    pub fn watch(&self, changed: impl Fn(Change) + Send + Sync + 'static) -> Option<Watcher> {
        let index = self.clone();
        Watcher::start(
            &self.0.roots,
            self.0.snapshot.event,
            Box::new(move |events| {
                if let Some(change) = index.apply(events) {
                    changed(change);
                }
            }),
        )
    }

    fn apply(&self, events: Events) -> Option<Change> {
        let Events::Folders(folders) = events else {
            return Some(Change::Rebuild);
        };
        let data = &self.0;
        let mut lister = data.lister.lock().expect("file directory lister lock");
        let mut live = data.live.write().expect("file overlay lock");
        let before = (live.count, live.removed.len(), live.recent_revision);
        for (folder, recursive) in folders {
            if recursive && data.roots.iter().any(|root| root.starts_with(&folder)) {
                return Some(Change::Rebuild);
            }
            let base = data.snapshot.find(&folder).filter(|index| {
                data.snapshot.row(*index).directory && !live.removed.contains(index)
            });
            let in_overlay = folder
                .parent()
                .and_then(|parent| live.folders.get(parent))
                .and_then(|entries| entries.get(folder.file_name()?.to_str()?))
                .is_some_and(|child| child.directory);
            if base.is_none() && !in_overlay {
                continue;
            }
            let lister = lister.get_or_insert_with(|| Lister::new(&data.policy));
            let mut pending = vec![(folder, base, recursive)];
            while let Some((folder, base, recursive)) = pending.pop() {
                let Ok(listed) = lister.list(&folder, &data.policy) else {
                    continue;
                };
                let mut updated: BTreeMap<_, _> = listed
                    .into_iter()
                    .map(|entry| (entry.name.clone(), entry))
                    .collect();
                let previous = live.folders.remove(&folder).unwrap_or_default();
                live.count -= previous.len();
                if let Some(base) = base {
                    for index in data.snapshot.row(base).children() {
                        if live.removed.contains(&index) {
                            continue;
                        }
                        let row = data.snapshot.row(index);
                        let name = data.snapshot.name(row.name);
                        let current = updated.get(name);
                        if !recursive
                            && current.is_some_and(|item| {
                                item.directory == row.directory
                                    && (row.directory
                                        || row.prior != 2
                                        || row.modified == item.modified)
                            })
                        {
                            updated.remove(name);
                            continue;
                        }
                        live.remove_tree(&data.snapshot, index);
                        if row.directory {
                            live.remove_live_tree(&folder.join(name));
                        }
                    }
                }
                for (name, entry) in &previous {
                    let current = updated.get(name);
                    if entry.directory && (recursive || !current.is_some_and(|item| item.directory))
                    {
                        live.remove_live_tree(&folder.join(name));
                    }
                    if !entry.directory
                        && entry.prior == 2
                        && current.is_none_or(|current| current.directory)
                    {
                        live.recent_revision += 1;
                    }
                }
                for child in updated.values() {
                    if child.directory {
                        let path = folder.join(&child.name);
                        if !live.folders.contains_key(&path) {
                            pending.push((path, None, false));
                        }
                    } else if child.prior == 2 && previous.get(&child.name) != Some(child) {
                        live.recent_revision += 1;
                    }
                }
                live.count += updated.len();
                // Keep even an empty live directory marked so a duplicate event needn't walk it.
                if in_overlay || !updated.is_empty() || base.is_none() {
                    live.folders.insert(folder, updated);
                }
            }
        }
        if live.removed.len() + live.count > REBUILD_THRESHOLD {
            return Some(Change::Rebuild);
        }
        (before != (live.count, live.removed.len(), live.recent_revision)).then(|| {
            Change::Updated {
                items: data.snapshot.entries().len() - live.removed.len() + live.count,
                recent_changed: before.2 != live.recent_revision,
            }
        })
    }

    pub fn search(&self, text: &str, filter: Filter, cancelled: &AtomicBool) -> Vec<Hit> {
        autoreleasepool(|_| self.find(text, filter, cancelled))
    }

    fn find(&self, text: &str, filter: Filter, cancelled: &AtomicBool) -> Vec<Hit> {
        let data = &self.0;
        let mut types = TypeFilter::new(filter);
        let query = Query::prepare(text);
        let location = query
            .as_ref()
            .and_then(|query| direct(query, &data.policy.home, &mut types));
        if query.as_ref().is_some_and(|query| !query.has_terms()) {
            return location.into_iter().collect();
        }
        let live = data.live.read().expect("file overlay lock");
        let mut ranking = Ranking::default();
        let snapshot = &data.snapshot;
        let mut live_names = HashMap::new();
        let Some(query) = query else {
            for index in snapshot.entries() {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let row = snapshot.row(index);
                if row.prior == 2
                    && !row.directory
                    && !live.removed.contains(&index)
                    && types.accepts(snapshot.name(row.name), false)
                {
                    ranking.recent(row.modified, || snapshot.path(index));
                }
            }
            for (folder, children) in &live.folders {
                for child in children
                    .values()
                    .filter(|child| child.prior == 2 && !child.directory)
                {
                    if types.accepts(&child.name, false) {
                        ranking.recent(child.modified, || folder.join(&child.name));
                    }
                }
            }
            return ranking.finish(&data.policy.home, None);
        };
        let mut names = Vec::with_capacity(snapshot.name_ids().len());
        for id in snapshot.name_ids() {
            if cancelled.load(Ordering::Relaxed) {
                return Vec::new();
            }
            names
                .push(query.name_match_with_mask(snapshot.name(id as u32), snapshot.name_mask(id)));
        }
        for index in snapshot.entries() {
            if cancelled.load(Ordering::Relaxed) {
                return Vec::new();
            }
            let row = snapshot.row(index);
            if let Some(score) = names[row.name as usize].score
                && !live.removed.contains(&index)
                && types.accepts(snapshot.name(row.name), row.directory)
            {
                ranking.name(score, row.prior, row.directory, || snapshot.path(index));
            }
        }
        for (folder, children) in &live.folders {
            for child in children.values() {
                let matched = live_names
                    .entry(child.name.as_str())
                    .or_insert_with(|| query.name_match(&child.name));
                if let Some(score) = matched.score
                    && types.accepts(&child.name, child.directory)
                {
                    ranking.name(score, child.prior, child.directory, || {
                        folder.join(&child.name)
                    });
                }
            }
        }
        let every = query.folder_mask();
        if every != 0 && ranking.has_room_for_folders() {
            let mut inherited = vec![0; snapshot.entries().end];
            for index in snapshot.entries() {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                if live.removed.contains(&index) {
                    continue;
                }
                let row = snapshot.row(index);
                let m = names[row.name as usize];
                let terms = inherited[row.parent as usize];
                if row.directory {
                    inherited[index] = terms | m.word_starts;
                }
                if let Some(score) = m.folder_score
                    && m.score.is_none()
                    && m.held | terms == every
                    && types.accepts(snapshot.name(row.name), row.directory)
                {
                    ranking.folder(score, row.prior, row.directory, || snapshot.path(index));
                }
            }
            for (folder, children) in &live.folders {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let terms = data
                    .roots
                    .iter()
                    .find_map(|root| folder.strip_prefix(root).ok())
                    .map_or(0, |relative| {
                        relative.iter().fold(0, |terms, name| {
                            terms
                                | name
                                    .to_str()
                                    .map_or(0, |name| query.name_match(name).word_starts)
                        })
                    });
                if terms == 0 {
                    continue;
                }
                for child in children.values() {
                    let m = live_names[child.name.as_str()];
                    if let Some(score) = m.folder_score
                        && m.score.is_none()
                        && m.held | terms == every
                        && types.accepts(&child.name, child.directory)
                    {
                        ranking.folder(score, child.prior, child.directory, || {
                            folder.join(&child.name)
                        });
                    }
                }
            }
        }
        ranking.finish(&data.policy.home, location)
    }
}

pub(super) fn direct(query: &Query, home: &Path, types: &mut TypeFilter) -> Option<Hit> {
    let location = query.location.as_deref()?;
    let path = if location == "~" {
        home.to_owned()
    } else if let Some(tail) = location.strip_prefix("~/") {
        home.join(tail)
    } else {
        PathBuf::from(location)
    };
    let _no_downloads = NoMaterialization::enter();
    let path = path.canonicalize().ok()?;
    let directory = path.metadata().ok()?.is_dir();
    if location.ends_with('/') && !directory {
        return None;
    }
    let hit = Hit::new(path, directory, home);
    types.accepts(&hit.name, directory).then_some(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_search::crawler;
    use crate::file_search::snapshot;
    use islandcast_core::file_search::Preferences;
    use std::fs;

    #[test]
    fn a_live_directory_diff_replaces_a_subtree_and_replays_idempotently() {
        let fixture = tempfile::tempdir().expect("create an isolated file search fixture");
        let home = fixture.path().canonicalize().unwrap();
        let scope = home.join("Documents");
        let before = scope.join("Before");
        fs::create_dir_all(&before).unwrap();
        fs::write(before.join("Draft.md"), b"draft").unwrap();

        let policy = Policy::new(
            &Preferences {
                scopes: vec!["~/Documents".into()],
                ..Preferences::default()
            },
            home.clone(),
        );
        let path = home.join("index.bin");
        let roots = vec![scope.clone()];
        let listings = crawler::crawl(&policy, roots.clone());
        snapshot::write(&path, &policy, &roots, listings, 17).unwrap();
        let index = Index::load(&path, policy).expect("map the fixture snapshot");
        let cancel = AtomicBool::new(false);
        let get = |query| index.search(query, Filter::All, &cancel);

        assert_eq!(index.items(), 2);
        assert_eq!(get("before draft")[0].path, before.join("Draft.md"));
        let after = scope.join("After");
        fs::rename(&before, &after).unwrap();
        let event = || Events::Folders(BTreeMap::from([(scope.clone(), false)]));
        assert!(matches!(
            index.apply(event()),
            Some(Change::Updated {
                items: 2,
                recent_changed: true
            })
        ));
        assert!(
            index.apply(event()).is_none(),
            "replaying the same event is a no-op"
        );
        assert!(get("before draft").is_empty());
        assert_eq!(get("after draft")[0].path, after.join("Draft.md"));
        assert_eq!(get("")[0].path, after.join("Draft.md"));
        cancel.store(true, Ordering::Relaxed);
        assert!(get("draft").is_empty());
    }
}

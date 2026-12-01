// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileIndex.swift.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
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

type Children = BTreeMap<String, Child>;

#[derive(Default)]
struct Overlay {
    removed: HashSet<usize>,
    folders: BTreeMap<PathBuf, Children>,
    count: usize,
}

#[derive(Default)]
struct OverlayDiff {
    removed: HashSet<usize>,
    folders: BTreeMap<PathBuf, Option<Children>>,
    recent_changed: bool,
}

impl OverlayDiff {
    fn folder<'a>(&'a self, live: &'a Overlay, path: &Path) -> Option<&'a Children> {
        match self.folders.get(path) {
            Some(children) => children.as_ref(),
            None => live.folders.get(path),
        }
    }

    fn is_removed(&self, live: &Overlay, index: usize) -> bool {
        self.removed.contains(&index) || live.removed.contains(&index)
    }

    fn remove_tree(&mut self, live: &Overlay, snapshot: &Snapshot, index: usize) {
        let mut pending = vec![index];
        while let Some(index) = pending.pop() {
            if live.removed.contains(&index) || !self.removed.insert(index) {
                continue;
            }
            let row = snapshot.row(index);
            if row.directory {
                pending.extend(row.children());
            } else if row.prior == 2 {
                self.recent_changed = true;
            }
        }
    }

    fn remove_live_tree(&mut self, live: &Overlay, path: &Path) {
        let paths: BTreeSet<_> = live
            .folders
            .range(path.to_owned()..)
            .map(|(folder, _)| folder)
            .take_while(|folder| folder.starts_with(path))
            .chain(
                self.folders
                    .range(path.to_owned()..)
                    .map(|(folder, _)| folder)
                    .take_while(|folder| folder.starts_with(path)),
            )
            .cloned()
            .collect();
        for folder in paths {
            if let Some(children) = self.folder(live, &folder) {
                self.recent_changed |= children
                    .values()
                    .any(|child| !child.directory && child.prior == 2);
                self.folders.insert(folder, None);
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
        if folders.iter().any(|(folder, &recursive)| {
            recursive && data.roots.iter().any(|root| root.starts_with(folder))
        }) {
            return Some(Change::Rebuild);
        }
        // Serialize writers so the overlay used to calculate a diff stays current until commit.
        let mut lister = data.lister.lock().expect("file directory lister lock");
        let diff = self.diff(folders, |folder| {
            lister
                .get_or_insert_with(|| Lister::new(&data.policy))
                .list(folder, &data.policy)
        });
        self.merge(diff)
    }

    /// Computes the changes for an event batch, reading only the affected overlay entries.
    fn diff(
        &self,
        folders: BTreeMap<PathBuf, bool>,
        mut list: impl FnMut(&Path) -> io::Result<Vec<Child>>,
    ) -> OverlayDiff {
        let data = &self.0;
        let snapshot = &data.snapshot;
        let mut diff = OverlayDiff::default();
        for (folder, recursive) in folders {
            let (base, in_overlay) = {
                let live = data.live.read().expect("file overlay lock");
                let base = snapshot.find(&folder).filter(|&index| {
                    snapshot.row(index).directory && !diff.is_removed(&live, index)
                });
                let in_overlay = folder
                    .parent()
                    .and_then(|parent| diff.folder(&live, parent))
                    .and_then(|entries| entries.get(folder.file_name()?.to_str()?))
                    .is_some_and(|child| child.directory);
                (base, in_overlay)
            };
            if base.is_none() && !in_overlay {
                continue;
            }
            let mut pending = vec![(folder, base, recursive)];
            while let Some((folder, base, recursive)) = pending.pop() {
                let Ok(listed) = list(&folder) else {
                    continue;
                };
                let mut updated: BTreeMap<_, _> = listed
                    .into_iter()
                    .map(|entry| (entry.name.clone(), entry))
                    .collect();
                let live = data.live.read().expect("file overlay lock");
                if let Some(base) = base {
                    for index in snapshot.row(base).children() {
                        if diff.is_removed(&live, index) {
                            continue;
                        }
                        let row = snapshot.row(index);
                        let name = snapshot.name(row.name);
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
                        diff.remove_tree(&live, snapshot, index);
                        if row.directory {
                            diff.remove_live_tree(&live, &folder.join(name));
                        }
                    }
                }
                let previous = diff.folder(&live, &folder);
                let mut removed_folders = Vec::new();
                let mut recent_changed = false;
                for (name, entry) in previous.into_iter().flatten() {
                    let current = updated.get(name);
                    if entry.directory && (recursive || !current.is_some_and(|item| item.directory))
                    {
                        removed_folders.push(folder.join(name));
                    }
                    if !entry.directory
                        && entry.prior == 2
                        && current.is_none_or(|current| current.directory)
                    {
                        recent_changed = true;
                    }
                }
                recent_changed |= updated.values().any(|child| {
                    !child.directory
                        && child.prior == 2
                        && previous.and_then(|entries| entries.get(&child.name)) != Some(child)
                });
                // Keep even an empty live directory marked so a duplicate event needn't walk it.
                let updated =
                    (in_overlay || !updated.is_empty() || base.is_none()).then_some(updated);
                let folder_changed = previous != updated.as_ref();
                for path in removed_folders {
                    diff.remove_live_tree(&live, &path);
                }
                diff.recent_changed |= recent_changed;
                for child in updated.iter().flat_map(|children| children.values()) {
                    if child.directory {
                        let path = folder.join(&child.name);
                        if diff.folder(&live, &path).is_none() {
                            pending.push((path, None, false));
                        }
                    }
                }
                if folder_changed {
                    diff.folders.insert(folder, updated);
                }
            }
        }
        diff
    }

    fn merge(&self, diff: OverlayDiff) -> Option<Change> {
        let data = &self.0;
        let mut live = data.live.write().expect("file overlay lock");
        let before = (live.count, live.removed.len());
        live.removed.extend(diff.removed);
        for (folder, children) in diff.folders {
            let old = if let Some(children) = children {
                live.count += children.len();
                live.folders.insert(folder, children)
            } else {
                live.folders.remove(&folder)
            };
            if let Some(old) = old {
                live.count -= old.len();
            }
        }
        if live.removed.len() + live.count > REBUILD_THRESHOLD {
            return Some(Change::Rebuild);
        }
        (diff.recent_changed || before != (live.count, live.removed.len())).then(|| {
            Change::Updated {
                items: data.snapshot.entries().len() - live.removed.len() + live.count,
                recent_changed: diff.recent_changed,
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
        let folders = || BTreeMap::from([(scope.clone(), false)]);
        let mut lister = Lister::new(&index.0.policy);
        let mut listed = Vec::new();
        let diff = index.diff(folders(), |folder| {
            assert!(
                index.0.live.try_write().is_ok(),
                "listing must release the overlay lock for {}",
                folder.display()
            );
            assert_eq!(get("before draft")[0].path, before.join("Draft.md"));
            assert!(get("after draft").is_empty());
            listed.push(folder.to_owned());
            lister.list(folder, &index.0.policy)
        });
        assert_eq!(listed, [scope.clone(), after.clone()]);
        assert_eq!(index.items(), 2);
        assert!(matches!(
            index.merge(diff),
            Some(Change::Updated {
                items: 2,
                recent_changed: true
            })
        ));
        assert!(
            index.apply(Events::Folders(folders())).is_none(),
            "replaying the same event is a no-op"
        );
        assert!(get("before draft").is_empty());
        assert_eq!(get("after draft")[0].path, after.join("Draft.md"));
        assert_eq!(get("")[0].path, after.join("Draft.md"));

        let final_path = scope.join("Final");
        fs::rename(&after, &final_path).unwrap();
        assert!(matches!(
            index.apply(Events::Folders(folders())),
            Some(Change::Updated {
                items: 2,
                recent_changed: true
            })
        ));
        assert!(get("after draft").is_empty());
        assert_eq!(get("")[0].path, final_path.join("Draft.md"));
        cancel.store(true, Ordering::Relaxed);
        assert!(get("draft").is_empty());
    }
}

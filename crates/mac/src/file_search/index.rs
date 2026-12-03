// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileIndex.swift.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicBool, Ordering},
};

use islandcast_core::file_search::snapshot::{Child, Snapshot};
use islandcast_core::file_search::{
    Filter, Hit, Policy, Query, Ranking, UnmountedVolumes, typed_location,
};
use memmap2::Mmap;
use objc2::rc::autoreleasepool;

use super::crawler::{DirectoryListing, ListedChild, Lister, NoMaterialization};
use super::watcher::{Events, Watcher};
use super::workspace::TypeFilter;

const REBUILD_THRESHOLD: usize = 100_000;

type Children = Vec<Arc<Child>>;

fn child_named<'a>(children: &'a Children, name: &str) -> Option<&'a Arc<Child>> {
    children
        .binary_search_by(|child| child.name.as_str().cmp(name))
        .ok()
        .map(|at| &children[at])
}

#[derive(Default)]
struct RemovedRows {
    words: HashMap<usize, u64>,
    len: usize,
}

impl RemovedRows {
    fn contains(&self, index: usize) -> bool {
        self.words
            .get(&(index / 64))
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    fn insert(&mut self, index: usize) {
        let word = self.words.entry(index / 64).or_default();
        let bit = 1 << (index % 64);
        self.len += usize::from(*word & bit == 0);
        *word |= bit;
    }

    fn extend(&mut self, other: Self) {
        for (index, word) in other.words {
            let current = self.words.entry(index).or_default();
            self.len += (word & !*current).count_ones() as usize;
            *current |= word;
        }
    }
}

#[derive(Default)]
struct Overlay {
    removed: RemovedRows,
    folders: BTreeMap<PathBuf, Children>,
    count: usize,
}

#[derive(Default)]
struct OverlayDiff {
    removed: RemovedRows,
    folders: BTreeMap<PathBuf, Option<Children>>,
    recent_changed: bool,
    work: usize,
}

impl OverlayDiff {
    fn folder<'a>(&'a self, live: &'a Overlay, path: &Path) -> Option<&'a Children> {
        match self.folders.get(path) {
            Some(children) => children.as_ref(),
            None => live.folders.get(path),
        }
    }

    fn is_removed(&self, live: &Overlay, index: usize) -> bool {
        self.removed.contains(index) || live.removed.contains(index)
    }

    fn spend(&mut self, amount: usize) -> Option<()> {
        self.work = self
            .work
            .checked_add(amount)
            .filter(|&work| work <= REBUILD_THRESHOLD)?;
        Some(())
    }

    fn remove_tree(
        &mut self,
        live: &Overlay,
        snapshot: &Snapshot<Mmap>,
        index: usize,
    ) -> Option<()> {
        let mut pending = Vec::from_iter(std::iter::once(index..index + 1));
        while let Some(block) = pending.last_mut() {
            let Some(index) = block.next() else {
                pending.pop();
                continue;
            };
            if self.is_removed(live, index) {
                continue;
            }
            self.spend(1)?;
            self.removed.insert(index);
            if let Some(row) = snapshot.row(index) {
                if row.directory() {
                    pending.push(snapshot.children(index, row));
                } else if row.prior == 2 {
                    self.recent_changed = true;
                }
            }
        }
        Some(())
    }

    fn remove_live_tree(&mut self, live: &Overlay, path: &Path) -> Option<()> {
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
                    .iter()
                    .any(|child| !child.directory && child.prior == 2);
                self.spend(1)?;
                self.folders.insert(folder, None);
            }
        }
        Some(())
    }
}

struct IndexData {
    snapshot: Snapshot<Mmap>,
    policy: Policy,
    roots: Vec<PathBuf>,
    live: RwLock<Overlay>,
    unmounted: RwLock<UnmountedVolumes>,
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
        let file = File::open(path).ok()?;
        // SAFETY: app-owned index files are replaced by rename without editing a mapped inode.
        let data = unsafe { Mmap::map(&file) }.ok()?;
        let snapshot = Snapshot::parse(data, &policy)?;
        let roots = snapshot.roots()?;
        Some(Self(Arc::new(IndexData {
            snapshot,
            policy,
            roots,
            live: RwLock::default(),
            unmounted: RwLock::default(),
            lister: Mutex::default(),
        })))
    }

    pub fn items(&self) -> usize {
        let live = self.0.live.read().expect("file overlay lock");
        self.0.snapshot.entries().len() - live.removed.len + live.count
    }

    pub fn built_at(&self) -> u64 {
        self.0.snapshot.built_at()
    }

    pub fn watch(&self, changed: impl Fn(Change) + Send + Sync + 'static) -> Option<Watcher> {
        let index = self.clone();
        Watcher::start(
            &self.0.roots,
            &self.0.policy.exclusion_paths(),
            self.0.snapshot.event(),
            Box::new(move |events| {
                if let Some(change) = index.apply(events) {
                    changed(change);
                }
            }),
        )
    }

    fn apply(&self, events: Events) -> Option<Change> {
        let folders = match events {
            Events::Folders(folders) => folders,
            Events::Rebuild => return Some(Change::Rebuild),
            Events::Unmount(root) => {
                self.unmount(root);
                return Some(Change::Rebuild);
            }
            Events::Mount(root) => {
                self.mount(&root);
                return Some(Change::Rebuild);
            }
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
                .get_or_insert_with(|| Lister::watch(&data.policy))
                .list(folder, &data.policy)
        });
        match diff {
            Some(diff) => self.merge(diff),
            None => Some(Change::Rebuild),
        }
    }

    /// Computes the changes for an event batch, reading only the affected overlay entries.
    fn diff(
        &self,
        folders: BTreeMap<PathBuf, bool>,
        mut list: impl FnMut(&Path) -> io::Result<DirectoryListing>,
    ) -> Option<OverlayDiff> {
        let data = &self.0;
        let snapshot = &data.snapshot;
        let mut diff = OverlayDiff::default();
        for (folder, recursive) in folders {
            let (base, in_overlay) = {
                let live = data.live.read().expect("file overlay lock");
                let base = snapshot.find(&folder).filter(|&index| {
                    snapshot.row(index).is_some_and(|row| row.directory())
                        && !diff.is_removed(&live, index)
                });
                let in_overlay = folder
                    .parent()
                    .and_then(|parent| diff.folder(&live, parent))
                    .and_then(|entries| child_named(entries, folder.file_name()?.to_str()?))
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
                let live = data.live.read().expect("file overlay lock");
                let previous = diff.folder(&live, &folder);
                let remaining = REBUILD_THRESHOLD - diff.work;
                let mut listed = listed.iter().peekable();
                let mut updated = Children::new();
                let mut previous_rows = previous.into_iter().flatten().peekable();
                let mut add = |entry: ListedChild<'_>| {
                    if updated.len() == remaining {
                        return None;
                    }
                    while previous_rows
                        .peek()
                        .is_some_and(|row| row.name.as_str() < entry.name)
                    {
                        previous_rows.next();
                    }
                    let child = previous_rows
                        .peek()
                        .filter(|row| ListedChild::from(row.as_ref()) == entry)
                        .map_or_else(|| Arc::new(entry.into_owned()), |row| Arc::clone(row));
                    updated.push(child);
                    Some(())
                };
                let mut removed = Vec::new();
                if let Some((base, row)) = base.and_then(|base| Some((base, snapshot.row(base)?))) {
                    for index in snapshot.children(base, row) {
                        if diff.is_removed(&live, index) {
                            continue;
                        }
                        let row = snapshot.row(index)?;
                        let name = snapshot.name(row.name)?;
                        while listed.peek().is_some_and(|entry| entry.name < name) {
                            add(listed.next().expect("peeked directory entry"))?;
                        }
                        if !recursive
                            && listed.peek().is_some_and(|entry| {
                                entry.name == name
                                    && entry.directory == row.directory()
                                    && (row.directory()
                                        || row.prior != 2
                                        || row.modified == entry.modified)
                            })
                        {
                            listed.next();
                        } else {
                            if removed.len() == remaining {
                                return None;
                            }
                            removed.push((index, row.directory().then_some(name)));
                        }
                    }
                }
                for child in listed {
                    add(child)?;
                }

                let mut removed_folders = Vec::new();
                let mut recent_changed = false;
                let mut current = updated.iter().peekable();
                for entry in previous.into_iter().flatten() {
                    while current.peek().is_some_and(|row| row.name < entry.name) {
                        current.next();
                    }
                    let replacement = current.peek().filter(|row| row.name == entry.name);
                    if entry.directory
                        && (recursive || !replacement.is_some_and(|row| row.directory))
                    {
                        removed_folders.push(folder.join(&entry.name));
                    }
                    if !entry.directory
                        && entry.prior == 2
                        && replacement.is_none_or(|row| row.directory)
                    {
                        recent_changed = true;
                    }
                }
                recent_changed |= updated.iter().any(|child| {
                    !child.directory
                        && child.prior == 2
                        && previous
                            .and_then(|rows| child_named(rows, &child.name))
                            .is_none_or(|row| !Arc::ptr_eq(row, child))
                });
                // An empty overlay directory still marks a subtree that has already been listed.
                let updated =
                    (in_overlay || !updated.is_empty() || base.is_none()).then_some(updated);
                let folder_changed = previous != updated.as_ref();
                for (index, directory) in removed {
                    diff.remove_tree(&live, snapshot, index)?;
                    if let Some(name) = directory {
                        diff.remove_live_tree(&live, &folder.join(name))?;
                    }
                }
                for path in removed_folders {
                    diff.remove_live_tree(&live, &path)?;
                }
                diff.recent_changed |= recent_changed;
                if folder_changed {
                    diff.spend(1 + updated.as_ref().map_or(0, Vec::len))?;
                }
                for child in updated.iter().flatten().filter(|child| child.directory) {
                    let path = folder.join(&child.name);
                    if diff.folder(&live, &path).is_none() {
                        pending.push((path, None, false));
                    }
                }
                if folder_changed {
                    diff.folders.insert(folder, updated);
                }
            }
        }
        Some(diff)
    }

    fn merge(&self, diff: OverlayDiff) -> Option<Change> {
        let data = &self.0;
        let mut live = data.live.write().expect("file overlay lock");
        let before = (live.count, live.removed.len);
        let mut count = live.count;
        let mut folders = live.folders.len();
        for (folder, children) in &diff.folders {
            if let Some(old) = live.folders.get(folder) {
                count -= old.len();
                folders -= 1;
            }
            if let Some(children) = children {
                count += children.len();
                folders += 1;
            }
        }
        if live.removed.len + diff.removed.len + count + folders > REBUILD_THRESHOLD {
            return Some(Change::Rebuild);
        }
        live.removed.extend(diff.removed);
        for (folder, children) in diff.folders {
            if let Some(children) = children {
                live.folders.insert(folder, children);
            } else {
                live.folders.remove(&folder);
            }
        }
        live.count = count;
        (diff.recent_changed || before != (live.count, live.removed.len)).then(|| Change::Updated {
            items: data.snapshot.entries().len() - live.removed.len + live.count,
            recent_changed: diff.recent_changed,
        })
    }

    /// Hides results under a volume immediately, including from the existing snapshot.
    pub fn unmount(&self, root: PathBuf) {
        self.0
            .unmounted
            .write()
            .expect("file volume lock")
            .unmount(root);
    }

    /// Allows results from the volume again when the native watcher reports its mount.
    pub fn mount(&self, root: &Path) {
        self.0
            .unmounted
            .write()
            .expect("file volume lock")
            .mount(root);
    }

    pub fn search(&self, text: &str, filter: Filter, cancelled: &AtomicBool) -> Vec<Hit> {
        let volumes = self.0.unmounted.read().expect("file volume lock").clone();
        let mut hits = autoreleasepool(|_| self.find(text, filter, cancelled, &volumes));
        self.0
            .unmounted
            .read()
            .expect("file volume lock")
            .retain_hits(&mut hits);
        hits
    }

    fn find(
        &self,
        text: &str,
        filter: Filter,
        cancelled: &AtomicBool,
        volumes: &UnmountedVolumes,
    ) -> Vec<Hit> {
        let data = &self.0;
        let mut types = TypeFilter::new(filter);
        let query = Query::prepare(text);
        if cancelled.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let location = query
            .as_ref()
            .and_then(|query| direct(query, &data.policy.home, &mut types))
            .filter(|hit| !volumes.excludes(&hit.path));
        if cancelled.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if query.as_ref().is_some_and(|query| !query.has_terms()) {
            return location.into_iter().collect();
        }
        let live = data.live.read().expect("file overlay lock");
        let mut ranking = Ranking::default();
        let snapshot = &data.snapshot;
        let visible_row = |index| {
            volumes.is_empty()
                || snapshot
                    .path(index)
                    .is_some_and(|path| !volumes.excludes(&path))
        };
        let visible_child =
            |folder: &Path, name: &str| volumes.is_empty() || !volumes.excludes(&folder.join(name));
        let mut live_names = HashMap::new();
        let Some(query) = query else {
            for index in snapshot.entries() {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                if !live.removed.contains(index)
                    && let Some(row) = snapshot.row(index)
                    && row.prior == 2
                    && !row.directory()
                    && snapshot
                        .name(row.name)
                        .is_some_and(|name| types.accepts(name, false))
                    && visible_row(index)
                {
                    ranking.recent(row.modified, || snapshot.path(index).unwrap_or_default());
                }
            }
            for (folder, children) in &live.folders {
                for child in children {
                    if cancelled.load(Ordering::Relaxed) {
                        return Vec::new();
                    }
                    if child.prior == 2
                        && !child.directory
                        && types.accepts(&child.name, false)
                        && visible_child(folder, &child.name)
                    {
                        ranking.recent(child.modified, || folder.join(&child.name));
                    }
                }
            }
            return finish(ranking, &data.policy.home, None, cancelled);
        };
        let mut names = Vec::with_capacity(snapshot.name_ids().len());
        for id in snapshot.name_ids() {
            if cancelled.load(Ordering::Relaxed) {
                return Vec::new();
            }
            names.push(
                snapshot
                    .name(id as u32)
                    .map_or_else(Default::default, |name| {
                        query.name_match_with_mask(name, snapshot.name_mask(id))
                    }),
            );
        }
        for index in snapshot.entries() {
            if cancelled.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if !live.removed.contains(index)
                && let Some(row) = snapshot.row(index)
                && let Some(score) = names[row.name as usize].score
                && snapshot
                    .name(row.name)
                    .is_some_and(|name| types.accepts(name, row.directory()))
                && visible_row(index)
            {
                ranking.name(score, row.prior, row.directory(), || {
                    snapshot.path(index).unwrap_or_default()
                });
            }
        }
        for (folder, children) in &live.folders {
            for child in children {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let matched = live_names
                    .entry(child.name.as_str())
                    .or_insert_with(|| query.name_match(&child.name));
                if let Some(score) = matched.score
                    && types.accepts(&child.name, child.directory)
                    && visible_child(folder, &child.name)
                {
                    ranking.name(score, child.prior, child.directory, || {
                        folder.join(&child.name)
                    });
                }
            }
        }
        let every = query.folder_mask();
        if every != 0 && ranking.has_room_for_folders() {
            let mut inherited = vec![0; snapshot.folder_count()];
            for index in snapshot.entries() {
                if cancelled.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                if live.removed.contains(index) {
                    continue;
                }
                let Some(row) = snapshot.row(index) else {
                    continue;
                };
                let matched = names[row.name as usize];
                let terms = inherited[row.parent as usize];
                if let Some(folder) = row.folder {
                    inherited[folder] = terms | matched.word_starts;
                }
                if let Some(score) = matched.folder_score
                    && matched.score.is_none()
                    && matched.held | terms == every
                    && snapshot
                        .name(row.name)
                        .is_some_and(|name| types.accepts(name, row.directory()))
                    && visible_row(index)
                {
                    ranking.folder(score, row.prior, row.directory(), || {
                        snapshot.path(index).unwrap_or_default()
                    });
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
                for child in children {
                    if cancelled.load(Ordering::Relaxed) {
                        return Vec::new();
                    }
                    let m = live_names[child.name.as_str()];
                    if let Some(score) = m.folder_score
                        && m.score.is_none()
                        && m.held | terms == every
                        && types.accepts(&child.name, child.directory)
                        && visible_child(folder, &child.name)
                    {
                        ranking.folder(score, child.prior, child.directory, || {
                            folder.join(&child.name)
                        });
                    }
                }
            }
        }
        finish(ranking, &data.policy.home, location, cancelled)
    }
}

fn finish(
    ranking: Ranking,
    home: &Path,
    location: Option<Hit>,
    cancelled: &AtomicBool,
) -> Vec<Hit> {
    if cancelled.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut hits = ranking.finish(home, location);
    hits.retain(|hit| !hit.path.as_os_str().is_empty());
    hits
}

pub(super) fn direct(query: &Query, home: &Path, types: &mut TypeFilter) -> Option<Hit> {
    let location = query.location.as_deref()?;
    let _no_downloads = NoMaterialization::enter();
    let (path, directory) = typed_location(location, home)?;
    let hit = Hit::new(path, directory, home);
    types.accepts(&hit.name, directory).then_some(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_search::crawler;
    use islandcast_core::file_search::{Preferences, snapshot};
    use std::fs;

    fn empty_index(scope: &Path) -> Index {
        let policy = Policy::new(&Preferences::default(), scope.to_owned());
        let path = scope.join("index.bin");
        snapshot::write(&path, &policy, &[scope.to_owned()], HashMap::new(), 0).unwrap();
        Index::load(&path, policy).unwrap()
    }

    #[test]
    fn a_cancelled_search_skips_an_exact_path() {
        let fixture = tempfile::tempdir().unwrap();
        let index = empty_index(fixture.path());
        assert!(
            !index
                .search("~", Filter::All, &AtomicBool::new(false))
                .is_empty()
        );
        assert!(
            index
                .search("~", Filter::All, &AtomicBool::new(true))
                .is_empty()
        );
    }

    #[test]
    fn unmounted_rows_and_overlay_cannot_use_ranking_slots() {
        let fixture = tempfile::tempdir().unwrap();
        let scope = fixture.path();
        let volume = scope.join("volume");
        let mounted = scope.join("mounted");
        let volume_project = volume.join("project");
        let mounted_project = mounted.join("project");
        let policy = Policy::new(&Preferences::default(), scope.to_owned());
        let path = scope.join("index.bin");
        let files = (0..220)
            .map(|index| Child {
                name: format!("known-file {index:03}.txt"),
                directory: false,
                modified: 2,
                prior: 2,
            })
            .collect::<Vec<_>>();
        let remaining = Child {
            name: "a considerably longer known-file name on the mounted volume.txt".into(),
            directory: false,
            modified: 1,
            prior: 2,
        };
        let project_folder = Child {
            name: "project".into(),
            directory: true,
            modified: 0,
            prior: 0,
        };
        for overlay in [false, true] {
            let mut rows = HashMap::from([
                (mounted.clone(), vec![project_folder.clone()]),
                (volume.clone(), vec![project_folder.clone()]),
                (mounted_project.clone(), vec![remaining.clone()]),
            ]);
            if !overlay {
                rows.insert(volume_project.clone(), files.clone());
            }
            snapshot::write(&path, &policy, &[mounted.clone(), volume.clone()], rows, 0).unwrap();
            let index = Index::load(&path, policy.clone()).unwrap();
            if overlay {
                index.0.live.write().unwrap().folders.insert(
                    volume_project.clone(),
                    files.iter().cloned().map(Arc::new).collect(),
                );
            }
            for query in ["", "known-file", "project known-file"] {
                let search = || index.search(query, Filter::All, &AtomicBool::new(false));
                let present = mounted_project.join(&remaining.name);
                let before = search();
                assert!(!before.is_empty());
                assert!(
                    !before.iter().any(|hit| hit.path == present),
                    "{overlay} {query}"
                );
                index.unmount(volume.clone());
                let after = search();
                assert_eq!(after.len(), 1, "{overlay} {query}");
                assert_eq!(after[0].path, present);
                index.mount(&volume);
                assert_eq!(search().len(), before.len());
            }
        }
    }

    #[test]
    fn an_oversized_diff_stays_private() {
        let fixture = tempfile::tempdir().unwrap();
        let index = empty_index(fixture.path());
        let mut diff = OverlayDiff::default();
        for index in 0..=REBUILD_THRESHOLD {
            diff.removed.insert(index);
        }
        assert!(matches!(index.merge(diff), Some(Change::Rebuild)));
        assert_eq!(index.0.live.read().unwrap().removed.len, 0);
    }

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
        let listings = crawler::crawl(&policy, roots.clone(), || false, |_| {});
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
        let diff = index
            .diff(folders(), |folder| {
                assert!(
                    index.0.live.try_write().is_ok(),
                    "listing must release the overlay lock for {}",
                    folder.display()
                );
                assert_eq!(get("before draft")[0].path, before.join("Draft.md"));
                assert!(get("after draft").is_empty());
                listed.push(folder.to_owned());
                lister.list(folder, &index.0.policy)
            })
            .unwrap();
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
        let name_before = {
            let live = index.0.live.read().unwrap();
            live.folders[&final_path][0].clone()
        };
        fs::write(final_path.join("Addendum.md"), b"additional notes").unwrap();
        assert!(matches!(
            index.apply(Events::Folders(BTreeMap::from([(
                final_path.clone(),
                false
            )]))),
            Some(Change::Updated {
                items: 3,
                recent_changed: true
            })
        ));
        let live = index.0.live.read().unwrap();
        assert!(Arc::ptr_eq(&name_before, &live.folders[&final_path][1]));
        drop(live);
        cancel.store(true, Ordering::Relaxed);
        assert!(get("draft").is_empty());
    }
}

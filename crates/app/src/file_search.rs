// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Service/FileIndexer,Service/FileSearchSession,UI/FileSearchCoordinator}.swift.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime};

use gpui_kit::{App, AppContext, AsyncApp, ClipboardItem, Entity, SharedString, Task, WeakEntity};
use islandcast::images;
use islandcast_core::Rect;
use islandcast_core::chord::Chord;
use islandcast_core::file_search::{self, Action, Filter, Hit, Policy, Preferences, Status};
use islandcast_core::launcher::{command::Command, palette::Effect};
use islandcast_core::settings::general::EscapeKeyBehavior;
use islandcast_core::settings::tab::Tab;
use islandcast_mac::emoji::PasteTarget;
use islandcast_mac::file_search::{
    self as platform, Build, Change, Index, Preview, PreviewKind, Watcher,
};
use islandcast_mac::{KeyCapture, on_command_shortcut, set_command_shortcut};
use islandcast_ui::file_search::{
    FileIcons, FolderPurpose, Inspection, Request, Screen, SettingsRequest, SettingsValues,
};
use islandcast_ui::launcher::{Answer, Dialog};

use crate::{Island, data_folder};

const COMMAND: Command = Command::SearchFiles;
const REBUILD_DELAY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Query {
    Screen(String, Filter),
    Root(String),
}

impl Query {
    fn request(&self) -> (&str, Filter) {
        match self {
            Self::Screen(text, filter) => (text, *filter),
            Self::Root(text) => (text, Filter::All),
        }
    }
}

#[derive(Default)]
struct Search {
    request: Option<Query>,
    pending: Option<(u64, Query)>,
    revision: u64,
    cancellation: Option<Arc<AtomicBool>>,
    task: Option<Task<()>>,
    last: Option<(Query, Vec<Hit>)>,
    recent: Vec<Hit>,
}

impl Search {
    fn cancel(&mut self) {
        if let Some(cancelled) = self.cancellation.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.request = None;
        self.pending = None;
        self.revision = self.revision.wrapping_add(1);
    }
}

struct IndexState {
    status: Status,
    index: Option<Index>,
    watcher: Option<Watcher>,
    build: Option<Arc<Build>>,
    task: Option<Task<()>>,
    events: Option<Task<()>>,
    generation: u64,
    policy: Option<Policy>,
    startup_cleanup: Option<async_channel::Receiver<()>>,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            status: Status::Off,
            index: None,
            watcher: None,
            build: None,
            task: None,
            events: None,
            generation: 0,
            policy: None,
            startup_cleanup: None,
        }
    }
}

impl IndexState {
    fn cancel_build(&mut self) {
        if let Some(build) = self.build.take() {
            build.cancel();
        }
        self.task = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn clear(&mut self) {
        self.cancel_build();
        self.watcher = None;
        self.events = None;
        self.index = None;
    }
}

pub(super) struct Feature {
    home: PathBuf,
    granted: Cell<bool>,
    status: RefCell<IndexState>,
    search: RefCell<Search>,
    screen: RefCell<Option<Entity<Screen>>>,
    target: RefCell<Option<PasteTarget>>,
    preview: RefCell<Preview>,
    inspection: RefCell<Option<(Hit, PreviewKind)>>,
    inspect_task: RefCell<Option<Task<()>>>,
    frame: Cell<Option<Rect>>,
    share: RefCell<Option<platform::SharePicker>>,
    volume_name: RefCell<Option<String>>,
    drag: RefCell<Option<platform::Drag>>,
    recorder: RefCell<Option<KeyCapture>>,
    shortcut_note: RefCell<Option<SharedString>>,
    missing: RefCell<HashSet<String>>,
}

impl Feature {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            granted: Cell::new(false),
            status: RefCell::default(),
            search: RefCell::default(),
            screen: RefCell::default(),
            target: RefCell::default(),
            preview: RefCell::default(),
            inspection: RefCell::default(),
            inspect_task: RefCell::default(),
            frame: Cell::new(None),
            share: RefCell::default(),
            volume_name: RefCell::default(),
            drag: RefCell::default(),
            recorder: RefCell::default(),
            shortcut_note: RefCell::default(),
            missing: RefCell::default(),
        }
    }

    pub fn capture_target(&self) {
        self.target.replace(islandcast_mac::emoji::capture_target());
    }

    pub fn paste_target(&self) -> Option<String> {
        self.target
            .borrow()
            .as_ref()
            .and_then(PasteTarget::name)
            .map(str::to_owned)
    }

    pub fn is_sharing(&self) -> bool {
        self.share.borrow().is_some()
    }

    pub fn close(&self) {
        self.search.borrow_mut().cancel();
        self.search.borrow_mut().last = None;
        self.screen.replace(None);
        self.inspect_task.replace(None);
        self.inspection.replace(None);
        self.preview.borrow_mut().clear();
        self.frame.set(None);
        self.share.replace(None);
    }
}

pub(super) fn start(island: &Rc<Island>, cx: &mut App) {
    let icons = cx.new(|_| FileIcons::new(platform::icon));
    island
        .view
        .update(cx, |view, cx| view.set_file_icons(icons, cx));
    cx.observe(&island.view, {
        let weak = Rc::downgrade(island);
        move |launcher, cx| {
            let Some(island) = weak.upgrade() else { return };
            if let Some(screen) = island.file_search.screen.borrow().as_ref() {
                let keys = launcher.read(cx).palette().favorites.keys().to_vec();
                screen.update(cx, |screen, cx| screen.set_favorites(keys, cx));
            } else if island.launcher.is_visible() && !launcher.read(cx).has_page() {
                root_query(&island, cx);
            }
        }
    })
    .detach();
    cx.subscribe(&island.settings.file_search, {
        let weak = Rc::downgrade(island);
        move |_, request: &SettingsRequest, cx| {
            let Some(island) = weak.upgrade() else { return };
            let request = request.clone();
            cx.spawn(async move |cx| settings_request(&island, request, cx))
                .detach();
        }
    })
    .detach();
    cx.observe(&island.settings.view, {
        let weak = Rc::downgrade(island);
        let was = Cell::new(false);
        move |settings, cx| {
            let Some(island) = weak.upgrade() else { return };
            let current = settings.read(cx).tab() == Tab::FileSearch;
            if was.replace(current) != current {
                if current {
                    update_missing(&island, cx);
                    cx.spawn(async move |cx| refresh_access(&island, cx))
                        .detach();
                } else {
                    island
                        .settings
                        .file_search
                        .update(cx, |page, cx| page.stop_recording(cx));
                }
            }
        }
    })
    .detach();

    let registered = on_command_shortcut(COMMAND, {
        let weak = Rc::downgrade(island);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        move || {
            let weak = weak.clone();
            let mut app = app.clone();
            executor
                .spawn(async move {
                    if let Some(island) = weak.upgrade() {
                        show(&island, String::new(), &mut app);
                    }
                })
                .detach();
        }
    });
    if let Err(error) = registered {
        island
            .file_search
            .shortcut_note
            .replace(Some(error.to_string().into()));
    }
    apply_shortcut(island, cx);
    if preferences(island, cx).enabled {
        update_missing(island, cx);
        let island = island.clone();
        cx.spawn(async move |cx| refresh_access(&island, cx))
            .detach();
    } else if let Some(folder) = data_folder() {
        let (cleanup, done) = async_channel::bounded(1);
        island.file_search.status.borrow_mut().startup_cleanup = Some(done);
        cx.background_spawn(async move {
            // An interrupted disable can leave the cache behind. Closing the channel releases every waiting build.
            let _cleanup = cleanup;
            let _ = std::fs::remove_dir_all(folder.join("FileIndex"));
        })
        .detach();
    }
}

fn preferences(island: &Island, cx: &App) -> Preferences {
    island.view.read(cx).palette().file_preferences.clone()
}

fn publish(island: &Island, cx: &mut AsyncApp) {
    let (status, indexed) = {
        let state = island.file_search.status.borrow();
        (state.status.clone(), state.index.is_some())
    };
    let built_label = match status {
        Status::Ready { built_at, .. } => Some(platform::built_label(built_at)),
        _ => None,
    };
    let (preferences, shortcut) = cx.update(|cx| {
        let palette = island.view.read(cx).palette();
        (palette.file_preferences.clone(), palette.file_shortcut)
    });
    island.settings.file_search.update(cx, |page, cx| {
        page.set_values(
            SettingsValues {
                preferences,
                granted: island.file_search.granted.get(),
                status: status.clone(),
                built_label,
                shortcut,
                shortcut_note: island.file_search.shortcut_note.borrow().clone(),
                missing: island.file_search.missing.borrow().clone(),
                volume_name: island.file_search.volume_name.borrow().clone(),
            },
            cx,
        )
    });
    if let Some(screen) = island.file_search.screen.borrow().as_ref() {
        screen.update(cx, |screen, cx| screen.set_status(status, indexed, cx));
    }
}

fn update_missing(island: &Rc<Island>, cx: &mut App) {
    let scopes = preferences(island, cx).scopes;
    let home = island.file_search.home.clone();
    let weak = Rc::downgrade(island);
    let work_scopes = scopes.clone();
    let work = cx.background_spawn(async move {
        let volume = work_scopes
            .iter()
            .any(|scope| scope == "/")
            .then(platform::startup_volume_name)
            .flatten();
        let missing = work_scopes
            .into_iter()
            .filter(|scope| !file_search::expand(scope, &home).is_dir())
            .collect();
        (missing, volume)
    });
    cx.spawn(async move |cx| {
        let (missing, volume) = work.await;
        let Some(island) = weak.upgrade() else { return };
        if cx.update(|cx| preferences(&island, cx).scopes) == scopes {
            island.file_search.missing.replace(missing);
            island.file_search.volume_name.replace(volume);
            publish(&island, cx);
        }
    })
    .detach();
}

fn refresh_access(island: &Rc<Island>, cx: &mut AsyncApp) {
    let granted = platform::has_full_disk_access(&island.file_search.home);
    island.file_search.granted.set(granted);
    let preferences = cx.update(|cx| preferences(island, cx));
    let status = island.file_search.status.borrow().status.clone();
    if preferences.enabled && granted && matches!(status, Status::Off | Status::NeedsAccess) {
        build(island, &preferences, false, Duration::ZERO, cx);
    } else if preferences.enabled && !granted && status != Status::NeedsAccess {
        let mut state = island.file_search.status.borrow_mut();
        state.clear();
        state.status = Status::NeedsAccess;
        drop(state);
        island.file_search.search.borrow_mut().recent.clear();
        refresh_search(island, cx);
    }
    publish(island, cx);
}

fn build(
    island: &Rc<Island>,
    prefs: &Preferences,
    force: bool,
    delay: Duration,
    cx: &mut AsyncApp,
) {
    let feature = &island.file_search;
    let policy = Policy::new(prefs, feature.home.clone());
    let mut state = feature.status.borrow_mut();
    if !feature.granted.get() || !prefs.enabled {
        state.clear();
        state.status = if prefs.enabled {
            Status::NeedsAccess
        } else {
            Status::Off
        };
        drop(state);
        publish(island, cx);
        return;
    }
    if policy.roots.is_empty() {
        state.clear();
        state.policy = Some(policy);
        state.status = Status::Ready {
            items: 0,
            built_at: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        };
        drop(state);
        feature.search.borrow_mut().recent.clear();
        refresh_search(island, cx);
        publish(island, cx);
        return;
    }
    if !force
        && state.policy.as_ref() == Some(&policy)
        && (state.index.is_some() || state.build.is_some())
    {
        return;
    }
    state.cancel_build();
    state.policy = Some(policy.clone());
    let generation = state.generation;
    let build = Arc::new(Build::default());
    state.build = Some(build.clone());
    let startup_cleanup = state.startup_cleanup.clone();
    let weak = Rc::downgrade(island);
    state.task = Some(cx.spawn(async move |cx| {
        if let Some(done) = startup_cleanup {
            let _ = done.recv().await;
        }
        if !delay.is_zero() {
            cx.background_executor().timer(delay).await;
        }
        let Some(island) = weak.upgrade() else { return };
        {
            let mut state = island.file_search.status.borrow_mut();
            state.startup_cleanup = None;
            state.status = Status::Building(0);
        }
        publish(&island, cx);
        let (progress_tx, progress_rx) = async_channel::bounded(1);
        let progress_task = cx.spawn({
            let weak = Rc::downgrade(&island);
            async move |cx| {
                while let Ok(count) = progress_rx.recv().await {
                    let Some(island) = weak.upgrade() else { return };
                    let mut state = island.file_search.status.borrow_mut();
                    if state.generation != generation
                        || !matches!(state.status, Status::Building(_))
                    {
                        return;
                    }
                    state.status = Status::Building(count);
                    drop(state);
                    publish(&island, cx);
                }
            }
        });
        let result = cx
            .background_spawn(async move {
                let folder = data_folder()
                    .ok_or_else(|| std::io::Error::other("application data is unavailable"))?;
                build.load_or_build(&folder.join("FileIndex"), policy, force, |count| {
                    let _ = progress_tx.try_send(count);
                })
            })
            .await;
        drop(progress_task);
        finish_build(&island, generation, result.ok(), cx);
    }));
}

#[derive(Default)]
struct WatchUpdate {
    items: Option<usize>,
    recent_changed: bool,
    rebuild: bool,
}

impl WatchUpdate {
    fn record(&mut self, change: Change) {
        match change {
            Change::Updated {
                items,
                recent_changed,
            } => {
                self.items = Some(items);
                self.recent_changed |= recent_changed;
            }
            Change::Rebuild => self.rebuild = true,
        }
    }
}

fn finish_build(island: &Rc<Island>, generation: u64, index: Option<Index>, cx: &mut AsyncApp) {
    let mut state = island.file_search.status.borrow_mut();
    if state.generation != generation {
        return;
    }
    state.build = None;
    if let Some(task) = state.task.take() {
        task.detach();
    }
    if let Some(index) = index {
        let (tx, events) = async_channel::bounded(1);
        let updates = Arc::new(Mutex::new(WatchUpdate::default()));
        let items = index.items();
        let built_at = index.built_at();
        state.watcher = index.watch({
            let updates = updates.clone();
            move |change| {
                let mut pending = updates.lock().expect("file watcher update lock");
                pending.record(change);
                let _ = tx.try_send(());
            }
        });
        state.index = Some(index);
        state.status = Status::Ready { items, built_at };
        let weak = Rc::downgrade(island);
        state.events = Some(cx.spawn(async move |cx| {
            while events.recv().await.is_ok() {
                let Some(island) = weak.upgrade() else { return };
                let change =
                    std::mem::take(&mut *updates.lock().expect("file watcher update lock"));
                if change.rebuild && island.file_search.status.borrow().build.is_none() {
                    let prefs = cx.update(|cx| preferences(&island, cx));
                    build(&island, &prefs, true, Duration::ZERO, cx);
                    continue;
                }
                if let Some(items) = change.items {
                    let mut state = island.file_search.status.borrow_mut();
                    if let Status::Ready { items: count, .. } = &mut state.status
                        && (*count != items || change.recent_changed)
                    {
                        *count = items;
                        drop(state);
                        // The next open replaces the cached Recent rows with a fresh search.
                        publish(&island, cx);
                    }
                }
            }
        }));
    } else {
        state.status = Status::Failed;
    }
    drop(state);
    island.file_search.search.borrow_mut().recent.clear();
    refresh_search(island, cx);
    publish(island, cx);
}

pub(super) fn root_query(island: &Rc<Island>, cx: &mut App) {
    let palette = island.view.read(cx).palette();
    let query = (palette.file_preferences.enabled
        && palette.file_preferences.show_in_launcher
        && file_search::answers_launcher(palette.query()))
    .then(|| Query::Root(palette.query().to_owned()));
    if query.is_none() {
        if island.file_search.search.borrow().request.is_some() {
            island.file_search.search.borrow_mut().cancel();
        }
        return;
    }
    let mut app = cx.to_async();
    enqueue(
        island,
        query.expect("root query was checked"),
        false,
        &mut app,
    );
}

fn refresh_search(island: &Rc<Island>, cx: &mut AsyncApp) {
    let query = island.file_search.search.borrow().request.clone();
    if let Some(query) = query {
        enqueue(island, query, true, cx);
    }
}

fn enqueue(island: &Rc<Island>, query: Query, refresh: bool, cx: &mut AsyncApp) {
    let mut search = island.file_search.search.borrow_mut();
    if !refresh && search.request.as_ref() == Some(&query) {
        return;
    }
    if let Some(cancelled) = search.cancellation.take() {
        cancelled.store(true, Ordering::Relaxed);
    }
    search.request = Some(query.clone());
    search.revision = search.revision.wrapping_add(1);
    search.pending = Some((search.revision, query));
    if search.task.is_none() {
        let weak = Rc::downgrade(island);
        search.task = Some(cx.spawn(async move |cx| {
            while let Some(island) = weak.upgrade() {
                let (revision, query, cancelled) = {
                    let mut search = island.file_search.search.borrow_mut();
                    let Some((revision, query)) = search.pending.take() else {
                        if let Some(task) = search.task.take() {
                            task.detach();
                        }
                        return;
                    };
                    let cancelled = Arc::new(AtomicBool::new(false));
                    search.cancellation = Some(cancelled.clone());
                    (revision, query, cancelled)
                };
                let index = island.file_search.status.borrow().index.clone();
                let home = island.file_search.home.clone();
                let granted = island.file_search.granted.get();
                let (text, filter) = query.request();
                let text = text.to_owned();
                let results = cx
                    .background_spawn(async move {
                        if !granted {
                            Vec::new()
                        } else if let Some(index) = index {
                            index.search(&text, filter, &cancelled)
                        } else {
                            platform::direct(&text, filter, &home)
                        }
                    })
                    .await;
                let mut search = island.file_search.search.borrow_mut();
                if search.revision != revision {
                    continue;
                }
                if matches!(&query, Query::Screen(text, Filter::All) if text.trim().is_empty()) {
                    search.recent = results.clone();
                }
                search.last = Some((query.clone(), results.clone()));
                drop(search);
                match query {
                    Query::Screen(_, _) => {
                        if let Some(screen) = island.file_search.screen.borrow().as_ref() {
                            screen.update(cx, |screen, cx| screen.set_results(results, cx));
                        }
                    }
                    Query::Root(query) => {
                        island.view.update(cx, |view, cx| {
                            let palette = view.palette_mut();
                            if palette.query() == query
                                && palette.file_preferences.show_in_launcher
                                && palette.file_preferences.enabled
                            {
                                palette.set_file_results(results);
                                cx.notify();
                            }
                        });
                    }
                }
            }
        }));
    }
}

pub(super) fn show(island: &Rc<Island>, query: String, cx: &mut AsyncApp) {
    if !cx.update(|cx| island.view.read(cx).palette().file_preferences.enabled) {
        return;
    }
    if island.file_search.screen.borrow().is_some() {
        island.hide(cx);
        return;
    }
    if !island.launcher.is_visible() {
        island.show(cx);
    }
    if !island.launcher.is_visible() {
        return;
    }
    refresh_access(island, cx);
    let seed = {
        let search = island.file_search.search.borrow();
        if query.trim().is_empty() {
            search.recent.clone()
        } else {
            search
                .last
                .as_ref()
                .filter(|(request, _)| *request == Query::Root(query.clone()))
                .map(|(_, results)| results.clone())
                .unwrap_or_default()
        }
    };
    let target = island
        .file_search
        .target
        .borrow()
        .as_ref()
        .and_then(PasteTarget::name)
        .map(str::to_owned);
    let _ = island.window.update(cx, |_, window, cx| {
        let on_frame = {
            let weak = Rc::downgrade(island);
            Rc::new(move |frame: Option<Rect>, cx: &mut App| {
                let Some(island) = weak.upgrade() else { return };
                if island.file_search.frame.replace(frame) == frame {
                    return;
                }
                let weak = Rc::downgrade(&island);
                cx.defer(move |_| {
                    if let Some(island) = weak.upgrade() {
                        mount_preview(&island);
                    }
                });
            })
        };
        let icons = island.view.read(cx).file_icons();
        let screen =
            cx.new(|cx| Screen::new(query.clone(), target, images(), on_frame, icons, window, cx));
        island.file_search.screen.replace(Some(screen.clone()));
        cx.subscribe(&screen, {
            let weak = Rc::downgrade(island);
            move |screen, request: &Request, cx| {
                let Some(island) = weak.upgrade() else { return };
                let request = request.clone();
                cx.spawn(async move |cx| {
                    let active = island.file_search.screen.borrow().as_ref() == Some(&screen);
                    if active {
                        screen_request(&island, request, cx);
                    }
                })
                .detach();
            }
        })
        .detach();
        let keys = island.view.read(cx).palette().favorites.keys().to_vec();
        screen.update(cx, |screen, cx| {
            screen.set_favorites(keys, cx);
            if !seed.is_empty() {
                screen.set_results(seed, cx);
            }
        });
        island
            .view
            .update(cx, |view, cx| view.show_page(screen.into(), cx));
    });
    publish(island, cx);
    enqueue(island, Query::Screen(query, Filter::All), false, cx);
}

fn screen_request(island: &Rc<Island>, request: Request, cx: &mut AsyncApp) {
    if island.file_search.screen.borrow().is_none() {
        return;
    }
    match request {
        Request::Search(text, filter) => enqueue(island, Query::Screen(text, filter), false, cx),
        Request::Inspect(hit) => inspect(island, hit, cx),
        Request::Action(hit, action) => perform(island, hit, action, cx),
        Request::Drag(hit) => drag(island, hit, cx),
        Request::Privacy => {
            island.hide(cx);
            platform::open_privacy_settings();
        }
        Request::Close => close_to_root(island, cx),
        Request::Escape => {
            close_to_root(island, cx);
            // Close and Pop to Root hides the whole window, as on every other launcher page.
            let behavior = cx.update(|cx| {
                island
                    .view
                    .read(cx)
                    .palette()
                    .preferences
                    .escape_key_behavior
            });
            if behavior == EscapeKeyBehavior::CloseAndPopToRoot {
                island.hide(cx);
                island.launcher_search_expires.set(None);
            }
        }
    }
}

fn close_to_root(island: &Rc<Island>, cx: &mut AsyncApp) {
    island.file_search.close();
    let _ = island.window.update(cx, |_, window, cx| {
        island
            .view
            .update(cx, |view, cx| view.close_page(window, cx));
        root_query(island, cx);
    });
}

fn inspect(island: &Rc<Island>, hit: Option<Hit>, cx: &mut AsyncApp) {
    let feature = &island.file_search;
    feature.inspect_task.replace(None);
    feature.inspection.replace(None);
    let Some(hit) = hit else {
        feature.preview.borrow_mut().clear();
        return;
    };
    if hit.directory {
        feature.preview.borrow_mut().clear();
    } else {
        // The last file's native view stays hidden until this file's inspection mounts it.
        feature.preview.borrow().hide();
    }
    let Some(screen) = feature.screen.borrow().as_ref().map(Entity::downgrade) else {
        return;
    };
    let weak = Rc::downgrade(island);
    feature.inspect_task.replace(Some(cx.spawn(async move |cx| {
        let work = hit.clone();
        let found = cx
            .background_spawn(async move { platform::inspect(&work) })
            .await;
        let Some(island) = weak.upgrade() else { return };
        let details = found.details;
        let inspection = Inspection {
            kind: details.kind,
            size: details.size.map(format_size),
            created: details.created.map(platform::stamp),
            modified: details.modified.map(platform::stamp),
            text: found.text,
        };
        if !hit.directory && found.kind != PreviewKind::Text {
            island
                .file_search
                .inspection
                .replace(Some((hit.clone(), found.kind)));
            mount_preview(&island);
        } else {
            island.file_search.preview.borrow_mut().clear();
        }
        screen
            .update(cx, |screen, cx| screen.set_inspection(&hit, inspection, cx))
            .ok();
    })));
}

fn format_size(bytes: u64) -> String {
    for (factor, name) in [(1_000_000_000, "GB"), (1_000_000, "MB"), (1_000, "KB")] {
        if bytes >= factor {
            return format!("{:.1} {name}", bytes as f64 / factor as f64);
        }
    }
    format!("{bytes} bytes")
}

fn mount_preview(island: &Island) {
    let feature = &island.file_search;
    let frame = feature.frame.get();
    let inspection = feature.inspection.borrow();
    let mut preview = feature.preview.borrow_mut();
    if let (Some(frame), Some((hit, kind))) = (frame, inspection.as_ref()) {
        preview.set(&island.launcher, frame, hit, *kind);
    } else {
        preview.hide();
    }
}

pub(super) fn drag(island: &Rc<Island>, hit: Hit, cx: &mut AsyncApp) {
    let weak = Rc::downgrade(island);
    let executor = cx.foreground_executor().clone();
    let mut app = cx.clone();
    island.file_search.drag.replace(platform::Drag::start(
        &hit,
        &island.launcher,
        move |landed| {
            executor
                .spawn(async move {
                    if let Some(island) = weak.upgrade() {
                        island.file_search.drag.replace(None);
                        if landed {
                            island.hide(&mut app);
                        }
                    }
                })
                .detach();
        },
    ));
}

pub(super) fn perform(island: &Rc<Island>, hit: Hit, action: Action, cx: &mut AsyncApp) {
    match action {
        Action::Open => {
            island.hide(cx);
            let (tx, rx) = async_channel::bounded(1);
            platform::open(&hit, move |error| {
                let _ = tx.try_send(error);
            });
            let island = island.clone();
            cx.spawn(async move |cx| {
                if let Ok(Some(error)) = rx.recv().await {
                    failure(&island, format!("Couldn’t Open {}", hit.name), error, cx);
                }
            })
            .detach();
        }
        Action::Reveal => {
            island.hide(cx);
            platform::reveal(&hit);
        }
        Action::Share => {
            island
                .view
                .update(cx, |view, _| view.set_sharing_file(true));
            let weak = Rc::downgrade(island);
            let executor = cx.foreground_executor().clone();
            let mut app = cx.clone();
            let share = platform::SharePicker::show(&hit, &island.launcher, move |cancelled| {
                executor
                    .spawn(async move {
                        if let Some(island) = weak.upgrade() {
                            island.file_search.share.replace(None);
                            island
                                .view
                                .update(&mut app, |view, _| view.set_sharing_file(false));
                            if cancelled && island.launcher.is_visible() {
                                island.launcher.make_key();
                            }
                        }
                    })
                    .detach();
            });
            if share.is_none() {
                island
                    .view
                    .update(cx, |view, _| view.set_sharing_file(false));
            }
            island.file_search.share.replace(share);
        }
        Action::Favorite => {
            if let Some(key) = hit.favorite_key() {
                island.view.update(cx, |view, cx| {
                    view.palette_mut().favorites.toggle(&key);
                    cx.emit(Effect::Save);
                    cx.notify();
                });
            }
        }
        Action::CopyFile => {
            if platform::copy_file(&hit).is_some() {
                message(island, "Copied file", cx);
            }
        }
        Action::PasteFile => {
            island.hide(cx);
            let target = island.file_search.target.borrow();
            islandcast_mac::emoji::paste_file(&hit, target.as_ref());
        }
        Action::CopyName | Action::CopyPath => {
            let value = if action == Action::CopyName {
                hit.name
            } else {
                hit.path.to_string_lossy().into_owned()
            };
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(value)));
            message(
                island,
                if action == Action::CopyName {
                    "Copied name"
                } else {
                    "Copied path"
                },
                cx,
            );
        }
        Action::Trash => {
            let weak = Rc::downgrade(island);
            let work = hit.clone();
            cx.spawn(async move |cx| {
                let result = cx
                    .background_spawn(async move { platform::trash(&work) })
                    .await;
                let Some(island) = weak.upgrade() else { return };
                if let Err(error) = result {
                    failure(
                        &island,
                        format!("Couldn’t Move {} to Trash", hit.name),
                        error,
                        cx,
                    );
                    return;
                }
                message(&island, "Moved to Trash", cx);
                island
                    .file_search
                    .search
                    .borrow_mut()
                    .recent
                    .retain(|file| file.path != hit.path);
                if let Some(screen) = island.file_search.screen.borrow().as_ref() {
                    screen.update(cx, |screen, cx| screen.remove(&hit, cx));
                } else {
                    let mut search = island.file_search.search.borrow_mut();
                    if let Some((Query::Root(query), hits)) = &mut search.last {
                        hits.retain(|file| file.path != hit.path);
                        let (query, results) = (query.clone(), hits.clone());
                        drop(search);
                        // Rows for an older launcher text stay out of the new text's results.
                        island.view.update(cx, |view, cx| {
                            let palette = view.palette_mut();
                            if palette.query() == query {
                                palette.set_file_results(results);
                                cx.notify();
                            }
                        });
                    }
                }
            })
            .detach();
        }
    }
}

fn message(island: &Island, title: &'static str, cx: &mut AsyncApp) {
    island.display_sound.show_message(
        islandcast_core::launcher::system_action::Feedback {
            title: title.into(),
            is_no_op: false,
        },
        cx,
    );
}

fn failure(island: &Rc<Island>, title: String, message: String, cx: &mut AsyncApp) {
    if !island.launcher.is_visible() {
        island.show(cx);
    }
    island.view.update(cx, |view, cx| {
        view.ask(
            Dialog {
                symbol: "exclamationmark.triangle",
                title,
                message,
                confirm_title: None,
                answer: Answer::Nothing,
            },
            cx,
        )
    });
}

fn settings_request(island: &Rc<Island>, request: SettingsRequest, cx: &mut AsyncApp) {
    match request {
        SettingsRequest::Preferences(prefs) => apply_preferences(island, prefs, cx),
        SettingsRequest::Privacy => platform::open_privacy_settings(),
        SettingsRequest::Refresh => {
            if cx.update(|cx| island.settings.view.read(cx).tab() == Tab::FileSearch) {
                refresh_access(island, cx);
            }
        }
        SettingsRequest::Rebuild => {
            let prefs = cx.update(|cx| preferences(island, cx));
            build(island, &prefs, true, Duration::ZERO, cx);
        }
        SettingsRequest::ChooseFolders(purpose) => {
            let folders = platform::choose_folders(match purpose {
                FolderPurpose::Scope => "Choose folders to index and search.",
                FolderPurpose::Ignore => "Choose folders to leave out of the index.",
            });
            let mut prefs = cx.update(|cx| preferences(island, cx));
            for folder in folders {
                match purpose {
                    FolderPurpose::Scope => prefs.add_scope(&folder, &island.file_search.home),
                    FolderPurpose::Ignore => prefs
                        .add_ignore(&file_search::abbreviate(&folder, &island.file_search.home)),
                }
            }
            apply_preferences(island, prefs, cx);
        }
        SettingsRequest::Record(start) => record(island, start, cx),
        SettingsRequest::Shortcut(chord) => {
            match set_command_shortcut(COMMAND, chord) {
                Ok(()) => {
                    island.file_search.shortcut_note.replace(None);
                    island.view.update(cx, |view, cx| {
                        view.palette_mut().file_shortcut = chord;
                        cx.emit(Effect::Save);
                    });
                }
                Err(error) => {
                    island
                        .file_search
                        .shortcut_note
                        .replace(Some(error.to_string().into()));
                }
            }
            cx.update(|cx| update_caps(island, cx));
            publish(island, cx);
        }
    }
}

fn apply_preferences(island: &Rc<Island>, prefs: Preferences, cx: &mut AsyncApp) {
    let previous = cx.update(|cx| preferences(island, cx));
    if previous == prefs {
        return;
    }
    let feature = &island.file_search;
    let changing_enabled = previous.enabled != prefs.enabled;
    island.view.update(cx, |view, cx| {
        let palette = view.palette_mut();
        palette.file_preferences = prefs.clone();
        if changing_enabled {
            palette.set_file_search(prefs.enabled.then_some(&feature.home));
        }
        if !prefs.show_in_launcher {
            palette.set_file_results(Vec::new());
        }
        cx.emit(Effect::Save);
        cx.notify();
    });
    if previous.scopes != prefs.scopes || (changing_enabled && prefs.enabled) {
        cx.update(|cx| update_missing(island, cx));
    }
    if changing_enabled {
        cx.update(|cx| apply_shortcut(island, cx));
    }
    if !prefs.enabled {
        feature.status.borrow_mut().clear();
        feature.status.borrow_mut().status = Status::Off;
        let screen_open = feature.screen.borrow().is_some();
        if screen_open {
            close_to_root(island, cx);
        } else {
            feature.close();
        }
        feature.search.borrow_mut().recent.clear();
        if let Some(folder) = data_folder() {
            let _ = std::fs::remove_dir_all(folder.join("FileIndex"));
        }
        publish(island, cx);
        return;
    }
    if changing_enabled {
        refresh_access(island, cx);
    } else if Policy::new(&prefs, feature.home.clone())
        != Policy::new(&previous, feature.home.clone())
    {
        build(island, &prefs, true, REBUILD_DELAY, cx);
    }
    if !prefs.show_in_launcher && matches!(feature.search.borrow().request, Some(Query::Root(_))) {
        feature.search.borrow_mut().cancel();
    }
    if island.launcher.is_visible() && feature.screen.borrow().is_none() {
        cx.update(|cx| root_query(island, cx));
    }
    publish(island, cx);
}

fn apply_shortcut(island: &Island, cx: &mut App) {
    let palette = island.view.read(cx).palette();
    let chord = palette
        .file_preferences
        .enabled
        .then_some(palette.file_shortcut)
        .flatten();
    if let Err(error) = set_command_shortcut(COMMAND, chord) {
        island
            .file_search
            .shortcut_note
            .replace(Some(error.to_string().into()));
    }
    update_caps(island, cx);
}

fn update_caps(island: &Island, cx: &mut App) {
    island.view.update(cx, |view, cx| {
        let palette = view.palette_mut();
        let caps = palette.file_shortcut.map(|chord| {
            (
                COMMAND.id().to_owned(),
                island.hyper_key.preferences().keycaps(chord),
            )
        });
        palette.replace_hotkey_caps(|id| id == COMMAND.id(), caps);
        cx.notify();
    });
}

fn record(island: &Rc<Island>, start: bool, cx: &mut AsyncApp) {
    island.file_search.recorder.replace(None);
    if !start {
        cx.update(|cx| apply_shortcut(island, cx));
        return;
    }
    let _ = set_command_shortcut(COMMAND, None);
    let page: WeakEntity<_> = island.settings.file_search.downgrade();
    let executor = cx.foreground_executor().clone();
    let app = cx.clone();
    let capture = KeyCapture::start(move |chord: Chord| {
        let (page, mut app) = (page.clone(), app.clone());
        executor
            .spawn(async move {
                page.update(&mut app, |page, cx| page.key_pressed(chord, cx))
                    .ok();
            })
            .detach();
        true
    });
    if capture.is_none() {
        island
            .settings
            .file_search
            .update(cx, |page, cx| page.stop_recording(cx));
        island
            .file_search
            .shortcut_note
            .replace(Some("Couldn’t start recording a shortcut".into()));
        publish(island, cx);
    }
    island.file_search.recorder.replace(capture);
}

#[cfg(test)]
mod tests {
    use super::{Change, WatchUpdate};

    #[test]
    fn watcher_coalesces_counts_and_keeps_pending_flags() {
        let mut pending = WatchUpdate::default();
        pending.record(Change::Updated {
            items: 10,
            recent_changed: true,
        });
        pending.record(Change::Rebuild);
        pending.record(Change::Updated {
            items: 12,
            recent_changed: false,
        });
        let change = std::mem::take(&mut pending);
        assert_eq!(change.items, Some(12));
        assert!(change.recent_changed && change.rebuild);
        assert!(pending.items.is_none());
        assert!(!pending.recent_changed && !pending.rebuild);
    }
}

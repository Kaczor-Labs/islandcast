// Ported from Tinycast, Tinycast/App/AppCore.swift and
// Tinycast/Features/{Quicklinks/UI/QuicklinkCoordinator,Snippets/UI/SnippetCoordinator}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

mod activation;
mod operations;
mod shortcuts;

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui_kit::{AnyView, AnyWindowHandle, App, AppContext, Entity, Global, Window};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::settings::tab::Tab;
use islandcast_core::text_items::{
    Enabled,
    placeholders::{DatePart, DateRequest, DynamicValues},
    quicklinks,
    snippets::{self, KeywordBuffer, ListenerAction, ListenerState, TapState, listener_action},
    transfer::DeliveryGeneration,
};
use islandcast_mac::text_items::{
    KeywordTap, ShortcutRegistration, SnippetWatch, TextTarget, WatchError, WorkspaceWatch,
    accessibility_granted, compare_names, session_active,
};
use islandcast_ui::settings::text_items::TextItemsSettings;
use islandcast_ui::text_items::{
    Dispatch, Item, ItemAction, Library, LibraryKind, Request, Screen, TextItems, shortcut_caps,
};

use crate::{Island, data_folder, images, now};
use shortcuts::HotKey;

const LINKS: [Command; 4] = [
    Command::CreateQuicklink,
    Command::SearchQuicklinks,
    Command::ImportQuicklinks,
    Command::ExportQuicklinks,
];
const SNIPPETS: [Command; 2] = [Command::SearchSnippets, Command::CreateSnippet];

enum Event {
    Watch(u64, Result<(), WatchError>),
    Workspace,
    Shortcut(HotKey),
}

#[derive(Clone, Copy)]
enum ReturnTo {
    Root,
    Browse(LibraryKind),
    Settings(LibraryKind),
    External,
}

enum Confirmation {
    Delete(Item),
    EnableSnippets,
    DefaultHandler(quicklinks::OpenRequest),
}

struct SnippetLoad {
    library: Option<snippets::Snippets>,
    result: Result<(snippets::Snapshot, Vec<PathBuf>), snippets::Error>,
}

impl SnippetLoad {
    fn read(folder: PathBuf, watching: bool) -> Self {
        match snippets::Snippets::open(&folder) {
            Ok(library) => {
                let result = if watching {
                    library.list_with_linked_paths()
                } else {
                    library.list().map(|snapshot| (snapshot, Vec::new()))
                };
                Self {
                    library: Some(library),
                    result,
                }
            }
            Err(error) => Self {
                library: None,
                result: Err(error),
            },
        }
    }
}

struct Runtime {
    island: Weak<OnceCell<Rc<Island>>>,
    library: Entity<Library>,
    data: PathBuf,
    home: PathBuf,
    links: RefCell<Result<quicklinks::Quicklinks, String>>,
    snippet_preferences: RefCell<Result<snippets::Preferences, String>>,
    snippets: RefCell<Option<snippets::Snippets>>,
    snapshot: RefCell<Rc<snippets::Snapshot>>,
    snippet_error: RefCell<Option<String>>,
    snippet_folder: RefCell<Option<PathBuf>>,
    reload: async_channel::Sender<()>,
    reload_revision: Cell<u64>,
    linked_paths: RefCell<Option<Vec<PathBuf>>>,
    events: async_channel::Sender<Event>,
    workspace: RefCell<Option<WorkspaceWatch>>,
    watch: RefCell<Option<SnippetWatch>>,
    watch_revision: Cell<u64>,
    watch_error: RefCell<Option<String>>,
    tap: RefCell<Option<KeywordTap>>,
    keywords: RefCell<KeywordBuffer>,
    shortcuts: RefCell<Vec<(HotKey, quicklinks::Shortcut, ShortcutRegistration)>>,
    saved_shortcuts: RefCell<Result<snippets::Shortcuts, String>>,
    capture: RefCell<Option<islandcast_mac::KeyCapture>>,
    target: RefCell<Option<TextTarget>>,
    page: RefCell<Option<Entity<TextItems>>>,
    separate_window: Cell<Option<AnyWindowHandle>>,
    browser: Cell<Option<LibraryKind>>,
    return_to: Cell<ReturnTo>,
    pending: RefCell<Option<activation::Pending>>,
    confirmation: RefCell<Option<Confirmation>>,
    generation: DeliveryGeneration,
    favorite_revision: Cell<u64>,
}

struct Feature(Rc<Runtime>);
impl Global for Feature {}

pub(super) async fn deliver_text(
    target: &islandcast_mac::text_items::TextTarget,
    expansion: &islandcast_core::text_items::placeholders::Expansion,
    insertion: islandcast_core::text_items::snippets::Insertion<'_>,
    current: impl Fn() -> bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), islandcast_core::text_items::snippets::DeliveryError> {
    target
        .deliver(expansion, insertion, &current, async |delay| {
            executor.timer(delay).await;
            current()
        })
        .await
}

/// Own the libraries, launcher's routes, global shortcuts, folder watch and keyword tap.
pub(super) fn setup(island: &Rc<OnceCell<Rc<Island>>>, cx: &mut App) {
    let Some(data) = data_folder() else { return };
    let (events, receiver) = async_channel::unbounded();
    let runtime = Runtime::new(island, data, events, cx);
    cx.set_global(Feature(runtime.clone()));
    cx.on_window_closed({
        let runtime = Rc::downgrade(&runtime);
        move |_, id| {
            if let Some(runtime) = runtime.upgrade()
                && runtime
                    .separate_window
                    .get()
                    .is_some_and(|window| window.window_id() == id)
            {
                runtime.separate_window.take();
                runtime.page.take();
                runtime.browser.set(None);
                runtime.stop_capture();
                runtime.cancel();
            }
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok(event) = receiver.recv().await {
            cx.update(|cx| match event {
                Event::Watch(revision, result) => {
                    if runtime.watch_revision.get() != revision || runtime.watch.borrow().is_none()
                    {
                        return;
                    }
                    if let Err(error) = result {
                        runtime.watch.take();
                        runtime.watch_error.replace(Some(error.to_string()));
                        runtime.reload_snippets();
                        runtime.publish(cx);
                    } else {
                        runtime.queue_snippet_reload();
                    }
                }
                Event::Workspace => {
                    runtime
                        .keywords
                        .borrow_mut()
                        .input(snippets::Input::Reset, Duration::ZERO);
                    if runtime.sync_listener(cx) {
                        runtime.publish(cx);
                    }
                }
                Event::Shortcut(binding) => runtime.fire(binding, cx),
            });
        }
    })
    .detach();
}

/// Publish the libraries once the launcher and its index are both available.
pub(super) fn launcher_ready(cx: &mut App) {
    if let Some(feature) = cx.try_global::<Feature>() {
        let runtime = feature.0.clone();
        runtime.open_snippets();
        runtime.sync_listener(cx);
        runtime.publish(cx);
    }
}

pub(super) fn panes(window: &mut Window, cx: &mut App) -> Vec<(Tab, AnyView)> {
    let Some(feature) = cx.try_global::<Feature>() else {
        return Vec::new();
    };
    let runtime = feature.0.clone();
    [
        (Tab::Quicklinks, LibraryKind::Quicklinks),
        (Tab::Snippets, LibraryKind::Snippets),
    ]
    .into_iter()
    .map(|(tab, kind)| {
        let page = cx.new(|cx| {
            TextItemsSettings::new(
                kind,
                runtime.library.clone(),
                runtime.dispatch(),
                images(),
                window,
                cx,
            )
        });
        (tab, page.into())
    })
    .collect()
}

pub(super) fn launcher_opening(cx: &mut App) {
    if let Some(feature) = cx.try_global::<Feature>() {
        let runtime = &feature.0;
        runtime.target.replace(TextTarget::frontmost().ok());
    }
}

pub(super) fn launcher_closed(cx: &mut App) {
    if let Some(feature) = cx.try_global::<Feature>() {
        let runtime = &feature.0;
        runtime.page.take();
        runtime.browser.set(None);
        runtime.stop_capture();
        if runtime.pending.borrow().is_some() || runtime.confirmation.borrow().is_some() {
            runtime.cancel();
        }
    }
}

pub(super) fn save_favorites(
    cx: &App,
    favorites: &islandcast_core::launcher::favorites::Favorites,
) {
    let Some(feature) = cx.try_global::<Feature>() else {
        return;
    };
    if feature.0.favorite_revision.replace(favorites.revision()) == favorites.revision() {
        return;
    }
    let mut links = feature.0.links.borrow_mut();
    let Ok(links) = links.as_mut() else { return };
    let Ok(rows) = links.list() else { return };
    for row in rows {
        let favorite = favorites.is_favorite(&format!("quicklink:{}", row.id.as_str()));
        if favorite != row.bindings.favorite {
            let mut bindings = row.bindings;
            bindings.favorite = favorite;
            if let Err(error) = links.set_bindings(&row.id, bindings) {
                eprintln!("Islandcast could not save a quicklink favorite: {error}");
            }
        }
    }
}

fn command_request(command: Command) -> Option<Request> {
    Some(match command {
        Command::CreateQuicklink => Request::Create(LibraryKind::Quicklinks),
        Command::SearchQuicklinks => Request::Browse(LibraryKind::Quicklinks),
        Command::ImportQuicklinks => Request::Import,
        Command::ExportQuicklinks => Request::Export,
        Command::SearchSnippets => Request::Browse(LibraryKind::Snippets),
        Command::CreateSnippet => Request::CreateSnippetFromSelection,
        _ => return None,
    })
}

pub(super) fn command(id: &str, cx: &mut App) {
    if let Some(feature) = cx.try_global::<Feature>()
        && let Some(request) = Command::for_entry_id(id).and_then(command_request)
    {
        feature.0.return_to.set(ReturnTo::Root);
        (feature.0.dispatch())(request, cx);
    }
}

pub(super) fn root_item(
    id: &str,
    action: ItemAction,
    query: String,
    arguments: islandcast_core::text_items::placeholders::Arguments,
    cx: &mut App,
) {
    let Some(feature) = cx.try_global::<Feature>() else {
        return;
    };
    let runtime = feature.0.clone();
    let item = {
        let library = runtime.library.read(cx);
        library
            .links
            .iter()
            .chain(&library.snippets)
            .find(|row| row.key() == id)
            .cloned()
    };
    if let Some(item) = item {
        cx.defer(move |cx| {
            runtime.return_to.set(ReturnTo::Root);
            match (&item, action) {
                (Item::Link(row), ItemAction::Open | ItemAction::DefaultHandler) => {
                    let handler = if action == ItemAction::Open {
                        quicklinks::Handler::Configured
                    } else {
                        quicklinks::Handler::SystemDefault
                    };
                    runtime.start_link_with_arguments(
                        row.id.clone(),
                        activation::LinkSource::Root(query),
                        handler,
                        arguments,
                        cx,
                    );
                }
                (Item::Snippet(row), ItemAction::Open | ItemAction::Copy | ItemAction::Paste) => {
                    runtime.start_snippet(row.id.clone(), action, None, cx);
                }
                _ => runtime.handle(Request::Item(item, action), cx),
            }
        });
    }
}

impl Runtime {
    fn new(
        island: &Rc<OnceCell<Rc<Island>>>,
        data: PathBuf,
        events: async_channel::Sender<Event>,
        cx: &mut App,
    ) -> Rc<Self> {
        let (reload, requests) = async_channel::bounded(1);
        let runtime = Rc::new(Self {
            island: Rc::downgrade(island),
            library: cx.new(|_| Library::default()),
            links: RefCell::new(
                quicklinks::Quicklinks::open_ordered_by(&data, compare_names)
                    .map_err(|error| error.to_string()),
            ),
            snippet_preferences: RefCell::new(
                snippets::Preferences::load(&data).map_err(|error| error.to_string()),
            ),
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default(),
            saved_shortcuts: RefCell::new(
                snippets::Shortcuts::load(&data).map_err(|error| error.to_string()),
            ),
            data,
            snippets: RefCell::new(None),
            snapshot: RefCell::new(Rc::default()),
            snippet_error: RefCell::new(None),
            snippet_folder: RefCell::new(None),
            reload,
            reload_revision: Cell::new(0),
            linked_paths: RefCell::new(None),
            events,
            workspace: RefCell::new(None),
            watch: RefCell::new(None),
            watch_revision: Cell::new(0),
            watch_error: RefCell::new(None),
            tap: RefCell::new(None),
            keywords: RefCell::new(KeywordBuffer::default()),
            shortcuts: RefCell::new(Vec::new()),
            capture: RefCell::new(None),
            target: RefCell::new(None),
            page: RefCell::new(None),
            separate_window: Cell::new(None),
            browser: Cell::new(None),
            return_to: Cell::new(ReturnTo::Root),
            pending: RefCell::new(None),
            confirmation: RefCell::new(None),
            generation: DeliveryGeneration::default(),
            favorite_revision: Cell::new(0),
        });
        let weak = Rc::downgrade(&runtime);
        cx.spawn(async move |cx| {
            while requests.recv().await.is_ok() {
                let Some(runtime) = weak.upgrade() else { break };
                let Some(folder) = runtime.snippet_folder.borrow().clone() else {
                    continue;
                };
                let revision = runtime.reload_revision.get();
                let watching = runtime.snippets_enabled() == Enabled::On;
                let load = cx
                    .background_spawn(async move { SnippetLoad::read(folder, watching) })
                    .await;
                if runtime.reload_revision.get() == revision {
                    cx.update(|cx| {
                        runtime.apply_snippet_load(load, watching);
                        runtime.sync_listener(cx);
                        runtime.publish(cx);
                    });
                }
            }
        })
        .detach();
        runtime
    }

    fn island(&self) -> Option<Rc<Island>> {
        self.island.upgrade()?.get().cloned()
    }

    fn dispatch(self: &Rc<Self>) -> Dispatch {
        let runtime = Rc::downgrade(self);
        Rc::new(move |request, cx| {
            let runtime = runtime.clone();
            cx.defer(move |cx| {
                if let Some(runtime) = runtime.upgrade() {
                    runtime.handle(request, cx);
                }
            });
        })
    }

    fn present(self: &Rc<Self>, screen: Screen, cx: &mut App) -> bool {
        let Some(island) = self.island() else {
            return false;
        };
        if Island::resting_frame().is_none() {
            return self.present_separate(screen, cx);
        }
        if !island.launcher.is_visible() {
            let runtime = self.clone();
            cx.spawn(async move |cx| {
                island.show(cx);
                cx.update(|cx| {
                    if island.launcher.is_visible() {
                        runtime.present(screen, cx);
                    } else {
                        runtime.cancel();
                    }
                });
            })
            .detach();
            return true;
        }
        island
            .window
            .update(cx, |_, window, cx| {
                let page = cx.new(|cx| {
                    TextItems::new(
                        screen,
                        self.library.clone(),
                        self.dispatch(),
                        images(),
                        window,
                        cx,
                    )
                });
                self.page.replace(Some(page.clone()));
                island
                    .view
                    .update(cx, |view, cx| view.show_page(page.into(), cx));
            })
            .is_ok()
    }

    // A keyword or global shortcut can run while the island has no external display.
    fn present_separate(self: &Rc<Self>, screen: Screen, cx: &mut App) -> bool {
        self.close_separate(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(
                    None,
                    gpui_kit::size(gpui_kit::px(630.0), gpui_kit::px(400.0)),
                    cx,
                ),
            )),
            is_resizable: false,
            ..Default::default()
        };
        match gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                TextItems::new(
                    screen,
                    self.library.clone(),
                    self.dispatch(),
                    images(),
                    window,
                    cx,
                )
            })
        }) {
            Ok((window, view)) => {
                self.separate_window.set(Some(window));
                self.page.replace(Some(view));
                true
            }
            Err(_) => {
                self.cancel();
                false
            }
        }
    }

    fn close_separate(&self, cx: &mut App) {
        if let Some(window) = self.separate_window.take() {
            self.page.take();
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
    }

    fn hide(&self, cx: &mut App) {
        self.close_separate(cx);
        if let Some(island) = self.island() {
            crate::later_hide(&island, cx);
        }
    }

    fn leave(self: &Rc<Self>, cx: &mut App) {
        self.close_separate(cx);
        let Some(island) = self.island() else { return };
        match self.return_to.replace(ReturnTo::Root) {
            ReturnTo::Browse(kind) => self.browse(kind, cx),
            ReturnTo::Settings(kind) => {
                self.page.take();
                let tab = match kind {
                    LibraryKind::Quicklinks => Tab::Quicklinks,
                    LibraryKind::Snippets => Tab::Snippets,
                };
                crate::later_settings(&island, Some(tab), cx);
            }
            ReturnTo::External => self.hide(cx),
            ReturnTo::Root => {
                self.page.take();
                self.browser.set(None);
                let _ = island.window.update(cx, |_, window, cx| {
                    island
                        .view
                        .update(cx, |view, cx| view.close_page(window, cx))
                });
            }
        }
    }

    fn browse(self: &Rc<Self>, kind: LibraryKind, cx: &mut App) {
        self.browser.set(Some(kind));
        self.present(Screen::Browse(kind), cx);
    }

    fn notice(self: &Rc<Self>, title: &str, message: impl ToString, cx: &mut App) {
        self.present(Screen::Notice(title.into(), message.to_string(), None), cx);
    }

    fn error(self: &Rc<Self>, error: impl ToString, cx: &mut App) {
        let page = self.page.borrow().clone();
        if let Some(page) = page {
            page.update(cx, |page, cx| page.set_error(error.to_string(), cx));
        } else {
            self.notice("Couldn’t Complete the Action", error, cx);
        }
    }

    fn cancel(&self) {
        self.generation.cancel();
        self.pending.take();
        self.confirmation.take();
        self.keywords.borrow_mut().finish_prompt();
    }

    fn open_snippets(&self) {
        let folder = self
            .snippet_preferences
            .borrow()
            .as_ref()
            .ok()
            .map(|preferences| preferences.folder(&self.data));
        let changed_folder = *self.snippet_folder.borrow() != folder;
        self.snippet_folder.replace(folder);
        if changed_folder {
            self.watch.take();
            self.watch_error.take();
            self.linked_paths.take();
            self.snippets.take();
            self.snippet_error.take();
        }
        if changed_folder
            || self.snippets_enabled() == Enabled::On && self.linked_paths.borrow().is_none()
        {
            self.update_snapshot(snippets::Snapshot::default());
        }
        self.reload_snippets();
    }

    fn reload_snippets(&self) {
        self.reload_revision
            .set(self.reload_revision.get().wrapping_add(1));
        self.queue_snippet_reload();
    }

    fn queue_snippet_reload(&self) {
        let _ = self.reload.try_send(());
    }

    fn apply_snippet_load(&self, load: SnippetLoad, watching: bool) {
        if let Some(library) = load.library {
            if self
                .snippets
                .borrow()
                .as_ref()
                .map(snippets::Snippets::folder)
                != Some(library.folder())
            {
                self.watch.take();
                self.linked_paths.take();
            }
            self.snippets.replace(Some(library));
        } else {
            self.snippets.take();
            self.watch.take();
            self.linked_paths.take();
        }
        let snapshot = match load.result {
            Ok((snapshot, linked_paths)) => {
                if watching
                    && self.snippets_enabled() == Enabled::On
                    && self.linked_paths.borrow().as_ref() != Some(&linked_paths)
                {
                    self.watch.take();
                    self.linked_paths.replace(Some(linked_paths));
                }
                let issues = snapshot
                    .issues
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                self.snippet_error
                    .replace((!issues.is_empty()).then(|| issues.join("\n")));
                if self.snippets_enabled() == Enabled::On
                    && let Ok(saved) = self.saved_shortcuts.borrow_mut().as_mut()
                    && saved.prune_snippets(&snapshot)
                    && let Err(error) = saved.save(&self.data)
                {
                    eprintln!("Islandcast could not save snippet shortcuts: {error}");
                }
                snapshot
            }
            Err(error) => {
                self.snippet_error.replace(Some(error.to_string()));
                snippets::Snapshot::default()
            }
        };
        self.update_snapshot(snapshot);
    }

    fn update_snapshot(&self, snapshot: snippets::Snapshot) {
        if self.snapshot.borrow().records != snapshot.records {
            let enabled = self.snippets_enabled();
            self.keywords.borrow_mut().update(&snapshot, enabled);
        }
        self.snapshot.replace(Rc::new(snapshot));
    }

    fn snippets_enabled(&self) -> Enabled {
        if self
            .snippet_preferences
            .borrow()
            .as_ref()
            .is_ok_and(|settings| settings.enabled)
        {
            Enabled::On
        } else {
            Enabled::Off
        }
    }

    fn publish(&self, cx: &mut App) {
        let links = self.links.borrow();
        let (preferences, rows, link_error) = match links.as_ref() {
            Ok(links) => match (links.preferences(), links.list()) {
                (Ok(preferences), Ok(rows)) => (preferences, rows, None),
                (Err(error), _) | (_, Err(error)) => (
                    quicklinks::Preferences::default(),
                    Vec::new(),
                    Some(error.to_string()),
                ),
            },
            Err(error) => (
                quicklinks::Preferences::default(),
                Vec::new(),
                Some(error.clone()),
            ),
        };
        let snippets = self.snippet_preferences.borrow();
        let snippet_settings = snippets.as_ref().cloned().unwrap_or_default();
        let mut snippet_rows = self.snapshot.borrow().records.clone();
        snippet_rows.sort_by(|left, right| {
            right
                .draft
                .pinned
                .cmp(&left.draft.pinned)
                .then_with(|| compare_names(&left.draft.name, &right.draft.name))
                .then_with(|| left.id.path().cmp(right.id.path()))
        });
        let links = rows.into_iter().map(Item::Link).collect::<Vec<_>>();
        let link_dates = links
            .iter()
            .filter_map(|row| match row {
                Item::Link(link) => {
                    let clock = islandcast_mac::text_items::Clock::at_unix_seconds(
                        link.created_at as f64 / 1_000.0,
                    );
                    let date = clock.format_date(&DateRequest {
                        part: DatePart::DateTime,
                        format: None,
                        locale: None,
                        offsets: vec![],
                    });
                    Some((row.key(), date))
                }
                Item::Snippet(_) => None,
            })
            .collect();
        let snippets_error = snippets.as_ref().err().cloned().or_else(|| {
            match (
                self.watch_error.borrow().as_ref(),
                self.snippet_error.borrow().as_ref(),
            ) {
                (Some(watch), Some(load)) => Some(format!("{watch}\n{load}")),
                (Some(error), None) | (None, Some(error)) => Some(error.clone()),
                (None, None) => None,
            }
        });
        let snippet_rows = snippet_rows
            .into_iter()
            .map(Item::Snippet)
            .collect::<Vec<_>>();
        let mut applications = Vec::new();
        let mut hidden_commands = Vec::new();
        let mut aliases = std::collections::BTreeMap::new();
        let commands = LINKS.into_iter().chain(SNIPPETS);
        let mut shortcuts = self
            .saved_shortcuts
            .borrow()
            .as_ref()
            .map(|saved| {
                saved
                    .iter()
                    .map(|(id, shortcut)| (id.to_owned(), shortcut))
                    .collect::<std::collections::BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        for row in &links {
            if let Item::Link(link) = row {
                if let Some(shortcut) = link.bindings.shortcut {
                    shortcuts.insert(row.key(), shortcut);
                }
                if let Some(alias) = &link.bindings.alias {
                    aliases.insert(row.key(), alias.clone());
                }
            }
        }
        if let Some(island) = self.island() {
            island.view.update(cx, |view, cx| {
                let palette = view.palette_mut();
                for entry in palette
                    .index
                    .entries()
                    .iter()
                    .filter(|entry| entry.kind == Kind::Application)
                {
                    if let Some(bundle) = &entry.bundle_id
                        && !applications.iter().any(|(_, id)| id == bundle)
                    {
                        applications.push((entry.name.clone(), bundle.clone()));
                    }
                }
                palette.index.replace_kind(
                    Kind::Quicklink,
                    links
                        .iter()
                        .filter_map(|row| match row {
                            Item::Link(link)
                                if preferences.enabled
                                    && preferences.show_in_launcher
                                    && link.enabled
                                    && link.draft.show_in_root =>
                            {
                                let mut entry = row.entry();
                                entry.symbol = Some(link.icon().into());
                                entry.arguments = link.template().arguments();
                                palette.aliases.set_alias(
                                    link.bindings.alias.as_deref().unwrap_or_default(),
                                    &entry.id,
                                );
                                if link.bindings.favorite
                                    && !palette.favorites.is_favorite(&entry.id)
                                {
                                    palette.favorites.toggle(&entry.id);
                                }
                                Some(entry)
                            }
                            _ => None,
                        })
                        .collect(),
                );
                palette.index.replace_kind(
                    Kind::Snippet,
                    snippet_rows
                        .iter()
                        .filter(|row| {
                            snippet_settings.enabled
                                && snippet_settings.show_in_launcher
                                && row.enabled()
                        })
                        .map(Item::entry)
                        .collect(),
                );
                let entries: Vec<Entry> = commands
                    .clone()
                    .filter(|command| {
                        let (on, listed) = if LINKS.contains(command) {
                            (preferences.enabled, preferences.show_in_launcher)
                        } else {
                            (snippet_settings.enabled, snippet_settings.show_in_launcher)
                        };
                        let enabled = on && listed;
                        if !palette.visibility.is_item_visible(command.id()) {
                            hidden_commands.push(*command);
                        }
                        if let Some(alias) = palette.aliases.alias(command.id()) {
                            aliases.insert(command.id().to_owned(), alias.to_owned());
                        }
                        enabled
                    })
                    .map(|command| Entry::new(command.id(), command.name(), Kind::Command))
                    .collect();
                let owned: Vec<&str> = commands.clone().map(Command::id).collect();
                palette
                    .index
                    .replace_commands(|id| owned.contains(&id), entries);
                palette.replace_hotkey_caps(
                    |id| {
                        owned.contains(&id)
                            || id.starts_with("quicklink:")
                            || id.starts_with("snippet:")
                    },
                    shortcuts
                        .iter()
                        .map(|(id, shortcut)| (id.clone(), shortcut_caps(*shortcut))),
                );
                cx.notify();
            });
        }
        self.library.update(cx, |library, cx| {
            *library = Library {
                links,
                snippets: snippet_rows,
                quicklinks: preferences,
                snippets_enabled: snippet_settings.enabled,
                snippets_in_launcher: snippet_settings.show_in_launcher,
                needs_accessibility: snippet_settings.enabled && self.tap.borrow().is_none(),
                snippet_folder: snippet_settings.folder(&self.data),
                custom_folder: snippet_settings.folder.is_some(),
                copy_by_default: snippet_settings.copy_by_default,
                new_window: preferences.new_window,
                link_error,
                snippet_error: snippets_error,
                applications,
                aliases,
                shortcuts,
                hidden_commands,
                link_dates,
            };
            cx.notify();
        });
        self.sync_shortcuts();
    }

    /// Snippets watches its folder and app switches only while it is on
    /// (Tinycast/Features/Snippets/UI/SnippetCoordinator.swift:106-119,
    /// Tinycast/Features/Snippets/Service/SnippetKeywordListener.swift:169-188).
    fn sync_watches(&self) -> bool {
        if self.snippets_enabled() == Enabled::Off {
            self.watch.take();
            self.workspace.take();
            self.linked_paths.take();
            return self.watch_error.take().is_some();
        }
        if self.workspace.borrow().is_none() {
            let events = self.events.clone();
            self.workspace.replace(WorkspaceWatch::start(move |_| {
                let _ = events.try_send(Event::Workspace);
            }));
        }
        if self.watch.borrow().is_some() {
            return false;
        }
        let library = self.snippets.borrow();
        let paths = self.linked_paths.borrow();
        let (Some(library), Some(paths)) = (library.as_ref(), paths.as_ref()) else {
            return false;
        };
        let events = self.events.clone();
        let revision = self.watch_revision.get().wrapping_add(1);
        self.watch_revision.set(revision);
        match SnippetWatch::start_with_linked_paths(library.folder(), paths, move |result| {
            let _ = events.try_send(Event::Watch(revision, result));
        }) {
            Ok(watch) => {
                self.watch.replace(Some(watch));
                // Catch edits between reading the files and starting the stream.
                self.queue_snippet_reload();
                self.watch_error.take().is_some()
            }
            Err(error) => {
                let error = error.to_string();
                let changed = self.watch_error.borrow().as_ref() != Some(&error);
                self.watch_error.replace(Some(error));
                changed
            }
        }
    }

    fn sync_listener(self: &Rc<Self>, cx: &mut App) -> bool {
        let watch_changed = self.sync_watches();
        let enabled = self.snippets_enabled();
        let session = if enabled == Enabled::On && session_active() && accessibility_granted() {
            ListenerState::Active
        } else {
            ListenerState::NeedsAccessibility
        };
        let state = self
            .tap
            .borrow()
            .as_ref()
            .map_or(TapState::Absent, KeywordTap::state);
        let listener_changed = match listener_action(enabled, session, state).1 {
            ListenerAction::Keep => false,
            ListenerAction::Remove => {
                self.tap.take();
                self.keywords.borrow_mut().finish_prompt();
                true
            }
            ListenerAction::Install => {
                let executor = cx.foreground_executor().clone();
                let app = cx.to_async();
                let runtime = Rc::downgrade(self);
                let tap = KeywordTap::start(move |event| {
                    let Some(runtime) = runtime.upgrade() else {
                        return;
                    };
                    // Advance the generation synchronously before a deferred delivery can run.
                    let matched = event.apply(&mut runtime.keywords.borrow_mut());
                    if matched.is_none() && !event.tap_was_disabled() {
                        return;
                    }
                    let app = app.clone();
                    executor
                        .spawn(async move {
                            app.update(|cx| {
                                if let Some((matched, target)) = matched {
                                    runtime.start_snippet(
                                        matched.id.clone(),
                                        ItemAction::Paste,
                                        Some((matched, target)),
                                        cx,
                                    );
                                } else if runtime.sync_listener(cx) {
                                    runtime.publish(cx);
                                }
                            });
                        })
                        .detach();
                })
                .ok();
                let installed = tap.is_some();
                self.tap.replace(tap);
                installed
            }
            ListenerAction::Reenable => {
                if self
                    .tap
                    .borrow()
                    .as_ref()
                    .is_some_and(|tap| tap.reenable().is_ok())
                {
                    true
                } else {
                    self.tap.take();
                    true
                }
            }
        };
        listener_changed || watch_changed
    }
}

fn epoch() -> i64 {
    (now() * 1_000.0) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn failed_snippet_open_discards_the_library_and_watch(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let folder = snippets::Preferences::default().folder(data.path());
        let library = snippets::Snippets::open(&folder).unwrap();
        let watch = SnippetWatch::start(library.folder(), |_| {}).unwrap();
        std::fs::rename(&folder, data.path().join("moved")).unwrap();
        std::fs::write(&folder, "not a directory").unwrap();

        cx.update(|cx| {
            let (events, _) = async_channel::unbounded();
            let runtime = Runtime::new(&Rc::default(), data.path().to_owned(), events, cx);
            runtime.snippets.replace(Some(library));
            runtime.watch.replace(Some(watch));
            runtime.linked_paths.replace(Some(Vec::new()));

            runtime.apply_snippet_load(SnippetLoad::read(folder, true), true);

            assert!(runtime.snippet_error.borrow().is_some());
            assert!(runtime.snippets.borrow().is_none());
            assert!(runtime.watch.borrow().is_none());
            assert!(runtime.linked_paths.borrow().is_none());
        });
    }

    #[gpui_kit::test]
    fn snippet_reload_can_return_before_loading_the_folder(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let folder = snippets::Preferences::default().folder(data.path());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("entry.md"), "Snippet body").unwrap();

        let runtime = cx.update(|cx| {
            let (events, _) = async_channel::unbounded();
            let runtime = Runtime::new(&Rc::default(), data.path().to_owned(), events, cx);
            runtime.open_snippets();
            assert!(runtime.snapshot.borrow().records.is_empty());
            runtime
        });
        cx.run_until_parked();
        assert_eq!(
            runtime.snapshot.borrow().records[0].draft.body,
            "Snippet body"
        );
    }
}

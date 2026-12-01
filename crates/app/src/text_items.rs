// Ported from Tinycast, Tinycast/App/AppCore.swift and
// Tinycast/Features/{Quicklinks/UI/QuicklinkCoordinator,Snippets/UI/SnippetCoordinator}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

mod activation;
mod operations;

use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui_kit::{AnyView, App, AppContext, Entity, Global, Window};
use islandcast_core::launcher::command::Command;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::settings::tab::Tab;
use islandcast_core::text_items::{
    Enabled, quicklinks,
    snippets::{self, KeywordBuffer, ListenerAction, ListenerState, TapState, listener_action},
};
use islandcast_mac::text_items::{
    KeywordTap, ShortcutRegistration, SnippetWatch, TextTarget, WorkspaceWatch,
    accessibility_granted, compare_names, session_active,
};
use islandcast_ui::settings::text_items::TextItemsSettings;
use islandcast_ui::text_items::{
    Dispatch, Item, ItemAction, Library, LibraryKind, Request, Screen, TextItems,
};

use crate::{Island, data_folder, images, now};

const LINKS: [Command; 4] = [
    Command::CreateQuicklink,
    Command::SearchQuicklinks,
    Command::ImportQuicklinks,
    Command::ExportQuicklinks,
];
const SNIPPETS: [Command; 2] = [Command::SearchSnippets, Command::CreateSnippet];

enum Event {
    Reload,
    Workspace,
    Shortcut(quicklinks::Id),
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
    events: async_channel::Sender<Event>,
    _workspace: Option<WorkspaceWatch>,
    watch: RefCell<Option<SnippetWatch>>,
    tap: RefCell<Option<KeywordTap>>,
    keywords: RefCell<KeywordBuffer>,
    shortcuts: RefCell<Vec<(quicklinks::Id, quicklinks::Shortcut, ShortcutRegistration)>>,
    capture: RefCell<Option<islandcast_mac::KeyCapture>>,
    target: RefCell<Option<TextTarget>>,
    page: RefCell<Option<Entity<TextItems>>>,
    browser: Cell<Option<LibraryKind>>,
    return_to: Cell<ReturnTo>,
    pending: RefCell<Option<activation::Pending>>,
    confirmation: RefCell<Option<Confirmation>>,
    generation: Cell<u64>,
}

struct Feature(Rc<Runtime>);
impl Global for Feature {}

/// Own the libraries, launcher's routes, global shortcuts, folder watch and keyword tap.
pub(super) fn setup(island: &Rc<OnceCell<Rc<Island>>>, cx: &mut App) {
    let Some(data) = data_folder() else { return };
    let (events, receiver) = async_channel::unbounded();
    let workspace = WorkspaceWatch::start({
        let events = events.clone();
        move |_| {
            let _ = events.try_send(Event::Workspace);
        }
    });
    let runtime = Rc::new(Runtime {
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
        data,
        snippets: RefCell::new(None),
        snapshot: RefCell::new(Rc::default()),
        snippet_error: RefCell::new(None),
        events,
        _workspace: workspace,
        watch: RefCell::new(None),
        tap: RefCell::new(None),
        keywords: RefCell::new(KeywordBuffer::default()),
        shortcuts: RefCell::new(Vec::new()),
        capture: RefCell::new(None),
        target: RefCell::new(None),
        page: RefCell::new(None),
        browser: Cell::new(None),
        return_to: Cell::new(ReturnTo::Root),
        pending: RefCell::new(None),
        confirmation: RefCell::new(None),
        generation: Cell::new(0),
    });
    cx.set_global(Feature(runtime.clone()));
    let initial = runtime.clone();
    cx.defer(move |cx| {
        initial.open_snippets();
        initial.sync_listener(cx);
        initial.publish(cx);
    });
    cx.spawn(async move |cx| {
        while let Ok(event) = receiver.recv().await {
            cx.update(|cx| match event {
                Event::Reload => {
                    runtime.reload_snippets();
                    runtime.publish(cx);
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
                Event::Shortcut(id) => {
                    runtime.return_to.set(ReturnTo::External);
                    runtime.start_link(
                        id,
                        activation::LinkSource::Shortcut,
                        quicklinks::Handler::Configured,
                        cx,
                    );
                }
            });
        }
    })
    .detach();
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
        if runtime.pending.borrow().is_some() {
            runtime.cancel();
        }
    }
}

pub(super) fn command(id: &str, query: &str, cx: &mut App) {
    let Some(feature) = cx.try_global::<Feature>() else {
        return;
    };
    let runtime = feature.0.clone();
    if let Some(command) = Command::for_entry_id(id) {
        let request = match command {
            Command::CreateQuicklink => Request::Create(LibraryKind::Quicklinks),
            Command::SearchQuicklinks => Request::Browse(LibraryKind::Quicklinks),
            Command::ImportQuicklinks => Request::Import,
            Command::ExportQuicklinks => Request::Export,
            Command::SearchSnippets => Request::Browse(LibraryKind::Snippets),
            Command::CreateSnippet => Request::Create(LibraryKind::Snippets),
            _ => return,
        };
        (runtime.dispatch())(request, cx);
        return;
    }
    let item = {
        let library = runtime.library.read(cx);
        library
            .links
            .iter()
            .chain(&library.snippets)
            .find(|row| row.key() == id)
            .cloned()
    };
    let query = query.to_owned();
    if let Some(item) = item {
        cx.defer(move |cx| {
            runtime.return_to.set(ReturnTo::Root);
            match item {
                Item::Link(row) => runtime.start_link(
                    row.id,
                    activation::LinkSource::Root(query),
                    quicklinks::Handler::Configured,
                    cx,
                ),
                Item::Snippet(row) => runtime.start_snippet(row.id, ItemAction::Open, None, cx),
            }
        });
    }
}

impl Runtime {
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
                    .update(cx, |view, cx| view.set_text_items(Some(page), window, cx));
            })
            .is_ok()
    }

    fn hide(&self, cx: &mut App) {
        if let Some(island) = self.island() {
            crate::later_hide(&island, cx);
        }
    }

    fn leave(self: &Rc<Self>, cx: &mut App) {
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
                        .update(cx, |view, cx| view.set_text_items(None, window, cx))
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
        self.generation.set(self.generation.get().wrapping_add(1));
        self.pending.take();
        self.confirmation.take();
        self.keywords.borrow_mut().finish_prompt();
    }

    fn open_snippets(&self) {
        self.watch.take();
        self.snippets.take();
        if let Ok(preferences) = self.snippet_preferences.borrow().as_ref() {
            let folder = preferences.folder(&self.data);
            match snippets::Snippets::open(&folder) {
                Ok(library) => {
                    let events = self.events.clone();
                    match SnippetWatch::start(library.folder(), move |_| {
                        let _ = events.try_send(Event::Reload);
                    }) {
                        Ok(watch) => {
                            self.watch.replace(Some(watch));
                        }
                        Err(error) => {
                            self.snippet_error.replace(Some(error.to_string()));
                        }
                    }
                    self.snippets.replace(Some(library));
                }
                Err(error) => {
                    self.snippet_error.replace(Some(error.to_string()));
                }
            }
        }
        self.reload_snippets();
    }

    fn reload_snippets(&self) {
        let library = self.snippets.borrow();
        let snapshot = match library.as_ref().map(snippets::Snippets::list) {
            Some(Ok(snapshot)) => {
                let issues = snapshot
                    .issues
                    .iter()
                    .map(|issue| issue.error.to_string())
                    .collect::<Vec<_>>();
                self.snippet_error
                    .replace((!issues.is_empty()).then(|| issues.join("\n")));
                snapshot
            }
            Some(Err(error)) => {
                self.snippet_error.replace(Some(error.to_string()));
                snippets::Snapshot::default()
            }
            None => snippets::Snapshot::default(),
        };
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
        let snippets_error = snippets
            .as_ref()
            .err()
            .cloned()
            .or_else(|| self.snippet_error.borrow().clone());
        let snippet_rows = snippet_rows
            .into_iter()
            .map(Item::Snippet)
            .collect::<Vec<_>>();
        let mut applications = Vec::new();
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
                                let mut entry = entry(row, Kind::Quicklink);
                                entry.symbol = Some(link.icon().into());
                                entry
                                    .alternate_titles
                                    .extend(link.bindings.alias.iter().cloned());
                                entry
                                    .alternate_titles
                                    .extend(link.learned_terms(epoch()).iter().cloned());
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
                        .map(|row| entry(row, Kind::Snippet))
                        .collect(),
                );
                for command in LINKS {
                    palette.visibility.set_item_visible(
                        preferences.enabled && preferences.show_in_launcher,
                        command.id(),
                    );
                }
                for command in SNIPPETS {
                    palette.visibility.set_item_visible(
                        snippet_settings.enabled && snippet_settings.show_in_launcher,
                        command.id(),
                    );
                }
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
            };
            cx.notify();
        });
        self.sync_shortcuts();
    }

    fn sync_shortcuts(&self) {
        if self.capture.borrow().is_some() {
            return;
        }
        let bindings = self
            .links
            .borrow()
            .as_ref()
            .ok()
            .and_then(|library| library.shortcuts().ok())
            .unwrap_or_default();
        let mut registrations = self.shortcuts.borrow_mut();
        registrations.retain(|(id, shortcut, _)| {
            bindings
                .iter()
                .any(|binding| binding == &(id.clone(), *shortcut))
        });
        for (id, shortcut) in bindings {
            if registrations
                .iter()
                .any(|(registered, _, _)| id == *registered)
            {
                continue;
            }
            let events = self.events.clone();
            let pressed = id.clone();
            match ShortcutRegistration::register(shortcut, move || {
                let _ = events.try_send(Event::Shortcut(pressed.clone()));
            }) {
                Ok(registration) => registrations.push((id, shortcut, registration)),
                Err(error) => {
                    eprintln!("Islandcast could not register a quicklink shortcut: {error}")
                }
            }
        }
    }

    fn sync_listener(self: &Rc<Self>, cx: &mut App) -> bool {
        let enabled = self.snippets_enabled();
        let session = if session_active() && accessibility_granted() {
            ListenerState::Active
        } else {
            ListenerState::NeedsAccessibility
        };
        let state = self
            .tap
            .borrow()
            .as_ref()
            .map_or(TapState::Absent, KeywordTap::state);
        match listener_action(enabled, session, state).1 {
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
        }
    }
}

fn entry(item: &Item, kind: Kind) -> Entry {
    let mut entry = Entry::new(item.key(), item.name(), kind);
    entry.subtitle = item.detail().map(str::to_owned);
    entry
}

fn epoch() -> i64 {
    (now() * 1_000.0) as i64
}

// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/UI/ClipboardCoordinator.swift and
// Tinycast/Features/Clipboard/Service/{ClipboardManager,Paster}.swift.
// The Clipboard & Files commands from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
//
// Changed in the port: one owner holds the history and carries out what the History screen, the
// Settings pages, the shortcuts and the key tap ask for. The views hold no history of their own.

//! Clipboard history in the app: capture, the History screen, the commands, their shortcuts
//! and the two Settings pages.

mod taildrop;

pub(crate) use taildrop::place_notice;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext, AsyncApp, Entity, ForegroundExecutor,
    PathPromptOptions, Task, Window,
};
use islandcast::{images, now};
use islandcast_core::clipboard::{
    Action, Backlog, Board, CaptureEnvironment, Command, Content, CopyPath, CopyPathError,
    CopyText, CopyTextResult, Details, Entry, EntryId, FinderKeys, FinderRoute, Frame, History,
    HistoryAction, HistoryDelivery, HistoryEffect, HistoryError, HistoryTarget, ImageCapture,
    ImageKeyRoute, ImageSaveError, ImageSaves, LinkRules, MAX_TEXT_LENGTH, OcrQueue,
    PREVIEW_PIXELS, PasteSequence, PlainPaste, PlainPasteEffect, PlainPasteError, PlainPasteResult,
    ROW_PIXELS, RenameFront, SearchResults, Settings, Switch, TypeFilter, checkpoint_backlog,
    notice,
};
use islandcast_core::island::notice::{self as island_notice, Notice as IslandNotice, Stack};
use islandcast_core::launcher::command::{self, Command as LauncherCommand};
use islandcast_core::settings::tab::Tab;
use islandcast_mac::clipboard::{
    self as mac, CaptureEvent, ClipboardMutation, ClipboardPermission, CommandHotkeys,
    FinderImageRead, HistoryMonitor, KeyInput, KeyTap, MacBoard, MacPathReader, MacPlainPaste,
    PlainPasteMenu, Polling, Session,
};
use islandcast_mac::text_items::{ClipboardTransfer, on_clipboard_transfer};
use islandcast_mac::{KeyCapture, Panel, set_launcher_shortcut};
use islandcast_ui::clipboard::notice::{Notice, SIZE as NOTICE_SIZE, Tone};
use islandcast_ui::clipboard::{History as Screen, Inspection, Presented, Request, decode};
use islandcast_ui::settings::clipboard::{Change, Excluded, Kind, Page, Values, chord_of};

use super::{Island, data_folder, later_hide, panel_options};

/// How long a notice stays under the island.
const NOTICE_TIME: Duration = Duration::from_secs(2);
/// How long the launcher's focus takes to return to the application under it.
const FOCUS_RETURN: Duration = Duration::from_millis(80);
/// How long a file's preview may take to arrive.
const PREVIEW_WAIT: Duration = Duration::from_secs(10);

thread_local! {
    /// The Settings pages, built with the Settings window before the feature is set up.
    static PAGES: RefCell<Option<[Entity<Page>; 2]>> = const { RefCell::new(None) };
    static CLIPBOARD: RefCell<Option<Rc<Clipboard>>> = const { RefCell::new(None) };
}

fn now_ms() -> i64 {
    (now() * 1_000.0) as i64
}

/// A lowercase reason as a sentence.
fn sentence(reason: &str) -> String {
    let mut characters = reason.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// The panel a notice is shown in, and the view in it.
struct NoticePanel {
    panel: Panel,
    window: AnyWindowHandle,
    view: Entity<Notice>,
}

/// Which plain-text paste step to take.
#[derive(Clone, Copy)]
enum PlainStep {
    Run,
    Advance,
}

/// What a picture is for.
#[derive(Clone, Copy)]
enum Picture {
    Row,
    Preview,
}

/// The history, its screen and everything that feeds or uses it.
struct Clipboard {
    island: Rc<Island>,
    history: RefCell<History>,
    environment: CaptureEnvironment,
    screen: Entity<Screen>,
    file_preview_task: RefCell<Option<(EntryId, Task<()>)>>,
    indexed_search: RefCell<Option<(String, TypeFilter, Task<()>)>>,
    clearing: Cell<bool>,
    pages: [Entity<Page>; 2],
    notice: Option<NoticePanel>,
    taildrop: RefCell<taildrop::Taildrop>,
    /// Which of the Clipboard and Taildrop notices are up, and so which one shows.
    notices: RefCell<Stack>,
    monitor: RefCell<Option<HistoryMonitor>>,
    hotkeys: RefCell<Option<CommandHotkeys>>,
    /// The commands whose shortcut macOS did not take.
    refused: RefCell<BTreeSet<Command>>,
    /// Hears the keys while a recorder is recording.
    capture: RefCell<Option<KeyCapture>>,
    tap: RefCell<Option<KeyTap>>,
    finder: RefCell<FinderKeys>,
    finder_task: RefCell<Option<Task<()>>>,
    saves: RefCell<ImageSaves>,
    plain: RefCell<PlainPaste>,
    sequence: RefCell<Option<PasteSequence>>,
    sequence_capture: Cell<Option<i64>>,
    plain_menu: RefCell<PlainPasteMenu>,
    copy_path: RefCell<CopyPath>,
    copy_text: RefCell<CopyText>,
    /// Set to stop the Copy Text recognition in flight when a newer one replaces it.
    copy_text_stop: RefCell<Arc<AtomicBool>>,
    ocr: RefCell<OcrQueue>,
    /// What the Excluded Applications list shows for each bundle identifier.
    applications: RefCell<HashMap<String, Excluded>>,
    /// The application a paste from the History screen goes into.
    target: Cell<HistoryTarget>,
    /// The History screen was summoned by its shortcut, so Escape puts the launcher away.
    summoned: Cell<bool>,
    last_version: Cell<i64>,
    /// A privacy purge's checkpoint still to be retried, with the retries that failed so far.
    secret_checkpoint: Cell<Option<u32>>,
    /// A switch is on that needs Accessibility access the app does not have yet.
    awaits_trust: Cell<bool>,
    /// Advances when work on another thread is no longer wanted.
    epoch: Arc<AtomicU64>,
    started: Instant,
    app: AsyncApp,
    executor: ForegroundExecutor,
}

/// The two Settings pages, for the Settings window to show.
pub(crate) fn panes(window: &mut Window, cx: &mut App) -> [(Tab, AnyView); 2] {
    let mut page = |kind| cx.new(|cx| Page::new(kind, Values::default(), images(), window, cx));
    let pages = [page(Kind::History), page(Kind::Files)];
    let archive_settings = super::archives::section(window, cx);
    pages[1].update(cx, |page, _| page.attach_archives(archive_settings));
    let panes = [
        (Tab::Clipboard, pages[0].clone().into()),
        (Tab::ClipboardFiles, pages[1].clone().into()),
    ];
    PAGES.with(|slot| slot.replace(Some(pages)));
    panes
}

/// Opens the history and starts everything the feature runs: capture, the History screen, the
/// shortcuts, the key tap and the Settings pages.
pub(crate) fn setup(island: &Rc<Island>, cx: &mut App) {
    let (Some(pages), Some(folder)) = (PAGES.with(|slot| slot.take()), data_folder()) else {
        return;
    };
    let mut history = match History::open(&folder.join("Clipboard"), now_ms()) {
        Ok(history) => history,
        Err(error) => {
            eprintln!("Islandcast could not open clipboard history: {error}");
            return;
        }
    };
    history.defer_command_images(queue_capture);
    let screen = island.window.update(cx, |_, window, cx| {
        cx.new(|cx| Screen::new(images(), mac::file_kind, window, cx))
    });
    let Ok(screen) = screen else { return };
    let clipboard = Rc::new(Clipboard {
        island: island.clone(),
        history: RefCell::new(history),
        environment: mac::capture_environment(),
        screen: screen.clone(),
        file_preview_task: RefCell::default(),
        indexed_search: RefCell::default(),
        clearing: Cell::new(false),
        pages,
        notice: open_notice(cx),
        taildrop: RefCell::default(),
        notices: RefCell::default(),
        monitor: RefCell::new(None),
        hotkeys: RefCell::new(None),
        refused: RefCell::new(BTreeSet::new()),
        capture: RefCell::new(None),
        tap: RefCell::new(None),
        finder: RefCell::new(FinderKeys::default()),
        finder_task: RefCell::default(),
        saves: RefCell::new(ImageSaves::default()),
        plain: RefCell::new(PlainPaste::default()),
        sequence: RefCell::new(None),
        sequence_capture: Cell::new(None),
        plain_menu: RefCell::new(PlainPasteMenu::default()),
        copy_path: RefCell::new(CopyPath::default()),
        copy_text: RefCell::new(CopyText::default()),
        copy_text_stop: RefCell::default(),
        ocr: RefCell::new(OcrQueue::default()),
        applications: RefCell::new(HashMap::new()),
        target: Cell::new(HistoryTarget::Session),
        summoned: Cell::new(false),
        secret_checkpoint: Cell::new(None),
        last_version: Cell::new(-1),
        awaits_trust: Cell::new(false),
        epoch: Arc::new(AtomicU64::new(0)),
        started: Instant::now(),
        app: cx.to_async(),
        executor: cx.foreground_executor().clone(),
    });

    cx.subscribe(&screen, {
        let clipboard = clipboard.clone();
        // In a task of its own, as the app does for every view: a request may reach into a
        // window that is still being updated when it is emitted.
        move |_, request: &Request, _| {
            let request = request.clone();
            clipboard.later(move |clipboard, cx| clipboard.handle(request, cx));
        }
    })
    .detach();
    cx.observe(&screen, {
        let clipboard = Rc::downgrade(&clipboard);
        move |screen, cx| {
            let Some(clipboard) = clipboard.upgrade() else {
                return;
            };
            let screen = screen.read(cx);
            if !screen.is_shown() {
                clipboard.indexed_search.take();
            }
            if clipboard
                .file_preview_task
                .borrow()
                .as_ref()
                .is_some_and(|(id, _)| !screen.is_shown() || screen.selected() != Some(*id))
            {
                clipboard.file_preview_task.take();
            }
        }
    })
    .detach();
    for page in &clipboard.pages {
        cx.subscribe(page, {
            let clipboard = clipboard.clone();
            move |_, change: &Change, _| {
                let change = change.clone();
                clipboard.later(move |clipboard, cx| clipboard.apply(change, cx));
            }
        })
        .detach();
    }
    // The launcher shows its own list again on every summon and when the screen is closed or
    // another feature's screen takes its place.
    cx.observe(&island.view, {
        let screen = screen.clone();
        move |launcher, cx| {
            if !launcher.read(cx).shows_page(screen.entity_id()) && screen.read(cx).is_shown() {
                screen.update(cx, |screen, cx| screen.dismiss(cx));
            }
        }
    })
    .detach();
    // The launcher put away: the screen lets go of what it held until it is opened again.
    cx.observe(&island.morph, {
        let screen = screen.clone();
        move |morph, cx| {
            if !morph.read(cx).is_shown() && screen.read(cx).is_shown() {
                screen.update(cx, |screen, cx| screen.dismiss(cx));
            }
        }
    })
    .detach();

    cx.subscribe(&island.settings.view, {
        let pages = clipboard.pages.clone();
        move |_, _: &islandcast_ui::settings::EndRecording, cx| {
            for page in &pages {
                page.update(cx, |page, cx| page.stop_recording(cx));
            }
        }
    })
    .detach();

    let weak = Rc::downgrade(&clipboard);
    let backlog = Rc::downgrade(&clipboard);
    let monitor = HistoryMonitor::install(
        Session::Active,
        move |event| {
            if let Some(clipboard) = weak.upgrade() {
                clipboard.captured(event);
            }
        },
        move || {
            backlog
                .upgrade()
                .map_or(Backlog::Clear, |clipboard| clipboard.backlog())
        },
    );
    clipboard.monitor.replace(monitor);
    let weak = Rc::downgrade(&clipboard);
    let hotkeys = CommandHotkeys::install(move |command| {
        if let Some(clipboard) = weak.upgrade() {
            clipboard.later(move |clipboard, cx| clipboard.run(command, Origin::Shortcut, cx));
        }
    });
    clipboard.hotkeys.replace(hotkeys);
    cx.on_app_quit({
        let weak = Rc::downgrade(&clipboard);
        move |_| {
            let pending = weak.upgrade().and_then(|clipboard| {
                let mut taildrop = clipboard.taildrop.borrow_mut();
                taildrop.stop();
                taildrop.pending_send()
            });
            async move {
                if let Some(pending) = pending {
                    let _ = pending.recv().await;
                }
            }
        }
    })
    .detach();
    clipboard.settle(cx);
    CLIPBOARD.with(|slot| slot.replace(Some(clipboard)));
    on_clipboard_transfer(track_transfer);
}

fn track_transfer(event: ClipboardTransfer) {
    let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) else {
        return;
    };
    let Some(mut board) = MacBoard::main_thread() else {
        return;
    };
    let mut history = clipboard.history.borrow_mut();
    match event {
        ClipboardTransfer::Prepare => {
            match history.poll(&mut board, &clipboard.environment, now_ms()) {
                Ok(Some(image)) => {
                    clipboard.later(move |clipboard, cx| clipboard.capture_image(image, cx))
                }
                Ok(None) => {}
                Err(error) => eprintln!(
                    "Islandcast could not record a copy before borrowing the clipboard: {error}"
                ),
            }
        }
        ClipboardTransfer::Begin => history.capture().begin_borrow(),
        ClipboardTransfer::End(version) => {
            history.capture().end_borrow(&board, version);
            // The timer might have observed a newer user copy while capture was paused.
            clipboard.last_version.set(
                version
                    .filter(|version| *version == board.version())
                    .unwrap_or(-1),
            );
        }
    }
}

/// Runs one of the feature's launcher commands.
pub(crate) fn run(command: LauncherCommand) {
    let command = match command {
        LauncherCommand::ClipboardHistory => Command::History,
        LauncherCommand::PasteSequentially => Command::PasteSequentially,
        LauncherCommand::PastePlainText => Command::PastePlainText,
        LauncherCommand::CopyPath => Command::CopyPath,
        LauncherCommand::RenameInFinder => Command::RenameInFinder,
        _ => return,
    };
    if let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) {
        clipboard.later(move |clipboard, cx| clipboard.run(command, Origin::Launcher, cx));
    }
}

/// Gives back the pages SQLite cached for History while the launcher was open.
pub(crate) fn shrink_memory() {
    CLIPBOARD.with_borrow(|slot| {
        if let Some(history) = slot
            .as_ref()
            .and_then(|clipboard| clipboard.history.try_borrow().ok())
        {
            history.shrink_memory();
        }
    });
}

pub(crate) fn run_taildrop(id: &str, cx: &mut App) {
    if let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) {
        clipboard.run_taildrop(id, Origin::Launcher, cx);
    }
}

/// The copied-link rules, so `Clean URL` keeps what Clean Copied Links keeps.
pub(crate) fn link_rules() -> LinkRules {
    CLIPBOARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|clipboard| clipboard.history.borrow().settings().links.clone())
            .unwrap_or_default()
    })
}

/// Supplies the active clipboard history to text-item placeholders.
pub(crate) fn recent_text_for_expansion() -> Vec<String> {
    CLIPBOARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|clipboard| clipboard.history.borrow().recent_text_for_expansion().ok())
            .unwrap_or_default()
    })
}

fn open_notice(cx: &mut App) -> Option<NoticePanel> {
    let (width, height) = (f64::from(NOTICE_SIZE.0), f64::from(NOTICE_SIZE.1));
    let mut view = None;
    let window = cx
        .open_window(panel_options(width, height), |_, cx| {
            let notice = cx.new(|_| Notice::new(images()));
            view = Some(notice.clone());
            notice
        })
        .ok()?;
    let panel = window
        .update(cx, |_, window, _| Panel::adopt_pill(window))
        .ok()??;
    Some(NoticePanel {
        panel,
        window: window.into(),
        view: view?,
    })
}

/// Where a command was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// A launcher row: the launcher is open and holds the keyboard.
    Launcher,
    Shortcut,
}

impl Clipboard {
    /// Runs `act` in a task of its own: AppKit's callbacks arrive outside gpui's updates.
    fn later(self: &Rc<Self>, act: impl FnOnce(&Rc<Self>, &mut App) + 'static) {
        let (clipboard, app) = (self.clone(), self.app.clone());
        self.executor
            .spawn(async move { app.update(|cx| act(&clipboard, cx)) })
            .detach();
    }

    /// Runs `work` off the main thread and `then` with its result back on it.
    fn offload<R: Send + 'static>(
        self: &Rc<Self>,
        cx: &mut App,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&Rc<Self>, R, &mut App) + 'static,
    ) {
        let clipboard = self.clone();
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |cx| {
            let result = task.await;
            cx.update(|cx| then(&clipboard, result, cx));
        })
        .detach();
    }

    /// Milliseconds on a clock that never steps back, for the plain-text paste's timing.
    fn elapsed(&self) -> i64 {
        i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    fn settings(&self) -> Settings {
        self.history.borrow().settings().clone()
    }

    fn is_on(&self, switch: Switch) -> bool {
        self.history.borrow().settings().switches.contains(&switch)
    }

    /// Shows a line under the island, or under the launcher while that is open, for two
    /// seconds.
    fn notify(&self, message: impl Into<String>, tone: Tone, cx: &mut App) {
        let Some(notice) = &self.notice else {
            return;
        };
        let message = message.into();
        let shown = notice.window.update(cx, |_, _, cx| {
            notice
                .view
                .update(cx, |view, cx| view.show(message, tone, cx));
        });
        if shown.is_err() {
            return;
        }
        let now = self.notice_clock(cx);
        self.notices
            .borrow_mut()
            .post(IslandNotice::Clipboard, Some(NOTICE_TIME), now);
        self.place_notices(cx);
        let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) else {
            return;
        };
        cx.spawn(async move |cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            cx.update(|cx| {
                let now = clipboard.notice_clock(cx);
                clipboard.notices.borrow_mut().expire(now);
                clipboard.place_notices(cx);
            });
        })
        .detach();
    }

    /// The notices' clock: virtual in tests, as gpui's executor keeps it.
    fn notice_clock(&self, cx: &App) -> Duration {
        cx.background_executor()
            .now()
            .saturating_duration_since(self.started)
    }

    /// Puts the Clipboard and Taildrop notices where they belong now: under the launcher at its
    /// current height while it is open, and only the newest one up.
    fn place_notices(&self, cx: &impl AppContext) {
        let pill = Island::resting_frame();
        let launcher = pill
            .filter(|_| self.island.launcher.is_visible())
            .map(|pill| self.island.launcher_frame(pill, cx));
        let shown = self.notices.borrow().shown();
        if let Some(notice) = &self.notice {
            let (width, height) = (f64::from(NOTICE_SIZE.0), f64::from(NOTICE_SIZE.1));
            let settings = self.island.settings.native.visible_frame();
            let frame = island_notice::anchor(pill, launcher, settings)
                .filter(|_| shown == Some(IslandNotice::Clipboard))
                .map(|anchor| island_notice::under(anchor, width, height));
            notice.panel.place(frame);
        }
        self.taildrop.borrow().place(
            &self.island,
            pill,
            launcher,
            shown == Some(IslandNotice::Taildrop),
        );
    }

    fn report(&self, error: &HistoryError, cx: &mut App) {
        let message = match error {
            HistoryError::TooLong(_) => notice::too_long(MAX_TEXT_LENGTH),
            other => sentence(&other.to_string()),
        };
        self.notify(message, Tone::Danger, cx);
    }

    /// Puts the launcher away at once, so the keys that follow reach the application under it.
    fn hide_now(&self, cx: &mut App) {
        let island = self.island.clone();
        let _ = island.window.update(cx, |_, _, cx| {
            island.morph.update(cx, |morph, cx| morph.close_now(cx));
        });
        island.launcher.place(None);
        cx.spawn(async move |cx| Island::finish_hide(&island, cx))
            .detach();
    }

    fn launcher_is_open(&self, cx: &mut App) -> bool {
        let island = &self.island;
        island
            .window
            .update(cx, |_, _, cx| island.morph.read(cx).is_opening_or_open())
            .unwrap_or(false)
    }

    fn screen_is_open(&self, cx: &mut App) -> bool {
        self.launcher_is_open(cx)
            && self
                .island
                .view
                .read(cx)
                .shows_page(self.screen.entity_id())
    }
}

/// Settings: what is stored, and everything that follows from it.
impl Clipboard {
    /// What the Excluded Applications list shows: the launcher's own name and place for an
    /// application it lists, else what the system says about the bundle.
    fn excluded(&self, settings: &Settings, cx: &App) -> Vec<Excluded> {
        let mut known = self.applications.borrow_mut();
        let index = &self.island.view.read(cx).palette().index;
        settings
            .excluded_apps
            .iter()
            .map(|bundle_id| {
                known
                    .entry(bundle_id.clone())
                    .or_insert_with(|| {
                        let listed = index
                            .entries()
                            .iter()
                            .find(|entry| entry.bundle_id.as_deref() == Some(bundle_id.as_str()));
                        let (name, path) = match listed {
                            Some(entry) => (entry.name.clone(), Some(entry.id.clone())),
                            None => {
                                let name = mac::application_info(bundle_id)
                                    .map_or_else(|| bundle_id.clone(), |info| info.name);
                                (name.trim_end_matches(".app").to_owned(), None)
                            }
                        };
                        Excluded {
                            bundle_id: bundle_id.clone(),
                            name,
                            path,
                        }
                    })
                    .clone()
            })
            .collect()
    }

    /// Makes capture, the shortcuts, the key tap, the launcher's rows and the Settings pages
    /// agree with the stored settings.
    fn settle(self: &Rc<Self>, cx: &mut App) {
        let settings = self.settings();
        if let Some(monitor) = &*self.monitor.borrow() {
            monitor.set_enabled(if settings.history_enabled {
                Polling::Enabled
            } else {
                Polling::Disabled
            });
        }
        if !(settings.history_enabled && settings.index_text) {
            self.ocr.borrow_mut().cancel();
        }
        // A recording keeps the shortcuts out of macOS until it stops.
        if self.capture.borrow().is_none() {
            self.register_shortcuts(&settings);
        }
        let is_trusted = mac::accessibility_granted();
        self.install_tap(&settings);
        self.awaits_trust.set(
            !is_trusted
                && settings
                    .switches
                    .iter()
                    .any(|switch| switch.needs_accessibility()),
        );
        self.island.view.update(cx, |launcher, cx| {
            let palette = launcher.palette_mut();
            let owned = |id: &str| Command::ALL.iter().any(|command| command.id() == id);
            let available = command::entries().into_iter().filter(|entry| {
                Command::ALL
                    .into_iter()
                    .any(|command| command.id() == entry.id && settings.command_enabled(command))
            });
            palette.index.replace_commands(owned, available);
            for command in Command::ALL {
                palette
                    .visibility
                    .set_item_visible(settings.command_visible(command), command.id());
                let alias = settings
                    .commands
                    .get(&command)
                    .map_or("", |command| command.alias.as_str());
                palette.aliases.set_alias(alias, command.id());
            }
            palette.replace_hotkey_caps(
                owned,
                Command::ALL.into_iter().filter_map(|command| {
                    let shortcut = settings.shortcut(command)?;
                    Some((command.id().to_owned(), chord_of(shortcut).keycaps()))
                }),
            );
            cx.notify();
        });
        self.settle_taildrop(&settings.taildrop, cx);
        let values = Values {
            excluded: self.excluded(&settings, cx),
            settings,
            refused: self.refused.borrow().clone(),
            is_trusted,
            storage: self.history.borrow().storage(),
        };
        let _ = self.island.settings.window.update(cx, |_, window, cx| {
            for page in &self.pages {
                let values = values.clone();
                page.update(cx, |page, cx| page.set_values(values, window, cx));
            }
        });
    }

    fn register_shortcuts(&self, settings: &Settings) {
        let mut hotkeys = self.hotkeys.borrow_mut();
        let Some(hotkeys) = hotkeys.as_mut() else {
            return;
        };
        let mut refused = BTreeSet::new();
        for command in Command::ALL {
            let shortcut = settings
                .shortcut(command)
                .filter(|_| settings.command_enabled(command));
            if !hotkeys.set(command, shortcut) {
                refused.insert(command);
            }
        }
        self.refused.replace(refused);
    }

    /// Installs or removes the tap that hears ⌘X and ⌘V in Finder.
    fn install_tap(self: &Rc<Self>, settings: &Settings) {
        let cuts = settings.switches.contains(&Switch::FinderCutPaste);
        let pastes_images = settings.switches.contains(&Switch::FinderPasteImage);
        if !cuts {
            self.finder.borrow_mut().forget();
        }
        if !pastes_images {
            self.saves.borrow_mut().cancel();
        }
        if !(cuts || pastes_images) {
            if self.tap.take().is_some() {
                self.finder.borrow_mut().reset();
            }
            return;
        }
        if self.tap.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let tap = KeyTap::install(move |input| {
            weak.upgrade()
                .is_some_and(|clipboard| clipboard.finder_key(input))
        });
        self.tap.replace(tap);
    }

    /// Stores changed settings and applies them.
    fn store(self: &Rc<Self>, cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings();
        change(&mut settings);
        let stored = self.history.borrow_mut().set_settings(settings, now_ms());
        if let Err(error) = stored {
            self.report(&error, cx);
        }
        self.settle(cx);
        if self.screen_is_open(cx) {
            if self.settings().history_enabled {
                self.refresh(cx);
            } else {
                // History switched off: its screen has nothing left to show.
                self.close_screen(cx);
            }
        }
    }

    /// Carries out a change asked for on a Settings page.
    fn apply(self: &Rc<Self>, change: Change, cx: &mut App) {
        match change {
            Change::HistoryEnabled(enabled) => {
                self.store(cx, |settings| settings.history_enabled = enabled);
            }
            Change::Retention(retention) => {
                self.store(cx, |settings| settings.retention = retention)
            }
            Change::IndexText(indexed) => self.store(cx, |settings| settings.index_text = indexed),
            Change::DefaultAction(action) => {
                self.store(cx, |settings| settings.default_action = action);
            }
            Change::Include(bundle_id) => self.store(cx, |settings| {
                settings.excluded_apps.remove(&bundle_id);
            }),
            Change::Exclude => self.exclude(cx),
            Change::Clear => self.clear_history(cx),
            Change::Switch(switch, is_on) => {
                if is_on && switch.needs_accessibility() {
                    // The system asks once; the page then offers its own way to the setting.
                    mac::request_accessibility();
                }
                self.store(cx, |settings| {
                    if is_on {
                        settings.switches.insert(switch);
                    } else {
                        settings.switches.remove(&switch);
                    }
                });
                // Copy Path switched off mid-way writes nothing; Paste Plain Text stops at its
                // next step.
                if switch == Switch::CopyPath && !is_on {
                    self.copy_path.borrow_mut().cancel();
                }
            }
            Change::Links(links) => self.store(cx, |settings| settings.links = links),
            Change::GrantAccess => {
                mac::open_permission_settings(ClipboardPermission::Accessibility);
            }
            Change::Alias(command, alias) => self.store(cx, |settings| {
                settings.commands.entry(command).or_default().alias = alias;
            }),
            Change::Shortcut(command, shortcut) => self.store(cx, |settings| {
                settings.commands.entry(command).or_default().shortcut = shortcut;
            }),
            Change::ShowInLauncher(command, shown) => self.store(cx, |settings| {
                settings
                    .commands
                    .entry(command)
                    .or_default()
                    .show_in_launcher = shown;
            }),
            Change::TaildropEnabled(enabled) => self.store(cx, |settings| {
                settings.taildrop.enabled = enabled;
            }),
            Change::TaildropAlias(id, alias) => self.store(cx, |settings| {
                settings
                    .taildrop
                    .commands
                    .entry(id.to_string())
                    .or_default()
                    .alias = alias;
            }),
            Change::TaildropShortcut(id, shortcut) => self.store(cx, |settings| {
                settings
                    .taildrop
                    .commands
                    .entry(id.to_string())
                    .or_default()
                    .shortcut = shortcut;
            }),
            Change::TaildropVisibility(id, shown) => self.store(cx, |settings| {
                settings
                    .taildrop
                    .commands
                    .entry(id.to_string())
                    .or_default()
                    .show_in_launcher = shown;
            }),
            Change::Recording(true) => self.record(),
            Change::Recording(false) => {
                self.capture.take();
                self.island.register_shortcut();
                self.settle(cx);
            }
        }
    }

    /// Keeps every chord in force out of macOS, so it reaches the recorder instead.
    fn record(self: &Rc<Self>) {
        let _ = set_launcher_shortcut(None);
        self.taildrop.borrow_mut().pause_hotkeys();
        if let Some(hotkeys) = self.hotkeys.borrow_mut().as_mut() {
            for command in Command::ALL {
                hotkeys.set(command, None);
            }
        }
        let weak = Rc::downgrade(self);
        let capture = KeyCapture::start(move |chord| {
            if let Some(clipboard) = weak.upgrade() {
                // In a task of its own: the monitor runs inside AppKit's event dispatch.
                clipboard.later(move |clipboard, cx| {
                    for page in &clipboard.pages {
                        page.update(cx, |page, cx| page.key_pressed(chord, cx));
                    }
                });
            }
            // While it records, the recorder takes every key.
            true
        });
        self.capture.replace(capture);
    }

    /// Asks for applications and stops recording copies from them.
    fn exclude(self: &Rc<Self>, cx: &mut App) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        let clipboard = self.clone();
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let chosen: Vec<_> = paths
                .iter()
                .filter_map(|path| mac::application_at(path))
                .collect();
            cx.update(|cx| {
                clipboard.store(cx, |settings| {
                    for application in &chosen {
                        settings.excluded_apps.insert(application.bundle_id.clone());
                    }
                });
            });
        })
        .detach();
    }
}

pub(crate) fn begin_secret_prompt() {
    CLIPBOARD.with_borrow(|slot| {
        if let Some(clipboard) = slot {
            clipboard.history.borrow_mut().begin_secret_prompt();
        }
    });
}

pub(crate) fn end_secret_prompt(secret: Option<&str>, cx: &mut App) {
    CLIPBOARD.with_borrow(|slot| {
        let (Some(clipboard), Some(board)) = (slot.as_ref(), MacBoard::main_thread()) else {
            return;
        };
        clipboard.last_version.set(board.version());
        match clipboard
            .history
            .borrow_mut()
            .end_secret_prompt(&board, secret)
        {
            Ok(truncated) => clipboard.secret_checkpoint.set((!truncated).then_some(0)),
            Err(HistoryError::SecretKept) => {
                clipboard.notify(notice::SECRET_KEPT, Tone::Danger, cx);
            }
            Err(_) => clipboard.secret_checkpoint.set(Some(0)),
        }
        if clipboard.screen_is_open(cx) {
            clipboard.refresh(cx);
        }
    });
}

pub(crate) fn launcher_opened(cx: &mut App) {
    if let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone())
        && let Some(monitor) = &*clipboard.monitor.borrow()
    {
        monitor.launcher_opened();
    }
    taildrop::launcher_opened(cx);
}

fn queue_capture(image: ImageCapture) {
    CLIPBOARD.with_borrow(|slot| {
        if let Some(clipboard) = slot {
            clipboard.later(move |clipboard, cx| clipboard.capture_image(image, cx));
        }
    });
}

/// Capture: what the monitor finds on the clipboard.
impl Clipboard {
    fn captured(self: &Rc<Self>, event: CaptureEvent) {
        let Some(board) = MacBoard::main_thread() else {
            return;
        };
        match event {
            CaptureEvent::Baseline => {
                self.last_version.set(board.version());
                self.history.borrow_mut().capture().start(&board);
            }
            CaptureEvent::Stop => self.history.borrow_mut().capture().stop(),
            CaptureEvent::Suspend => self.history.borrow_mut().capture().suspend(),
            CaptureEvent::Resume | CaptureEvent::Poll => {
                if let Some(failures) = self.secret_checkpoint.get() {
                    let done = self
                        .history
                        .borrow()
                        .retry_secret_checkpoint()
                        .is_ok_and(|done| done);
                    self.secret_checkpoint
                        .set((!done).then(|| failures.saturating_add(1)));
                }
                let version = board.version();
                let previous = self.last_version.replace(version);
                let changed = if event == CaptureEvent::Resume {
                    self.history.borrow_mut().capture().resume() != Some(version)
                } else {
                    previous != version
                };
                let reads = self.has_ocr_work();
                let trusted = self.awaits_trust.get() && mac::accessibility_granted();
                if changed || reads || trusted {
                    self.later(move |clipboard, cx| {
                        if trusted {
                            clipboard.settle(cx);
                        }
                        if changed {
                            clipboard.poll(cx);
                        }
                        if clipboard.has_ocr_work() {
                            clipboard.recognize(cx);
                        }
                    });
                }
            }
        }
    }

    /// Work that needs the History timer even while nobody is at the Mac: a privacy purge that
    /// must be retried, or text recognition with copies left to read.
    fn backlog(&self) -> Backlog {
        let checkpoint = self
            .secret_checkpoint
            .get()
            .map_or(Backlog::Clear, checkpoint_backlog);
        if checkpoint == Backlog::Pending || self.has_ocr_work() {
            Backlog::Pending
        } else {
            Backlog::Clear
        }
    }

    /// Whether text recognition has copies left to read; off, it never has.
    fn has_ocr_work(&self) -> bool {
        match (self.history.try_borrow(), self.ocr.try_borrow()) {
            (Ok(history), Ok(ocr)) => ocr.has_work(&history),
            // A borrow held elsewhere means work is under way.
            _ => true,
        }
    }

    /// Saves a new copy. An image is encoded off the main thread first.
    fn poll(self: &Rc<Self>, cx: &mut App) {
        let Some(mut board) = MacBoard::main_thread() else {
            return;
        };
        let polled = self
            .history
            .borrow_mut()
            .poll(&mut board, &self.environment, now_ms());
        match polled {
            Ok(Some(image)) => self.capture_image(image, cx),
            Ok(None) => {
                if self.screen_is_open(cx) {
                    self.refresh(cx);
                }
            }
            Err(error) => eprintln!("Islandcast could not record a copy: {error}"),
        }
    }

    fn capture_image(self: &Rc<Self>, image: ImageCapture, cx: &mut App) {
        self.stage_capture(image, cx, |_, result, _| {
            if let Err(error) = result {
                eprintln!("Islandcast could not record an image: {error}");
            }
        });
    }

    fn stage_capture(
        self: &Rc<Self>,
        mut image: ImageCapture,
        cx: &mut App,
        then: impl FnOnce(&Rc<Self>, Result<Option<EntryId>, HistoryError>, &mut App) + 'static,
    ) {
        let stager = self.history.borrow().image_stager();
        let stager = match stager {
            Ok(stager) => stager,
            Err(error) => {
                then(self, Err(error), cx);
                return;
            }
        };
        let (format, bytes) = (image.format, std::mem::take(&mut image.bytes));
        self.offload(
            cx,
            move || mac::encode_capture(format, bytes).map(|png| stager.stage_image(&png)),
            move |clipboard, staged, cx| {
                let saved = staged.transpose().and_then(|staged| {
                    let Some(staged) = staged else {
                        return Ok(None);
                    };

                    clipboard
                        .history
                        .borrow_mut()
                        .commit_staged_image(image, staged, now_ms())
                });
                if matches!(saved, Ok(Some(_))) && clipboard.screen_is_open(cx) {
                    clipboard.refresh(cx);
                }
                then(clipboard, saved, cx);
            },
        );
    }

    /// Reads the text of the next image or PDF while the Mac is idle.
    fn recognize(self: &Rc<Self>, cx: &mut App) {
        let job = {
            let history = self.history.borrow();
            self.ocr
                .borrow_mut()
                .next(&history, now_ms(), mac::idle_duration(), mac::file_kind)
        };
        let Ok(Some(job)) = job else { return };
        let (source, deadline) = (job.source.clone(), job.deadline);
        self.offload(
            cx,
            move || mac::recognize(&source, || now_ms() < deadline),
            move |clipboard, result, cx| {
                let finished = {
                    let mut history = clipboard.history.borrow_mut();
                    clipboard
                        .ocr
                        .borrow_mut()
                        .finish(&mut history, job, result, now_ms())
                };
                if let Err(error) = finished {
                    eprintln!("Islandcast could not save recognized text: {error}");
                    return;
                }
                // Newly read text can make an image match the search on screen.
                let screen = clipboard.screen.read(cx);
                if screen.is_shown() && !screen.query(cx).trim().is_empty() {
                    clipboard.refresh(cx);
                }
            },
        );
    }
}

/// The History screen: what it asks for and what the history answers.
impl Clipboard {
    /// Shows the History screen in the launcher's window.
    fn open_screen(self: &Rc<Self>, summoned: bool, cx: &mut App) {
        let settings = self.settings();
        if !settings.history_enabled {
            return;
        }
        // A key-only copy made while History rests reaches no input watcher without
        // Accessibility, so read the clipboard before listing it.
        self.poll(cx);
        // The launcher's panel never becomes the active application, so the one in front is
        // still the one the user was in.
        let front = mac::front_app().filter(|app| u32::try_from(app.pid) != Ok(std::process::id()));
        self.target.set(
            front
                .as_ref()
                .map_or(HistoryTarget::Session, |app| HistoryTarget::App(app.pid)),
        );
        self.summoned.set(summoned);
        let presented = Presented {
            default_action: settings.default_action,
            target: front.and_then(|app| mac::application_name(app.pid)),
        };
        let island = &self.island;
        let _ = island.window.update(cx, |_, window, cx| {
            self.screen
                .update(cx, |screen, cx| screen.present(presented, window, cx));
            let page: AnyView = self.screen.clone().into();
            island
                .view
                .update(cx, |launcher, cx| launcher.show_page(page, cx));
        });
    }

    fn close_screen(&self, cx: &mut App) {
        if self.summoned.get() {
            later_hide(&self.island, cx);
            return;
        }
        let island = &self.island;
        let _ = island.window.update(cx, |_, window, cx| {
            island
                .view
                .update(cx, |launcher, cx| launcher.close_page(window, cx));
        });
    }

    fn search(self: &Rc<Self>, query: &str, filter: TypeFilter, cx: &mut App) {
        let screen = self.screen.read(cx);
        if !screen.is_shown() || screen.query(cx) != query || screen.filter() != filter {
            return;
        }
        self.indexed_search.take();
        let indexed = self.history.borrow().indexed_search(query, filter);
        if let Ok(Some(indexed)) = indexed {
            let task = cx.background_spawn(async move { indexed.run() });
            let clipboard = Rc::downgrade(self);
            let query = query.to_owned();
            let requested = query.clone();
            let task = cx.spawn(async move |cx| {
                let results = task.await;
                cx.update(|cx| {
                    let Some(clipboard) = clipboard.upgrade() else {
                        return;
                    };
                    clipboard.indexed_search.take();
                    let screen = clipboard.screen.read(cx);
                    if !screen.is_shown() || screen.query(cx) != query || screen.filter() != filter
                    {
                        return;
                    }
                    let results = results.unwrap_or_else(|_| {
                        clipboard
                            .history
                            .borrow()
                            .search_ordinary(&query, filter)
                            .unwrap_or_default()
                    });
                    clipboard.show_results(results, cx);
                });
            });
            self.indexed_search.replace(Some((requested, filter, task)));
        } else {
            let results = self
                .history
                .borrow()
                .search_ordinary(query, filter)
                .unwrap_or_default();
            self.show_results(results, cx);
        }
    }

    fn show_results(&self, results: SearchResults, cx: &mut App) {
        let calendar = mac::calendar(now_ms());
        self.screen.update(cx, |screen, cx| {
            screen.set_results(results.entries, results.landing, calendar, cx);
        });
    }

    /// Runs the screen's own search again, after the history changed under it.
    fn refresh(self: &Rc<Self>, cx: &mut App) {
        let (query, filter) = {
            let screen = self.screen.read(cx);
            (screen.query(cx), screen.filter())
        };
        self.search(&query, filter, cx);
    }

    fn clear_history(self: &Rc<Self>, cx: &mut App) {
        if self.clearing.replace(true) {
            return;
        }
        let job = self.history.borrow_mut().prepare_clear();
        self.sequence.take();
        self.sequence_capture.set(None);
        let task = cx.background_spawn(async move { job.and_then(|job| job.run()) });
        let clipboard = Rc::downgrade(self);
        cx.spawn(async move |cx| {
            let result = task.await;
            cx.update(|cx| {
                let Some(clipboard) = clipboard.upgrade() else {
                    return;
                };
                clipboard.clearing.set(false);
                let resident = clipboard.history.borrow_mut().finish_clear();
                if let Err(error) = result.and(resident) {
                    clipboard.report(&error, cx);
                }
                if clipboard.screen_is_open(cx) {
                    clipboard.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn entry(&self, id: EntryId) -> Option<Entry> {
        self.history.borrow().entry(id).ok().flatten()
    }

    fn handle(self: &Rc<Self>, request: Request, cx: &mut App) {
        match request {
            Request::Search { query, filter } => {
                let already_requested = self
                    .indexed_search
                    .borrow()
                    .as_ref()
                    .is_some_and(|(requested, kind, _)| requested == &query && *kind == filter);
                if !already_requested {
                    self.search(&query, filter, cx);
                }
            }
            Request::Inspect(id) => self.inspect(id, cx),
            Request::Thumbnails(ids) => {
                for id in ids {
                    if let Some(Content::Image(path)) = self.entry(id).map(|entry| entry.content) {
                        self.picture(id, &path, Picture::Row, cx);
                    }
                }
            }
            Request::Run { id, action } => self.act(id, action, cx),
            Request::DeleteAll => self.clear_history(cx),
            Request::Edit { id, text } => self.edit(id, &text, cx),
            Request::Leave => self.close_screen(cx),
        }
    }

    /// Gathers what the preview says about an entry; the disk is read off the main thread.
    fn inspect(self: &Rc<Self>, id: EntryId, cx: &mut App) {
        let screen = self.screen.read(cx);
        if !screen.is_shown() || screen.selected() != Some(id) {
            return;
        }
        let requested = self.file_preview_task.borrow().as_ref().map(|(id, _)| *id);
        if requested != Some(id) {
            self.file_preview_task.take();
        }
        let Some(entry) = self.entry(id) else { return };
        match &entry.content {
            Content::Image(path) => self.picture(id, path, Picture::Preview, cx),
            Content::File(path) if requested != Some(id) => self.file_preview(id, path, cx),
            Content::File(_) => {}
            Content::Text(_) => {}
        }
        let home = mac::home_directory().to_string_lossy().into_owned();
        self.offload(
            cx,
            move || inspection(&entry, home),
            move |clipboard, inspection, cx| {
                clipboard.screen.update(cx, |screen, cx| {
                    screen.set_inspection(id, inspection, cx);
                });
            },
        );
    }

    /// Hands the screen an owned image's picture, from the cache or freshly drawn, decoded off
    /// the main thread. A row's picture is decoded at its tile's size, as the source's is.
    fn picture(self: &Rc<Self>, id: EntryId, path: &Path, picture: Picture, cx: &mut App) {
        let side = match picture {
            Picture::Row => ROW_PIXELS,
            Picture::Preview => PREVIEW_PIXELS,
        };
        let Ok(Some((cache, edge))) = self.history.borrow().thumbnail(id, side) else {
            return;
        };
        let stager = self.history.borrow().image_stager().ok();
        let path = path.to_owned();
        let renderer = cx.svg_renderer();
        self.offload(
            cx,
            move || {
                let shown = |png: Vec<u8>| {
                    match picture {
                        Picture::Row => mac::png_thumbnail(&png, ROW_PIXELS),
                        Picture::Preview => Some(png),
                    }
                    .and_then(|png| decode(png, renderer.clone()))
                };
                // A cached copy that no longer decodes is drawn again from the original.
                if let Some(image) = std::fs::read(&cache).ok().and_then(&shown) {
                    return Some((image, None));
                }
                let png = mac::owned_thumbnail(&path, edge)?;
                let staged = stager.and_then(|stager| stager.stage_image(&png).ok());
                Some((shown(png)?, staged))
            },
            move |clipboard, drawn, cx| {
                let Some((image, drawing)) = drawn else {
                    return;
                };
                if let Some(staged) = drawing {
                    let _ = clipboard
                        .history
                        .borrow()
                        .commit_staged_thumbnail(id, side, staged);
                }
                clipboard.screen.update(cx, |screen, cx| match picture {
                    Picture::Row => screen.set_thumbnail(id, image, cx),
                    Picture::Preview => screen.set_preview(id, image, cx),
                });
            },
        );
    }

    /// Asks Quick Look for a referenced file's picture.
    fn file_preview(self: &Rc<Self>, id: EntryId, path: &Path, cx: &mut App) {
        let (sender, receiver) = async_channel::bounded(1);
        let Some(request) = mac::file_thumbnail(path, PREVIEW_PIXELS, move |png| {
            let _ = sender.try_send(png);
        }) else {
            return;
        };
        let timeout = receiver.clone();
        let expiry = cx.spawn(async move |cx| {
            cx.background_executor().timer(PREVIEW_WAIT).await;
            timeout.close();
        });
        let renderer = cx.svg_renderer();
        let clipboard = Rc::downgrade(self);
        let task = cx.spawn(async move |cx| {
            let result = receiver.recv().await;
            drop(expiry);
            drop(request);
            let image = if let Ok(Some(png)) = result {
                cx.background_spawn(async move { decode(png, renderer) })
                    .await
            } else {
                None
            };
            cx.update(|cx| {
                let Some(clipboard) = clipboard.upgrade() else {
                    return;
                };
                if let Some(image) = image {
                    clipboard
                        .screen
                        .update(cx, |screen, cx| screen.set_preview(id, image, cx));
                } else if matches!(
                    clipboard.file_preview_task.borrow().as_ref(),
                    Some((active, _)) if *active == id
                ) {
                    clipboard.file_preview_task.take();
                }
            });
        });
        self.file_preview_task.replace(Some((id, task)));
    }

    /// Carries out an action on an entry.
    fn act(self: &Rc<Self>, id: EntryId, action: Action, cx: &mut App) {
        let now = now_ms();
        let wanted = match action {
            Action::Reuse(paste) => HistoryAction::Reuse(paste),
            Action::PasteKeepingOpen => HistoryAction::PasteKeepingOpen,
            Action::Reveal => HistoryAction::Reveal,
            Action::Open => HistoryAction::Open,
            Action::CopyPath => HistoryAction::CopyPath,
            Action::TogglePin => {
                let pinned = self.history.borrow_mut().toggle_pin(id, now);
                if let Err(error) = pinned {
                    self.report(&error, cx);
                }
                self.refresh(cx);
                self.screen.update(cx, |screen, cx| screen.reveal(id, cx));
                return;
            }
            Action::Delete => {
                let deleted = self.history.borrow_mut().delete(id);
                if let Err(error) = deleted {
                    self.report(&error, cx);
                }
                self.refresh(cx);
                return;
            }
            Action::CopyText => {
                self.copy_text(id, cx);
                return;
            }
            // The screen opens these itself and asks again with what the user entered.
            Action::Edit | Action::DeleteAll => return,
        };
        let Some(mut board) = MacBoard::main_thread() else {
            return;
        };
        let effect = self.history.borrow_mut().run(
            id,
            wanted,
            self.target.get(),
            (&mut board, &self.environment),
            now,
        );
        match effect {
            Ok(effect) => self.perform(effect, action, cx),
            Err(error) => self.report(&error, cx),
        }
    }

    /// Finishes an action the history has done its part of.
    fn perform(self: &Rc<Self>, effect: HistoryEffect, action: Action, cx: &mut App) {
        match effect {
            HistoryEffect::Close if action == Action::CopyPath => {
                self.hide_now(cx);
                self.notify(notice::COPIED_PATH, Tone::Info, cx);
            }
            HistoryEffect::Close => later_hide(&self.island, cx),
            HistoryEffect::KeepOpen => self.refresh(cx),
            HistoryEffect::Edited(id) => {
                self.refresh(cx);
                self.screen.update(cx, |screen, cx| screen.reveal(id, cx));
            }
            HistoryEffect::Paste(delivery) => {
                let delay = match delivery {
                    HistoryDelivery::ActivateAndPaste { delay, .. } => {
                        // The launcher holds the keyboard until it is gone.
                        self.hide_now(cx);
                        mac::activate_history_target(delivery);
                        delay
                    }
                    HistoryDelivery::PasteWithoutActivation { delay, .. } => {
                        self.refresh(cx);
                        delay
                    }
                };
                let weak = Rc::downgrade(self);
                mac::after(delay, move || {
                    if !mac::deliver_history_paste(delivery)
                        && let Some(clipboard) = weak.upgrade()
                    {
                        clipboard.later(|clipboard, cx| {
                            clipboard.notify(notice::PASTE_ACCESSIBILITY, Tone::Danger, cx);
                        });
                    }
                });
            }
            HistoryEffect::Reveal(path) => {
                mac::reveal_file(&path);
                later_hide(&self.island, cx);
            }
            HistoryEffect::Open(path) => {
                mac::open_file(&path);
                later_hide(&self.island, cx);
            }
            // Dragging a row out of the list is not wired.
            HistoryEffect::Drag(_) => {}
            HistoryEffect::Unavailable => self.notify(notice::UNAVAILABLE, Tone::Danger, cx),
            HistoryEffect::MissingFile => self.notify(notice::MISSING_FILE, Tone::Danger, cx),
            HistoryEffect::MissingImage => self.notify(notice::MISSING_IMAGE, Tone::Danger, cx),
            HistoryEffect::Clipboard(_) => self.notify(notice::COPY_FAILED, Tone::Danger, cx),
        }
    }

    /// Saves an edited entry and copies it.
    fn edit(self: &Rc<Self>, id: EntryId, text: &str, cx: &mut App) {
        let Some(mut board) = MacBoard::main_thread() else {
            return;
        };
        let edited = self.history.borrow_mut().edit_and_copy(
            id,
            text,
            (&mut board, &self.environment),
            now_ms(),
        );
        match edited {
            Ok(effect) => self.perform(effect, Action::Edit, cx),
            Err(HistoryError::TooLong(_)) => {
                self.notify(notice::too_long(MAX_TEXT_LENGTH), Tone::Danger, cx);
            }
            Err(_) => self.notify(notice::SAVE_FAILED, Tone::Danger, cx),
        }
    }

    /// Reads an image's text and copies it.
    fn copy_text(self: &Rc<Self>, id: EntryId, cx: &mut App) {
        let (Some(entry), Some(board)) = (self.entry(id), MacBoard::main_thread()) else {
            return;
        };
        let job = self
            .copy_text
            .borrow_mut()
            .begin(&entry, &board, now_ms(), mac::file_kind);
        let Some(job) = job else { return };
        // The history makes way for the app the text goes to, and an older reading stops.
        self.hide_now(cx);
        let stop = Arc::new(AtomicBool::new(false));
        self.copy_text_stop
            .replace(stop.clone())
            .store(true, Ordering::Relaxed);
        self.notify(notice::READING_TEXT, Tone::Info, cx);
        let (source, deadline) = (job.source.clone(), job.deadline);
        self.offload(
            cx,
            move || {
                mac::recognize(&source, || {
                    !stop.load(Ordering::Relaxed) && now_ms() < deadline
                })
            },
            move |clipboard, result, cx| {
                let Some(mut board) = MacBoard::main_thread() else {
                    return;
                };
                let copied =
                    clipboard
                        .copy_text
                        .borrow_mut()
                        .finish(job, result, &mut board, now_ms());
                let (message, tone) = match copied {
                    CopyTextResult::Copied => (notice::COPIED_TEXT, Tone::Info),
                    CopyTextResult::NoText => (notice::NO_TEXT, Tone::Info),
                    CopyTextResult::ClipboardChanged => (notice::CLIPBOARD_CHANGED, Tone::Info),
                    CopyTextResult::Unavailable | CopyTextResult::Failed => {
                        (notice::TEXT_FAILED, Tone::Danger)
                    }
                    CopyTextResult::Cancelled => return,
                };
                clipboard.notify(message, tone, cx);
            },
        );
    }
}

/// What the preview's Information block needs, read from the disk and the system.
fn inspection(entry: &Entry, home: String) -> Inspection {
    let application = entry.source.as_deref().and_then(mac::application_info);
    let source = application.as_ref().map(|application| {
        application
            .name
            .strip_suffix(".app")
            .unwrap_or(&application.name)
            .to_owned()
    });
    let source_icon = application
        .and_then(|application| application.icon)
        .and_then(islandcast_ui::images::decode_png);
    let mut details = Details {
        source,
        home,
        copied: mac::copied_label(entry.copied_at),
        numbers: islandcast_mac::downloads_extras::calculator::environment(None).numbers,
        ..Details::default()
    };
    let mut is_missing = false;
    match &entry.content {
        Content::Text(_) => {}
        Content::Image(path) => {
            details.pixel_size = mac::image_size(path);
            details.file_bytes = std::fs::metadata(path).ok().map(|file| file.len());
        }
        Content::File(path) => {
            let file = std::fs::metadata(path).ok();
            is_missing = file.is_none();
            details.file_kind = mac::file_kind(path);
            details.type_name = mac::file_type_name(path);
            details.file_bytes = file.filter(|file| file.is_file()).map(|file| file.len());
        }
    }
    Inspection {
        details,
        source_icon,
        is_missing,
    }
}

/// The commands: the History screen, Paste Plain Text, Copy Path and Rename in Finder.
impl Clipboard {
    fn run(self: &Rc<Self>, command: Command, origin: Origin, cx: &mut App) {
        if !self.settings().command_enabled(command) {
            return;
        }
        match command {
            Command::History => self.summon(origin, cx),
            Command::PasteSequentially => {
                if let Err(error) = self.paste_next(cx) {
                    self.report(&error, cx);
                }
            }
            Command::PastePlainText => {
                if origin == Origin::Launcher {
                    self.hide_now(cx);
                }
                let effect = self.plain_step(PlainStep::Run);
                self.follow_plain(effect, cx);
            }
            Command::CopyPath => {
                // Read before the launcher goes: it names the application the user was in.
                let target = mac::copy_path_target();
                if origin == Origin::Launcher {
                    self.hide_now(cx);
                }
                self.copy_path(target, cx);
            }
            Command::RenameInFinder => {
                if origin == Origin::Launcher {
                    self.hide_now(cx);
                    let weak = Rc::downgrade(self);
                    mac::after(FOCUS_RETURN, move || {
                        if let Some(clipboard) = weak.upgrade() {
                            clipboard.later(|clipboard, cx| clipboard.rename(cx));
                        }
                    });
                } else {
                    self.rename(cx);
                }
            }
        }
    }

    /// Pastes each retained copy once, without changing its position in history.
    fn paste_next(self: &Rc<Self>, cx: &mut App) -> Result<(), HistoryError> {
        let now = now_ms();
        let mut sequence = self.sequence.borrow_mut();
        if sequence
            .as_ref()
            .is_some_and(|sequence| sequence.is_settling(now))
        {
            return Ok(());
        }
        let Some(target) =
            mac::front_app().filter(|app| u32::try_from(app.pid) != Ok(std::process::id()))
        else {
            return Ok(());
        };
        let Some(mut board) = MacBoard::main_thread() else {
            return Ok(());
        };
        let mut history = self.history.borrow_mut();
        let version = board.version();
        if self.sequence_capture.get() == Some(version) {
            return Ok(());
        }
        if let Some(image) = history.poll(&mut board, &self.environment, now)? {
            drop(history);
            drop(sequence);
            self.sequence_capture.set(Some(version));
            self.stage_capture(image, cx, move |clipboard, result, cx| {
                if clipboard.sequence_capture.get() != Some(version) {
                    return;
                }
                clipboard.sequence_capture.set(None);
                if let Err(error) = result {
                    clipboard.report(&error, cx);
                } else if matches!(result, Ok(Some(_)))
                    && clipboard
                        .settings()
                        .command_enabled(Command::PasteSequentially)
                    && MacBoard::main_thread().is_some_and(|board| board.version() == version)
                    && mac::front_app().is_some_and(|front| front.pid == target.pid)
                    && let Err(error) = clipboard.paste_next(cx)
                {
                    clipboard.report(&error, cx);
                }
            });
            return Ok(());
        }
        let version = board.version();
        if !sequence
            .as_ref()
            .is_some_and(|sequence| sequence.continues(version, now))
        {
            *sequence = Some(PasteSequence::new(history.newest_ids()?, version, now));
        }
        let sequence = sequence.as_mut().expect("a paste sequence is ready");
        while let Some(id) = sequence.next_id() {
            match history.run(
                id,
                HistoryAction::PasteKeepingOpen,
                HistoryTarget::App(target.pid),
                (&mut board, &self.environment),
                now,
            )? {
                HistoryEffect::Paste(
                    delivery @ HistoryDelivery::PasteWithoutActivation { delay, .. },
                ) => {
                    let version = board.version();
                    sequence.record_paste(version, now);
                    let clipboard = Rc::downgrade(self);
                    drop(history);
                    self.hide_now(cx);
                    mac::after(delay, move || {
                        if MacBoard::main_thread().is_some_and(|board| board.version() == version)
                            && !mac::deliver_history_paste(delivery)
                            && let Some(clipboard) = clipboard.upgrade()
                        {
                            clipboard.later(|clipboard, cx| {
                                clipboard.notify(notice::PASTE_ACCESSIBILITY, Tone::Danger, cx);
                            });
                        }
                    });
                    return Ok(());
                }
                HistoryEffect::Clipboard(_) => {
                    self.notify(notice::COPY_FAILED, Tone::Danger, cx);
                    return Ok(());
                }
                _ => {}
            }
        }
        self.notify("Nothing left to paste", Tone::Info, cx);
        Ok(())
    }

    /// The History command: from a launcher row it opens in the launcher; its shortcut opens
    /// the launcher on it, and puts it away when it is already showing.
    fn summon(self: &Rc<Self>, origin: Origin, cx: &mut App) {
        if origin == Origin::Launcher {
            self.open_screen(false, cx);
            return;
        }
        if self.screen_is_open(cx) {
            later_hide(&self.island, cx);
            return;
        }
        let is_open = self.launcher_is_open(cx);
        let clipboard = self.clone();
        cx.spawn(async move |cx| {
            if !is_open {
                clipboard.island.show(cx);
            }
            cx.update(|cx| clipboard.open_screen(!is_open, cx));
        })
        .detach();
    }

    /// Takes one step of the plain-text paste with the system behind it.
    fn plain_step(&self, step: PlainStep) -> PlainPasteEffect {
        let Some(mut board) = MacBoard::main_thread() else {
            return PlainPasteEffect::Idle;
        };
        let settings = self.settings();
        let mut menu = self.plain_menu.borrow_mut();
        let mut host =
            MacPlainPaste::new(&mut board, &mut menu, |board: &mut MacBoard, mutation| {
                let mut history = self.history.borrow_mut();
                match mutation {
                    ClipboardMutation::Prepare => {
                        // A copy that cannot be recorded must not stop the paste.
                        let _ = history.prepare_write(board, &self.environment, now_ms());
                    }
                    ClipboardMutation::Written(version) => {
                        history.capture().acknowledge(board, version);
                    }
                }
            });
        let mut plain = self.plain.borrow_mut();
        match step {
            PlainStep::Run => plain.run(&settings, &mut host, self.elapsed()),
            PlainStep::Advance => plain.advance(&settings, &mut host, self.elapsed()),
        }
    }

    /// Waits for the paste's next step, or says why it did not happen.
    fn follow_plain(self: &Rc<Self>, effect: PlainPasteEffect, cx: &mut App) {
        match effect {
            PlainPasteEffect::Idle => {}
            PlainPasteEffect::At(at) => {
                let wait = u64::try_from(at.saturating_sub(self.elapsed())).unwrap_or_default();
                let weak = Rc::downgrade(self);
                mac::after(Duration::from_millis(wait), move || {
                    if let Some(clipboard) = weak.upgrade() {
                        clipboard.later(|clipboard, cx| {
                            let effect = clipboard.plain_step(PlainStep::Advance);
                            clipboard.follow_plain(effect, cx);
                        });
                    }
                });
            }
            PlainPasteEffect::Complete(PlainPasteResult::Refused(error)) => match error {
                PlainPasteError::Accessibility => {
                    mac::request_accessibility();
                    self.notify(notice::PASTE_ACCESSIBILITY, Tone::Danger, cx);
                }
                PlainPasteError::Clipboard => {
                    self.notify(notice::PASTE_UNREADABLE, Tone::Danger, cx);
                }
                PlainPasteError::Disabled => {}
            },
            PlainPasteEffect::Complete(_) => {}
        }
    }

    /// Reads the path or the link of what is in front and copies it.
    fn copy_path(
        self: &Rc<Self>,
        target: Option<islandcast_core::clipboard::CopyPathTarget>,
        cx: &mut App,
    ) {
        let settings = self.settings();
        let Ok(token) = self.copy_path.borrow_mut().begin(&settings) else {
            return;
        };
        let Some(target) = target else {
            self.copy_path.borrow_mut().cancel();
            self.notify(notice::UNAVAILABLE, Tone::Danger, cx);
            return;
        };
        let turn = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        let epoch = self.epoch.clone();
        let home = mac::home_directory().to_string_lossy().into_owned();
        self.offload(
            cx,
            move || {
                let mut reader = MacPathReader::new(move || epoch.load(Ordering::Relaxed) == turn);
                CopyPath::resolve(&target, &home, &mut reader)
            },
            move |clipboard, read, cx| {
                let Some(mut board) = MacBoard::main_thread() else {
                    return;
                };
                let copied = read.and_then(|result| {
                    clipboard
                        .copy_path
                        .borrow_mut()
                        .finish(token, result, &mut board)
                });
                let (message, tone) = match copied {
                    Ok(Some(result)) => (
                        result
                            .links
                            .map_or_else(|| notice::COPIED_PATH.to_owned(), notice::copied_links),
                        Tone::Info,
                    ),
                    Ok(None) | Err(CopyPathError::Disabled) => return,
                    Err(error) => {
                        if !clipboard.copy_path.borrow().accepts(token) {
                            // A newer request took this one's place.
                            return;
                        }
                        clipboard.copy_path.borrow_mut().cancel();
                        let message = match error {
                            CopyPathError::FinderAutomation => notice::FINDER_AUTOMATION,
                            CopyPathError::BrowserAutomation => notice::BROWSER_AUTOMATION,
                            CopyPathError::Accessibility => notice::DOCUMENT_ACCESSIBILITY,
                            CopyPathError::Write => notice::COPY_FAILED,
                            _ => notice::UNAVAILABLE,
                        };
                        (message.to_owned(), Tone::Danger)
                    }
                };
                clipboard.notify(message, tone, cx);
            },
        );
    }

    /// Starts renaming Finder's selection, when Finder is in front.
    fn rename(self: &Rc<Self>, cx: &mut App) {
        let front = mac::front_finder().map_or(RenameFront::Other, RenameFront::Finder);
        let route = self.finder.borrow_mut().rename(front);
        self.route_finder(route, None, cx);
    }

    /// Reads focus away from the main thread, preserving intercepted key order.
    fn route_finder(self: &Rc<Self>, route: FinderRoute, original: Option<KeyInput>, cx: &mut App) {
        let FinderRoute::Check(request) = route else {
            return;
        };
        let previous = self.finder_task.take();
        let clipboard = Rc::downgrade(self);
        self.finder_task.replace(Some(cx.spawn(async move |cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let focus = cx
                .background_spawn(async move { mac::finder_focus(request.pid) })
                .await;
            cx.update(|_| {
                let (Some(clipboard), Some(board)) = (clipboard.upgrade(), MacBoard::main_thread())
                else {
                    return;
                };
                let switch = if original.is_some() {
                    Switch::FinderCutPaste
                } else {
                    Switch::FinderRename
                };
                let focus = (clipboard.is_on(switch) && mac::front_finder() == Some(request.pid))
                    .then_some(focus);
                let route = clipboard
                    .finder
                    .borrow_mut()
                    .resolve(request, focus, board.version());
                mac::deliver_finder_key(route, request, original);
            });
        })));
    }

    /// A key seen by the tap. Returns whether the key is kept from the application in front.
    fn finder_key(self: &Rc<Self>, input: KeyInput) -> bool {
        let cuts = self.is_on(Switch::FinderCutPaste);
        let pastes_images = self.is_on(Switch::FinderPasteImage);
        if !input.down {
            let cut = cuts && self.finder.borrow_mut().up(input.code) == FinderRoute::Swallow;
            let image =
                pastes_images && self.saves.borrow_mut().up(input.code) == ImageKeyRoute::Swallow;
            return cut || image;
        }
        let key = input.finder_key();
        let finder = mac::front_finder();
        if cuts {
            let route = self.finder.borrow_mut().down(key, finder);
            match route {
                FinderRoute::Swallow => return true,
                FinderRoute::Check(_) => {
                    // The focus is read after the tap has answered, so typing never waits on it.
                    self.later(move |clipboard, cx| clipboard.route_finder(route, Some(input), cx));
                    return true;
                }
                _ => {}
            }
        }
        if !pastes_images {
            return false;
        }
        let route = self.saves.borrow_mut().down(key, finder, || {
            let board = MacBoard::main_thread()?;
            Frame::read(&board, board.version()).ok()
        });
        match route {
            ImageKeyRoute::Pass => false,
            ImageKeyRoute::Swallow => true,
            ImageKeyRoute::Save(token) => {
                let captured_at = now_ms();
                self.later(move |clipboard, cx| {
                    clipboard.save_image(token, input, captured_at, cx)
                });
                true
            }
        }
    }

    /// Saves the copied image into Finder's folder, or gives the paste back to Finder.
    fn save_image(
        self: &Rc<Self>,
        token: islandcast_core::clipboard::ImageSaveToken,
        input: KeyInput,
        captured_at: i64,
        cx: &mut App,
    ) {
        let pid = token.pid;
        self.offload(
            cx,
            move || mac::finder_accepts_image(pid),
            move |clipboard, accepts, cx| {
                let Some(board) = MacBoard::main_thread() else {
                    return;
                };
                if !clipboard.saves.borrow().accepts(&token) {
                    mac::replay_key(input);
                    return;
                }
                let image = if accepts {
                    mac::read_finder_image(&board, &token)
                } else {
                    Ok(FinderImageRead::Replay)
                };
                match image {
                    Ok(FinderImageRead::Ready(image)) => {
                        let stamp = mac::finder_image_timestamp(captured_at);
                        let turn = clipboard.epoch.load(Ordering::Relaxed);
                        let epoch = clipboard.epoch.clone();
                        clipboard.offload(
                            cx,
                            move || {
                                mac::save_finder_image(image, &stamp, move || {
                                    epoch.load(Ordering::Relaxed) == turn
                                })
                            },
                            move |clipboard, saved, cx| {
                                clipboard.saves.borrow_mut().finish(&token);
                                clipboard.report_save(saved.err(), cx);
                            },
                        );
                    }
                    Ok(FinderImageRead::Replay) => {
                        mac::replay_key(input);
                        clipboard.saves.borrow_mut().finish(&token);
                    }
                    Err(error) => {
                        clipboard.saves.borrow_mut().finish(&token);
                        clipboard.report_save(Some(error), cx);
                    }
                }
            },
        );
    }

    fn report_save(&self, error: Option<ImageSaveError>, cx: &mut App) {
        if let Some(error) = error.filter(|error| *error != ImageSaveError::Cancelled) {
            self.notify(sentence(&error.to_string()), Tone::Danger, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sentence;

    #[test]
    fn a_reason_becomes_a_sentence() {
        assert_eq!(
            sentence("the image could not be saved here"),
            "The image could not be saved here"
        );
        assert_eq!(sentence(""), "");
    }
}

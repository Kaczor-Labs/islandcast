//! Connects Now Playing's announcements to the pill, the page and the launcher rows.
//!
//! Idle cost: nothing while the feature is off. While it is on, the apps' distributed
//! announcements wake the app; AppleScript runs only when the page opens or a control is
//! pressed, and the page redraws once a second only while it is on screen and a track plays.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::{AnyView, App, AppContext, AsyncApp, Entity, Task};
use islandcast_core::music::{Command, Control, PlaybackState, Player, Report, Source};
use islandcast_mac::music::{self as platform, Announcements};
use islandcast_ui::music::{Page, line_width};

use crate::{Island, images};

/// How often the page's progress bar moves while a track plays and the page is on screen.
const TICK: Duration = Duration::from_secs(1);

/// The monotonic time the player's samples and the page share.
fn clock() -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

pub(crate) struct Music {
    player: RefCell<Player>,
    announcements: RefCell<Option<(Announcements, Task<()>)>>,
    page: OnceCell<Entity<Page>>,
    ticker: RefCell<Option<Task<()>>>,
    pill_width: Cell<Option<f64>>,
}

impl Default for Music {
    fn default() -> Self {
        Self {
            player: RefCell::default(),
            announcements: RefCell::default(),
            page: OnceCell::new(),
            ticker: RefCell::default(),
            pill_width: Cell::new(None),
        }
    }
}

impl Music {
    /// The closed pill's width for the playing line, or `None` while nothing plays.
    pub(crate) fn pill_width(&self) -> Option<f64> {
        self.pill_width.get()
    }
}

/// Applies the saved switch at launch.
pub(crate) fn start(island: &Rc<Island>, cx: &mut App) {
    let enabled = island
        .view
        .read(cx)
        .palette()
        .preferences
        .music_player_enabled;
    set_enabled(island, enabled, cx);
}

/// Turns the feature on or off: the announcement observers, the launcher rows, the pill line.
pub(crate) fn set_enabled(island: &Rc<Island>, enabled: bool, cx: &mut App) {
    let music = &island.music;
    if enabled {
        music.player.borrow_mut().enable();
        if music.announcements.borrow().is_none() {
            let (sender, receiver) = async_channel::unbounded::<Report>();
            let observers = Announcements::watch(move |report| {
                let _ = sender.try_send(report);
            });
            let weak = Rc::downgrade(island);
            let listener = cx.spawn(async move |cx| {
                while let Ok(report) = receiver.recv().await {
                    let Some(island) = weak.upgrade() else { return };
                    apply(&island, report, cx);
                }
            });
            music.announcements.replace(Some((observers, listener)));
        }
    } else {
        music.player.borrow_mut().disable();
        music.announcements.replace(None);
        music.ticker.replace(None);
    }
    island.view.update(cx, |view, cx| {
        let entries = Command::ALL
            .into_iter()
            .filter(|_| enabled)
            .map(Command::entry);
        view.palette_mut()
            .index
            .replace_commands(|id| Command::from_id(id).is_some(), entries);
        cx.notify();
    });
    refresh(island, cx);
}

fn apply(island: &Rc<Island>, report: Report, cx: &mut AsyncApp) {
    if island.music.player.borrow_mut().apply(report, clock()) {
        cx.update(|cx| refresh(island, cx));
    }
}

/// Shows the player's state on the pill and on the page, and keeps the page's clock running
/// only while it can be seen moving.
fn refresh(island: &Rc<Island>, cx: &mut App) {
    let (summary, now_playing) = {
        let player = island.music.player.borrow();
        (player.closed_summary(), player.now_playing().cloned())
    };
    let width = summary.as_ref().map(line_width);
    let open = {
        let island = Rc::downgrade(island);
        move |cx: &mut App| {
            if let Some(island) = island.upgrade() {
                cx.spawn(async move |cx| show(&island, cx)).detach();
            }
        }
    };
    island
        .pill_view
        .update(cx, |pill, cx| pill.set_music(summary, images(), open, cx));
    if let Some(page) = island.music.page.get() {
        page.update(cx, |page, cx| page.set_now_playing(now_playing, cx));
    }
    if island.music.pill_width.replace(width) != width {
        let island = island.clone();
        cx.spawn(async move |cx| {
            if island.pill.is_visible() {
                island.place_now(cx);
            }
        })
        .detach();
    }
    tick(island, cx);
}

/// Redraws the page once a second while it is on screen and a track plays, then stops.
fn tick(island: &Rc<Island>, cx: &mut App) {
    let Some(page) = island.music.page.get().cloned() else {
        return;
    };
    let visible = island.launcher.is_visible()
        && {
            let view = island.view.read(cx);
            view.shows_page(page.entity_id()) && view.page_on_top()
        }
        && page.read(cx).is_playing();
    if !visible {
        island.music.ticker.replace(None);
        return;
    }
    if island.music.ticker.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(island);
    let task = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            let Some(island) = weak.upgrade() else { return };
            let page_id = page.entity_id();
            let visible = island.launcher_is_open(cx)
                && island
                    .view
                    .update(cx, |view, _| view.shows_page(page_id) && view.page_on_top());
            if !visible || !page.update(cx, |page, _| page.is_playing()) {
                island.music.ticker.replace(None);
                return;
            }
            page.update(cx, |_, cx| cx.notify());
        }
    });
    island.music.ticker.replace(Some(task));
}

/// Runs a launcher row the feature owns.
pub(crate) fn run(island: &Rc<Island>, id: &str, cx: &mut App) {
    let Some(command) = Command::from_id(id) else {
        return;
    };
    let island = island.clone();
    match command {
        Command::NowPlaying => cx.spawn(async move |cx| show(&island, cx)).detach(),
        Command::PlayPause => {
            cx.spawn(async move |cx| {
                island.hide(cx);
                control(&island, Control::PlayPause, cx).await;
            })
            .detach();
        }
    }
}

/// Opens the island on the Now Playing page and reads the apps' state once.
fn show(island: &Rc<Island>, cx: &mut AsyncApp) {
    if !island.music.player.borrow().is_enabled() {
        return;
    }
    if !island.launcher_is_open(cx) {
        island.show(cx);
    }
    if !island.launcher.is_visible() {
        return;
    }
    let page = page(island, cx);
    let _ = island.window.update(cx, |_, _, cx| {
        let view: AnyView = page.clone().into();
        island.view.update(cx, |launcher, cx| {
            launcher.show_page_closed_by_escape(view, cx)
        });
    });
    cx.update(|cx| refresh(island, cx));
    let island = island.clone();
    cx.spawn(async move |cx| read_apps(&island, cx).await)
        .detach();
}

fn page(island: &Rc<Island>, cx: &mut AsyncApp) -> Entity<Page> {
    if let Some(page) = island.music.page.get() {
        return page.clone();
    }
    let page = cx.new(|_| Page::new(clock, images()));
    let weak = Rc::downgrade(island);
    cx.update(|cx| {
        cx.subscribe(&page, move |_, control: &Control, cx| {
            let Some(island) = weak.upgrade() else { return };
            let control = *control;
            cx.spawn(async move |cx| control_and_read(&island, control, cx).await)
                .detach();
        })
        .detach();
    });
    let _ = island.music.page.set(page.clone());
    page
}

/// Reads both apps off the main thread and keeps the one playing, else the one paused.
async fn read_apps(island: &Rc<Island>, cx: &mut AsyncApp) {
    let reports = cx
        .background_spawn(async {
            Source::ALL
                .into_iter()
                .filter_map(platform::snapshot)
                .collect::<Vec<_>>()
        })
        .await;
    let best = [PlaybackState::Playing, PlaybackState::Paused]
        .into_iter()
        .find_map(|state| reports.iter().find(|report| report.state == state));
    if let Some(report) = best {
        apply(island, report.clone(), cx);
    }
}

async fn control_and_read(island: &Rc<Island>, control: Control, cx: &mut AsyncApp) {
    self::control(island, control, cx).await;
    read_apps(island, cx).await;
}

/// Sends `control` to the app the island last heard from, else to the first one running, so
/// one press never reaches both apps.
async fn control(island: &Rc<Island>, control: Control, cx: &mut AsyncApp) {
    let known = island
        .music
        .player
        .borrow()
        .now_playing()
        .map(|now| now.source());
    let sent = cx
        .background_spawn(async move {
            let source = known.or_else(|| {
                Source::ALL
                    .into_iter()
                    .find(|&source| platform::snapshot(source).is_some())
            })?;
            platform::send(control, source).err()
        })
        .await;
    if let Some(error) = sent {
        eprintln!("Islandcast could not control the music app: {error}");
    }
}

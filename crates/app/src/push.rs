//! Pushes from local tools: `islandcast push`, the socket the running island listens on, the
//! board of what is up, the pill's badge and the Waiting page. Nothing runs on a timer while
//! the board holds no entry that expires.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, AppContext, Entity, Task};
use islandcast_core::ipc::{self, Board, PushEvent};
use islandcast_core::island::PILL_WIDTH;
use islandcast_mac::ipc::{Listener, listen, send, socket_path};
use islandcast_ui::ipc::{Request, Waiting, badge_width};

use super::{Island, later_hide};

/// Runs `islandcast push …` when those are the arguments, before anything opens a window, and
/// returns the exit code.
pub(crate) fn command(args: &[OsString]) -> Option<i32> {
    if args.get(1).is_none_or(|first| first != "push") {
        return None;
    }
    let args: Option<Vec<String>> = args[2..]
        .iter()
        .map(|arg| arg.clone().into_string().ok())
        .collect();
    let Some(args) = args else {
        eprintln!("islandcast push: arguments must be UTF-8\n{}", ipc::USAGE);
        return Some(2);
    };
    let event = match ipc::parse_push(&args) {
        Ok(event) => event,
        Err(error) => {
            eprintln!("islandcast push: {error}");
            return Some(2);
        }
    };
    let Some(path) = socket_path() else {
        eprintln!("islandcast push: HOME is not set");
        return Some(1);
    };
    match send(&path, &event) {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("islandcast push: {}: {error}", path.display());
            Some(1)
        }
    }
}

thread_local! {
    static PUSH: RefCell<Option<Rc<Push>>> = const { RefCell::new(None) };
}

struct Push {
    island: Rc<Island>,
    board: RefCell<Board>,
    page: Entity<Waiting>,
    /// A one-shot wake for the next entry that expires.
    expiry: RefCell<Option<Task<()>>>,
    listener: RefCell<Option<Listener>>,
    /// The pill width the badge last asked for.
    width: Cell<f64>,
}

/// Starts listening on the socket and wires the board to the pill and the Waiting page.
pub(crate) fn setup(island: &Rc<Island>, cx: &mut App) {
    let Some(path) = socket_path() else { return };
    let (sender, events) = async_channel::bounded(ipc::MAX_ENTRIES);
    let listener = match listen(&path, move |event| {
        let _ = sender.send_blocking(event);
    }) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!(
                "Islandcast cannot take pushes at {}: {error}",
                path.display()
            );
            return;
        }
    };
    let Ok(page) = island.window.update(cx, |_, _, cx| {
        cx.new(|_| Waiting::new(islandcast::images()))
    }) else {
        return;
    };
    let push = Rc::new(Push {
        island: island.clone(),
        board: RefCell::default(),
        page: page.clone(),
        expiry: RefCell::new(None),
        listener: RefCell::new(Some(listener)),
        width: Cell::new(PILL_WIDTH),
    });
    PUSH.with(|slot| slot.replace(Some(push.clone())));
    cx.subscribe(&page, {
        let push = push.clone();
        move |_, request: &Request, cx| push.request(request.clone(), cx)
    })
    .detach();
    cx.spawn({
        let push = push.clone();
        async move |cx| {
            while let Ok(event) = events.recv().await {
                cx.update(|cx| push.apply(event, cx));
            }
        }
    })
    .detach();
    cx.on_app_quit(move |_| {
        // Drops the listener, which removes the socket.
        push.listener.borrow_mut().take();
        std::future::ready(())
    })
    .detach();
}

/// How wide the resting pill grows for the pushed badge, or `None` while no badge shows.
pub(crate) fn pill_width() -> Option<f64> {
    PUSH.with(|slot| {
        let push = slot.borrow().clone()?;
        let badge = push.board.borrow().badge()?;
        Some(badge_width(Some(&badge), PILL_WIDTH))
    })
}

/// The pill's action while it counts alerts: open the Waiting page.
fn click_pill(cx: &mut App) {
    if let Some(push) = PUSH.with(|slot| slot.borrow().clone()) {
        push.open_page(cx);
    }
}

impl Push {
    /// Counts time asleep too, so a push's time to live runs out over a sleep.
    fn now(&self) -> Duration {
        islandcast_mac::timer::now()
    }

    fn apply(self: &Rc<Self>, event: PushEvent, cx: &mut App) {
        let now = self.now();
        if self.board.borrow_mut().apply(event, now) {
            self.publish(cx);
        }
    }

    fn request(self: &Rc<Self>, request: Request, cx: &mut App) {
        match request {
            Request::Open(url) => {
                if let Some(url) = ipc::openable_url(&url) {
                    islandcast_mac::open_url(url);
                    later_hide(&self.island, cx);
                }
            }
            Request::Dismiss(id) => {
                if self.board.borrow_mut().dismiss(&id) {
                    self.publish(cx);
                }
            }
            Request::DismissAll => {
                let now = self.now();
                if self.board.borrow_mut().apply(PushEvent::ClearAll, now) {
                    self.publish(cx);
                }
            }
            Request::Close => self.close_page(cx),
        }
    }

    /// Shows the board on the pill and the page, and sets the one wake for the next expiry.
    fn publish(self: &Rc<Self>, cx: &mut App) {
        let (badge, entries, next) = {
            let board = self.board.borrow();
            (
                board.badge(),
                board.entries().cloned().collect(),
                board.next_expiry(),
            )
        };
        self.page
            .update(cx, |page, cx| page.set_entries(entries, cx));
        let width = badge_width(badge.as_ref(), PILL_WIDTH);
        self.island
            .pill_view
            .update(cx, |pill, cx| pill.set_push_badge(badge, click_pill, cx));
        if self.width.replace(width) != width {
            let island = self.island.clone();
            cx.spawn(async move |cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
        self.arm_expiry(next, Duration::ZERO, cx);
    }

    fn arm_expiry(self: &Rc<Self>, next: Option<Duration>, min_wait: Duration, cx: &mut App) {
        let wake = next.map(|at| {
            let wait = at.saturating_sub(self.now()).max(min_wait);
            let timer = cx.background_executor().timer(wait);
            let push = self.clone();
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| {
                    if let Some(task) = push.expiry.take() {
                        task.detach();
                    }
                    let now = push.now();
                    if push.board.borrow_mut().expire(now) {
                        push.publish(cx);
                    } else if let Some(at) = push.board.borrow().next_expiry() {
                        push.arm_expiry(Some(at), Duration::from_millis(1), cx);
                    }
                });
            })
        });
        // Replacing the task cancels the wake set for an earlier board.
        self.expiry.replace(wake);
    }

    fn open_page(self: &Rc<Self>, cx: &mut App) {
        let push = self.clone();
        cx.spawn(async move |cx| {
            let island = &push.island;
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            let _ = island.window.update(cx, |_, _, cx| {
                let page: gpui_kit::AnyView = push.page.clone().into();
                island
                    .view
                    .update(cx, |view, cx| view.show_page_closed_by_escape(page, cx));
            });
        })
        .detach();
    }

    fn close_page(&self, cx: &mut App) {
        let island = self.island.clone();
        cx.spawn(async move |cx| {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        })
        .detach();
    }
}

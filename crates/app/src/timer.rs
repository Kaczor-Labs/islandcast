//! Runs the island's countdown: the launcher's Timer commands and typed `Timer 25m focus`, the
//! Timer page, the pill and the finish sound.
//!
//! At most one wake is pending, and only while a countdown runs: the next shown second while the
//! pill or the Timer page shows it, otherwise the finish. Idle, paused and finished countdowns
//! leave nothing scheduled.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, AppContext, Context, Entity, Global, Task, WeakEntity};
use islandcast_core::downloads_extras::commands::Builtin;
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::timer::{self, Clock, ParseSpecError, Spec, State, Timer};
use islandcast_mac::timer as clock;
use islandcast_ui::timer::{Face, Intent, Page};

use crate::Island;

/// The launcher row a typed `Timer 25m focus` becomes.
pub(super) const QUERY_ENTRY: &str = "timer:query";

struct Active(Entity<Runtime>);
impl Global for Active {}

struct Runtime {
    island: Rc<Island>,
    enabled: bool,
    timer: Timer,
    wake: Option<Task<()>>,
    page: Option<WeakEntity<Page>>,
    /// The launcher query last read, and the timer its row starts.
    query: Option<(String, Option<Spec>)>,
    /// Whether the launcher lists a row for that query.
    listed: bool,
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let runtime = cx.new(|cx| {
        cx.on_app_quit(|runtime: &mut Runtime, _| {
            runtime.wake = None;
            async {}
        })
        .detach();
        Runtime {
            island: island.clone(),
            enabled: false,
            timer: Timer::default(),
            wake: None,
            page: None,
            query: None,
            listed: false,
        }
    });
    cx.set_global(Active(runtime.clone()));
    // A notice that covers or uncovers the countdown switches between per-second and finish wakes.
    let on_top = Cell::new(false);
    cx.observe(&island.pill_view, move |pill, cx| {
        let now = pill.read(cx).countdown_on_top();
        if on_top.replace(now) != now {
            update_clock(cx);
        }
    })
    .detach();
    cx.observe(&island.view, move |view, cx| {
        let query = view.read(cx).palette().query();
        let seen = runtime.read(cx).query.as_ref();
        if seen.is_none_or(|(seen, _)| seen != query) {
            runtime.update(cx, Runtime::sync_query);
        }
        // Escape dropped the Timer page: fall back to the finish wake now, not a tick later.
        let page = runtime.read(cx).page.as_ref();
        if page.is_some_and(|page| page.upgrade().is_none()) {
            runtime.update(cx, |runtime, cx| {
                runtime.page = None;
                runtime.schedule(cx);
            });
        }
    })
    .detach();
}

/// The Timer switch on the Small Tools page. Turning it off stops the countdown.
pub(super) fn set_enabled(enabled: bool, cx: &mut App) {
    update(cx, |runtime, cx| {
        runtime.enabled = enabled;
        if !enabled {
            runtime.timer.stop();
            if runtime.page_is_shown(cx) {
                runtime.close_page(cx);
            }
        }
        runtime.sync_query(cx);
        runtime.schedule(cx);
    });
}

/// The pill or the launcher came or went, which decides between per-second and finish wakes.
pub(super) fn update_clock(cx: &mut App) {
    update(cx, Runtime::schedule);
}

pub(super) fn command(command: Builtin, cx: &mut App) {
    update(cx, |runtime, cx| runtime.command(command, cx));
}

/// The row for a typed timer was chosen.
pub(super) fn run_query(cx: &mut App) {
    update(cx, |runtime, cx| {
        if !runtime.enabled {
            return;
        }
        match runtime.query.as_ref().and_then(|(_, spec)| spec.clone()) {
            Some(spec) => {
                runtime.start(spec, cx);
                super::later_hide(&runtime.island, cx);
            }
            None => runtime.open_page(cx),
        }
    });
}

fn update(cx: &mut App, change: impl FnOnce(&mut Runtime, &mut Context<Runtime>)) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, change);
    }
}

/// A click on the countdown opens the Timer page; a finished countdown is put away first.
fn click_pill(cx: &mut App) {
    // The pill is mid-update while its click runs, and the runtime redraws it.
    cx.defer(|cx| {
        update(cx, |runtime, cx| {
            if matches!(runtime.timer.state(), State::Finished { .. }) {
                runtime.timer.stop();
                runtime.schedule(cx);
            }
            runtime.open_page(cx);
        })
    });
}

impl Runtime {
    fn command(&mut self, command: Builtin, cx: &mut Context<Self>) {
        if let Some(duration) = command.timer_preset() {
            self.start(
                Spec {
                    duration,
                    label: None,
                },
                cx,
            );
            super::later_hide(&self.island, cx);
            return;
        }
        let now = self.settle();
        match (command, self.timer.state()) {
            (Builtin::StartTimer, _) | (_, State::Idle) => return self.open_page(cx),
            (Builtin::PauseResumeTimer, _) => self.timer.toggle(now),
            (Builtin::AddTimerMinute, _) => self.timer.add_minute(now),
            (Builtin::StopTimer, _) => self.timer.stop(),
            _ => return,
        }
        self.schedule(cx);
        super::later_hide(&self.island, cx);
    }

    fn intent(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if !self.enabled && intent != Intent::Close {
            return;
        }
        let now = self.settle();
        match intent {
            Intent::Start(duration) => self.timer.start(
                Spec {
                    duration,
                    label: None,
                },
                now,
            ),
            Intent::PauseResume => self.timer.toggle(now),
            Intent::AddMinute => self.timer.add_minute(now),
            Intent::Reset => self.timer.reset(now),
            Intent::Stop => self.timer.stop(),
            Intent::Close => self.close_page(cx),
        }
        self.schedule(cx);
    }

    fn start(&mut self, spec: Spec, cx: &mut Context<Self>) {
        let now = self.settle();
        self.timer.start(spec, now);
        self.schedule(cx);
    }

    /// Finishes a countdown whose time has come, with its sound, and returns the time it used.
    fn settle(&mut self) -> Duration {
        let now = clock::now();
        if self.timer.advance(now) {
            clock::play_finish_sound();
        }
        now
    }

    /// Shows the countdown and replaces the pending wake with the one it needs now, if any.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        let now = self.settle();
        self.publish(now, cx);
        let on_pill =
            self.island.pill.is_visible() && self.island.pill_view.read(cx).countdown_on_top();
        let delay = if on_pill || self.page_is_shown(cx) {
            self.timer.next_tick(now)
        } else {
            self.timer.next_expiry(now)
        };
        self.wake = delay.map(|delay| {
            let wait = cx.background_executor().timer(delay);
            cx.spawn(async move |runtime, cx| {
                wait.await;
                let _ = runtime.update(cx, |runtime, cx| {
                    // This task is the one running; it ends on its own once it returns.
                    if let Some(task) = runtime.wake.take() {
                        task.detach();
                    }
                    runtime.schedule(cx);
                });
            })
        });
    }

    fn face(&self, now: Duration) -> Option<Face> {
        self.enabled.then(|| Face::new(&self.timer, now)).flatten()
    }

    fn page_is_shown(&self, cx: &App) -> bool {
        // The launcher drops a page it no longer shows, so a live page is the one it shows.
        self.island.launcher.is_visible()
            && self.page.as_ref().and_then(WeakEntity::upgrade).is_some()
            && self.island.view.read(cx).page_on_top()
    }

    fn publish(&mut self, now: Duration, cx: &mut Context<Self>) {
        let face = self.face(now);
        let width = face.as_ref().map(Face::pill_width);
        if let Some(page) = self.page.as_ref().and_then(WeakEntity::upgrade) {
            let face = face.clone();
            page.update(cx, |page, cx| page.set_face(face, cx));
        }
        self.island
            .pill_view
            .update(cx, |pill, cx| pill.set_timer(face, click_pill, cx));
        if self.island.timer_pill_width.replace(width) != width {
            let island = self.island.clone();
            cx.spawn(async move |_, cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
    }

    fn open_page(&mut self, cx: &mut Context<Self>) {
        let island = self.island.clone();
        cx.spawn(async move |runtime, cx| {
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            if !island.launcher.is_visible() {
                return;
            }
            let _ = island.window.update(cx, |_, _, cx| {
                let Ok(face) = runtime.read_with(cx, |runtime, _| runtime.face(clock::now()))
                else {
                    return;
                };
                let page = cx.new(|_| Page::new(face, islandcast::images()));
                cx.subscribe(&page, |_, intent: &Intent, cx| {
                    let intent = *intent;
                    update(cx, |runtime, cx| runtime.intent(intent, cx));
                })
                .detach();
                island.view.update(cx, |view, cx| {
                    view.show_page_closed_by_escape(page.clone().into(), cx)
                });
                let _ = runtime.update(cx, |runtime, cx| {
                    runtime.page = Some(page.downgrade());
                    runtime.schedule(cx);
                });
            });
        })
        .detach();
    }

    fn close_page(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        let island = self.island.clone();
        cx.spawn(async move |_, cx| {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        })
        .detach();
    }

    /// Lists a row for a typed `Timer …` query, or takes it away.
    fn sync_query(&mut self, cx: &mut Context<Self>) {
        let query = self.island.view.read(cx).palette().query().to_owned();
        let parsed = self.enabled.then(|| timer::query(&query)).flatten();
        let entry = parsed
            .as_ref()
            .and_then(|parsed| query_entry(&query, parsed));
        let listed = entry.is_some();
        if listed || self.listed {
            self.island.view.update(cx, |view, cx| {
                view.palette_mut()
                    .index
                    .replace_commands(|id| id == QUERY_ENTRY, entry);
                cx.notify();
            });
        }
        self.listed = listed;
        self.query = Some((query, parsed.and_then(Result::ok)));
    }
}

/// The row for a typed timer: what it starts, or why it cannot. A plain preset length is left to
/// the preset's own row.
fn query_entry(query: &str, parsed: &Result<Spec, ParseSpecError>) -> Option<Entry> {
    let name = match parsed {
        Ok(Spec {
            duration,
            label: None,
        }) if Builtin::TIMER
            .iter()
            .any(|preset| preset.timer_preset() == Some(*duration)) =>
        {
            return None;
        }
        Ok(Spec { duration, label }) => match label {
            Some(label) => format!("Start {} Timer · {label}", Clock::new(*duration)),
            None => format!("Start {} Timer", Clock::new(*duration)),
        },
        Err(error) => format!("Timer: {error}"),
    };
    let mut entry = Entry::new(QUERY_ENTRY, name, Kind::Command);
    entry.add_alternate_title(query.trim());
    entry.symbol = Some("timer".to_owned());
    Some(entry)
}
